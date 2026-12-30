//! The "Miš" tab (izgled/mis.png): the G502 HERO drawing with its 11 buttons
//! around it, the five profiles as circles in their lighting colours, the DPI scale and the two
//! lighting zones. Collects changes, writes them with the check mark and restores the first
//! backup from the clock in the side bar. From 1000 px wide as in the picture; below that
//! without the drawing (the buttons are a grid of icons).
//!
//! Writing, checking and protecting the mouse live in `edit` and `onboard`.

mod buttons;
mod demo;
mod dpi;
mod light;
mod live;
mod write;

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, glib};

use lhub::art::{self, Look};
use lhub::edit;
use lhub::labels;
use lhub::mouse::{Mouse, MouseStatus, Profile};

use crate::svg::{self, set_tip};
use crate::view::{self, clear, fill_looks, set_class, text_label, BLUE, FONT, WHITE};
use crate::Ui;

pub use demo::{demo_confirmation, demo_live, demo_mouse, demo_shown_profile, set_demo_kind};
pub use live::{poll, read_live_now, read_mouse_now, set_mouse_status, LiveState};
pub use write::{on_restore, update_actions, wire};

#[cfg(test)]
pub use buttons::stage_scale;
#[cfg(test)]
pub use dpi::{dpi_scale, press_and_drag_dpi, DPI_GAP};
#[cfg(test)]
pub use live::set_live;
#[cfg(test)]
pub use write::{finish_job, on_apply, on_discard, show_test_error, show_test_failed_write, show_test_success};

use buttons::{action_options, build_stage, build_tile, button_grid, tile_tip, TileCtl};
use dpi::{build_dpi, fill_dpi, DpiCtl};
use light::{build_light, fill_light, LightCtl, LED};

thread_local! {
    /// The controls of the shown profile, so values change in place instead of a rebuild.
    static CTL: RefCell<Option<Ctl>> = const { RefCell::new(None) };
    /// True while values are put into controls: their signals must not edit anything.
    static SYNCING: Cell<bool> = const { Cell::new(false) };
    static BUILDS: Cell<u32> = const { Cell::new(0) };
}

fn syncing() -> bool {
    SYNCING.with(|s| s.get())
}

/// How many times the tab was built from scratch (tests check that changes do not).
#[cfg(test)]
pub fn builds() -> u32 {
    BUILDS.with(|b| b.get())
}

/// A plain box for "not connected" and similar messages.
pub struct Panel {
    pub frame: gtk::Box,
    pub body: gtk::Box,
}

/// One profile circle: its colours, whether it is edited (white ring) and used (blue dot).
#[derive(Clone, Debug, PartialEq)]
pub struct CircleInfo {
    pub index: u32,
    pub looks: Vec<Look>,
    pub editing: bool,
    pub live: bool,
}

struct Ctl {
    profile: u32,
    circles: Vec<gtk::Button>,
    circle_info: Rc<RefCell<Vec<CircleInfo>>>,
    drawing: Rc<svg::Drawing>,
    stage: Option<gtk::DrawingArea>,
    tiles: Vec<TileCtl>,
    rate: Option<(gtk::DropDown, Vec<u32>)>,
    dpi: Option<DpiCtl>,
    light: Option<LightCtl>,
}

/// The "Miš" tab's lasting parts. The content is built for the shown profile.
pub struct MouseView {
    pub top: gtk::Box,
    /// "Miš koristi ④" and, for another profile, the button that switches the mouse to it. Always
    /// the same height, so switching profiles never moves the circles.
    slot: gtk::Box,
    uses: view::UsesMark,
    stretch: gtk::Box,
    switch: gtk::Button,
    switch_badge: gtk::DrawingArea,
    problem: Panel,
    content: gtk::Box,
    /// Discard and apply (with the number of changes); shown only when there are changes.
    pub actions: gtk::Box,
    /// Their place, always at the bottom right and always the same size.
    pub actions_slot: gtk::Overlay,
    pub apply: gtk::Button,
    pub apply_count: gtk::Label,
    pub discard: gtk::Button,
}

impl MouseView {
    pub fn new() -> Self {
        let top = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let slot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        slot.set_size_request(-1, 44);
        let uses = view::UsesMark::new();
        view::key(&uses.root, "uses");
        slot.append(&uses.root);
        let stretch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        stretch.set_hexpand(true);
        slot.append(&stretch);
        let switch = gtk::Button::new();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.append(&svg::icon("mouse", 22));
        inner.append(&gtk::Label::new(Some("→")));
        let switch_badge = view::badge(28);
        switch_badge.add_css_class("onblue");
        inner.append(&switch_badge);
        switch.set_child(Some(&inner));
        for c in ["chip", "on", "switch"] {
            switch.add_css_class(c);
        }
        switch.set_valign(gtk::Align::Center);
        view::key(&switch, "switch-profile");
        slot.append(&switch);
        slot.set_visible(false);
        view::key(&slot, "profile-note");
        let problem_frame = gtk::Box::new(gtk::Orientation::Vertical, 8);
        problem_frame.add_css_class("card");
        let problem_body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        problem_frame.append(&problem_body);
        problem_frame.set_visible(false);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
        content.set_vexpand(true);
        top.append(&slot);
        top.append(&problem_frame);
        top.append(&content);

        let discard = svg::icon_button("x", 22, "Odbaci promjene");
        discard.add_css_class("big");
        view::key(&discard, "discard");
        let apply = gtk::Button::new();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.append(&svg::icon("check", 24));
        let apply_count = gtk::Label::new(Some("0"));
        apply_count.add_css_class("count");
        inner.append(&apply_count);
        apply.set_child(Some(&inner));
        apply.add_css_class("ib");
        apply.add_css_class("big");
        apply.add_css_class("primaryi");
        view::key(&apply, "apply");
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        actions.set_halign(gtk::Align::End);
        actions.set_valign(gtk::Align::Center);
        actions.append(&discard);
        actions.append(&apply);
        actions.set_visible(false);
        // The same buttons, never seen: they keep the place, so the cross and the check mark
        // appearing never change the row's height or move anything.
        let ghost = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let g1 = svg::icon_button("x", 22, "");
        g1.add_css_class("big");
        let g2 = gtk::Button::new();
        let gi = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        gi.append(&svg::icon("check", 24));
        let gl = gtk::Label::new(Some("00"));
        gl.add_css_class("count");
        gi.append(&gl);
        g2.set_child(Some(&gi));
        for c in ["ib", "big", "primaryi"] {
            g2.add_css_class(c);
        }
        ghost.append(&g1);
        ghost.append(&g2);
        ghost.set_opacity(0.0);
        ghost.set_can_target(false);
        ghost.set_can_focus(false);
        g1.set_focusable(false);
        g2.set_focusable(false);
        ghost.update_state(&[gtk::accessible::State::Hidden(true)]);
        let actions_slot = gtk::Overlay::new();
        actions_slot.set_child(Some(&ghost));
        actions_slot.add_overlay(&actions);
        actions_slot.set_halign(gtk::Align::End);
        actions_slot.set_valign(gtk::Align::Center);
        view::key(&actions_slot, "actions-slot");
        MouseView {
            top,
            slot,
            uses,
            stretch,
            switch,
            switch_badge,
            actions_slot,
            problem: Panel { frame: problem_frame, body: problem_body },
            content,
            actions,
            apply,
            apply_count,
            discard,
        }
    }

    fn show_problem(&self, on: bool) {
        self.problem.frame.set_visible(on);
        self.content.set_visible(!on);
    }

    fn clear_all(&self) {
        if let Some(p) = self.actions_slot.parent().and_downcast::<gtk::Box>() {
            p.remove(&self.actions_slot);
        }
        clear(&self.problem.body);
        clear(&self.content);
    }

    #[cfg(test)]
    pub fn banner_visible(&self) -> bool {
        self.slot.get_visible() && self.switch.get_visible()
    }

    #[cfg(test)]
    pub fn banner_text(&self) -> String {
        self.uses.root.tooltip_text().map(|t| t.to_string()).unwrap_or_default()
    }

    /// The part with the buttons: the drawing with tiles (wide) or the icon grid (narrow).
    #[cfg(test)]
    pub fn buttons_area(&self) -> Option<gtk::Widget> {
        view::find_named(self.content.upcast_ref(), "buttons")
    }
}

/// Changes the collected (unwritten) mouse, then the cross and check mark.
fn with_edit(ui: &Rc<Ui>, f: impl FnOnce(&mut Mouse)) {
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        f(m);
    }
    update_actions(ui);
}

fn profile_mut(m: &mut Mouse, index: u32) -> Option<&mut Profile> {
    m.profiles.iter_mut().find(|p| p.index == index)
}

fn shown(ui: &Ui) -> Option<Profile> {
    let pi = CTL.with(|c| c.borrow().as_ref().map(|c| c.profile))?;
    ui.edited.borrow().as_ref()?.profiles.iter().find(|p| p.index == pi).cloned()
}

fn centred_text(cr: &cairo::Context, text: &str, x: f64, baseline: f64, size: f64, c: (f64, f64, f64)) {
    cr.select_font_face(FONT, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    let w = cr.text_extents(text).map(|e| e.x_advance()).unwrap_or(0.0);
    cr.move_to(x - w / 2.0, baseline);
    cr.set_source_rgb(c.0, c.1, c.2);
    let _ = cr.show_text(text);
}

/// Rebuilds the tab from the collected mouse (profile switch, new read, other layout).
/// Focus and scroll position stay where they were.
pub fn render_mouse(ui: &Rc<Ui>) {
    let kept = view::keep(&ui.window, &ui.mouse_page, &ui.mouse_scroll);
    render_cards(ui);
    view::restore(&kept, &ui.mouse_page, &ui.mouse_scroll);
    let u = ui.clone();
    glib::idle_add_local_once(move || crate::check_layout(&u));
}

fn render_cards(ui: &Rc<Ui>) {
    BUILDS.with(|b| b.set(b.get() + 1));
    CTL.with(|d| *d.borrow_mut() = None);
    let v = &ui.mouse;
    v.clear_all();
    // Narrow: the switch button goes to the right end of its row.
    v.stretch.set_visible(!ui.wide.get());
    if let Some(status) = ui.mouse_status.borrow().clone() {
        v.show_problem(true);
        render_problem(ui, status);
        update_banner(ui);
        return;
    }
    let (Some(_), Some(m)) = (ui.base.borrow().clone(), ui.edited.borrow().clone()) else {
        v.show_problem(true);
        v.problem.body.append(&text_label("Čitam postavke miša…", &["dim"]));
        update_banner(ui);
        return;
    };
    let shown = ui.shown_profile.get().or(ui.live.borrow().live().map(|l| l.profile)).unwrap_or(0);
    let Some(p) = m.profiles.iter().find(|p| p.index == shown).cloned() else {
        v.show_problem(true);
        v.problem.body.append(&text_label("Miš nije vratio nijedan profil.", &["warn"]));
        update_banner(ui);
        return;
    };
    v.show_problem(false);
    if !p.leds.iter().any(|l| l.index == LED.with(|l| l.get())) {
        LED.with(|l| l.set(p.leds.first().map(|l| l.index).unwrap_or(0)));
    }
    let ctl = build_content(ui, &m, &p);
    CTL.with(|d| *d.borrow_mut() = Some(ctl));
    refresh(ui);
}

fn build_content(ui: &Rc<Ui>, m: &Mouse, p: &Profile) -> Ctl {
    let wide = ui.wide.get();
    let v = &ui.mouse;
    let pi = p.index;

    // Profiles 1–5 as circles (column on the left, or a row in a narrow window).
    let circle_info = Rc::new(RefCell::new(Vec::new()));
    let circles_box = gtk::Box::new(if wide { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, if wide { 16 } else { 6 });
    circles_box.set_widget_name("profiles");
    circles_box.set_valign(gtk::Align::Start);
    let mut circles = Vec::new();
    for prof in &m.profiles {
        let b = profile_circle(ui, prof.index, circle_info.clone(), if wide { 52 } else { 44 });
        circles_box.append(&b);
        circles.push(b);
    }

    let (rate_box, rate) = rate_widget(ui, p);
    rate_box.set_valign(gtk::Align::Start);
    rate_box.set_halign(gtk::Align::End);

    let drawing = Rc::new(svg::Drawing::default());
    drawing.set(art::mouse_svg(Some(p)));
    let options = action_options();
    let mut tiles = Vec::new();
    for b in &p.buttons {
        tiles.push(build_tile(ui, pi, b, &options));
    }
    let mut stage = None;

    if wide {
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        top.set_vexpand(true);
        top.append(&circles_box);
        let (overlay, area) = build_stage(&tiles, drawing.clone());
        // The report rate in the top right corner, over the stage (as in the picture).
        overlay.add_overlay(&rate_box);
        top.append(&overlay);
        v.content.append(&top);
        stage = Some(area);
    } else {
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        circles_box.set_hexpand(true);
        top.append(&circles_box);
        rate_box.set_valign(gtk::Align::Center);
        top.append(&rate_box);
        v.content.append(&top);
        v.content.append(&button_grid(&tiles));
    }
    if p.buttons.is_empty() {
        v.content.append(&text_label("Miš ne javlja tipke.", &["dim"]));
    }

    let (dpi_card, dpi) = build_dpi(ui, p);
    v.content.append(&dpi_card);

    let (light_row, light) = build_light(ui, p, wide);
    if wide {
        // Always at the right end of the row, after a stretch that takes what is left.
        let stretch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        stretch.set_hexpand(true);
        light_row.append(&stretch);
        light_row.append(&v.actions_slot);
        v.content.append(&light_row);
    } else {
        v.content.append(&light_row);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let stretch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        stretch.set_hexpand(true);
        row.append(&stretch);
        row.append(&v.actions_slot);
        v.content.append(&row);
    }

    Ctl { profile: pi, circles, circle_info, drawing, stage, tiles, rate, dpi, light }
}

/// A round button in the profile's lighting colours with its number.
fn profile_circle(ui: &Rc<Ui>, index: u32, info: Rc<RefCell<Vec<CircleInfo>>>, size: i32) -> gtk::Button {
    let d = gtk::DrawingArea::new();
    d.set_content_width(size);
    d.set_content_height(size);
    d.set_draw_func(move |_, cr, w, h| {
        let info = info.borrow();
        let Some(c) = info.iter().find(|c| c.index == index) else { return };
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let outer = w.min(h) as f64 / 2.0;
        let r = outer - 7.0;
        fill_looks(cr, cx, cy, r, &c.looks);
        if c.editing {
            cr.arc(cx, cy, outer - 2.0, 0.0, 2.0 * PI);
            cr.set_source_rgb(WHITE.0, WHITE.1, WHITE.2);
            cr.set_line_width(2.5);
            let _ = cr.stroke();
        }
        // The number on a small white disc (readable on every colour).
        cr.arc(cx, cy, r * 0.42, 0.0, 2.0 * PI);
        cr.set_source_rgb(WHITE.0, WHITE.1, WHITE.2);
        let _ = cr.fill();
        centred_text(cr, &(index + 1).to_string(), cx, cy + 5.0, 14.0, (0.03, 0.035, 0.04));
        if c.live {
            let (dx, dy) = (cx + r * 0.78, cy + r * 0.78);
            cr.arc(dx, dy, 6.5, 0.0, 2.0 * PI);
            cr.set_source_rgb(0.06, 0.08, 0.11);
            let _ = cr.fill();
            cr.arc(dx, dy, 4.5, 0.0, 2.0 * PI);
            cr.set_source_rgb(BLUE.0, BLUE.1, BLUE.2);
            let _ = cr.fill();
        }
    });
    let b = gtk::Button::new();
    b.set_child(Some(&d));
    b.add_css_class("pcircle");
    view::key(&b, &format!("prof-{index}"));
    let u = ui.clone();
    b.connect_clicked(move |_| {
        // Only opens the profile; the mouse is never switched from here.
        if u.shown_profile.get() == Some(index) {
            return;
        }
        u.open_level.set(None);
        u.shown_profile.set(Some(index));
        render_mouse(&u);
    });
    b
}

/// "⚡ 1000": the report rate, a click opens the choice.
fn rate_widget(ui: &Rc<Ui>, p: &Profile) -> (gtk::Box, Option<(gtk::DropDown, Vec<u32>)>) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    b.add_css_class("rate");
    b.append(&svg::icon("bolt", 20));
    let pi = p.index;
    match p.report_rate {
        Some(rate) if !p.report_rates.is_empty() => {
            let mut values = p.report_rates.clone();
            if !values.contains(&rate) {
                values.push(rate);
                values.sort_unstable();
            }
            let items: Vec<String> = values.iter().map(|r| r.to_string()).collect();
            let sel = values.iter().position(|r| *r == rate).unwrap_or(0);
            let d = view::dropdown(&items, sel, false);
            view::key(&d, "rate");
            set_tip(&d, &format!("Brzina javljanja: {rate} Hz"));
            let (u, vals) = (ui.clone(), values.clone());
            d.connect_selected_notify(move |d| {
                if syncing() {
                    return;
                }
                let Some(hz) = vals.get(d.selected() as usize).copied() else { return };
                with_edit(&u, |m| {
                    if let Some(p) = profile_mut(m, pi) {
                        p.report_rate = Some(hz);
                    }
                });
                refresh(&u);
            });
            b.append(&d);
            (b, Some((d, values)))
        }
        Some(rate) => {
            let l = gtk::Label::new(Some(&rate.to_string()));
            l.add_css_class("ratenum");
            set_tip(&b, &format!("Brzina javljanja: {rate} Hz"));
            b.append(&l);
            (b, None)
        }
        None => {
            b.append(&text_label("nepoznato", &["dim"]));
            set_tip(&b, "Brzina javljanja nije poznata");
            (b, None)
        }
    }
}

/// Puts the current values into the existing controls: profile circles, tiles, the drawing's
/// colours, the DPI scale and the open level, the lighting, the banner. Nothing is rebuilt,
/// so focus, open lists and the scroll position stay.
pub fn refresh(ui: &Rc<Ui>) {
    update_banner(ui);
    let live = ui.live.borrow().clone();
    let (Some(base), Some(m)) = (ui.base.borrow().clone(), ui.edited.borrow().clone()) else {
        update_actions(ui);
        return;
    };
    CTL.with(|d| {
        let d = d.borrow();
        let Some(c) = d.as_ref() else { return };
        let Some(p) = m.profiles.iter().find(|p| p.index == c.profile) else { return };
        SYNCING.with(|s| s.set(true));
        fill(ui, c, &base, &m, p, &live);
        SYNCING.with(|s| s.set(false));
    });
    update_actions(ui);
}

fn fill(ui: &Rc<Ui>, c: &Ctl, base: &Mouse, m: &Mouse, p: &Profile, live: &LiveState) {
    let pi = p.index;
    let used = live.live();
    let busy = ui.busy.get();

    // Profile circles.
    *c.circle_info.borrow_mut() = m
        .profiles
        .iter()
        .map(|x| CircleInfo {
            index: x.index,
            looks: art::profile_looks(x),
            editing: x.index == pi,
            live: used.map(|l| l.profile) == Some(x.index),
        })
        .collect();
    for (b, info) in c.circles.iter().zip(c.circle_info.borrow().iter()) {
        let mut t = labels::profile_title(info.index);
        if info.live {
            t.push_str(", miš ga sada koristi");
        }
        if info.editing {
            t.push_str(", uređuješ ga");
        }
        set_tip(b, &t);
        if let Some(d) = b.child() {
            d.queue_draw();
        }
    }

    // The drawing in the profile's colours.
    if c.drawing.set(art::mouse_svg(Some(p))) {
        if let Some(s) = &c.stage {
            s.queue_draw();
        }
    }

    // Tiles: icon of the action, or short text.
    for t in &c.tiles {
        let Some(b) = p.buttons.iter().find(|x| x.index == t.button) else { continue };
        match art::action_icon(&b.mapping) {
            Some(n) => {
                if *t.icon_name.borrow() != n {
                    svg::set_icon(&t.icon, n);
                    *t.icon_name.borrow_mut() = n.to_string();
                }
                t.icon.set_visible(true);
                t.text.set_visible(false);
            }
            None => {
                let short = art::action_short(&b.mapping);
                t.text.set_text(&art::break_after_plus(&short));
                for c in ["small", "tiny"] {
                    set_class(&t.text, c, art::tile_text_size(&short) == c);
                }
                t.text.set_visible(true);
                t.icon.set_visible(false);
            }
        }
        set_tip(&t.menu, &tile_tip(b));
        t.menu.set_sensitive(!busy);
        for (mapping, check) in &t.rows {
            let on = mapping.as_ref().is_some_and(|x| edit::same_mapping(x, &b.mapping));
            check.set_opacity(if on { 1.0 } else { 0.0 });
        }
    }

    // Report rate.
    if let Some((d, _)) = &c.rate {
        d.set_sensitive(!busy);
    }
    if let (Some((d, values)), Some(rate)) = (&c.rate, p.report_rate) {
        if let Some(pos) = values.iter().position(|v| *v == rate) {
            if d.selected() != pos as u32 {
                d.set_selected(pos as u32);
            }
        }
        set_tip(d, &format!("Brzina javljanja: {rate} Hz"));
    }

    if let Some(d) = &c.dpi {
        fill_dpi(ui, d, base, p, live);
    }
    if let Some(l) = &c.light {
        fill_light(l, p, busy);
    }
}

/// The line over the tab: the profile the mouse uses; when the edited profile is another one
/// (DPI, buttons and lighting are then felt only after switching the mouse to it), the button.
fn update_banner(ui: &Rc<Ui>) {
    let v = &ui.mouse;
    let edited = ui.edited.borrow();
    let ready = ui.mouse_status.borrow().is_none() && ui.base.borrow().is_some();
    let (true, Some(m), Some(edit_p)) = (ready, edited.as_ref(), ui.shown_profile.get()) else {
        v.slot.set_visible(false);
        return;
    };
    let profile = |i: u32| m.profiles.iter().find(|p| p.index == i);
    let looks = |i: u32| profile(i).map(art::profile_looks).unwrap_or_else(|| vec![Look::Off]);
    let used = ui.live.borrow().live().map(|l| l.profile);
    let other = used.is_some_and(|u| u != edit_p);
    match used {
        Some(u) => {
            let tip = if other { labels::other_profile_note(edit_p, u) } else { format!("Uređuješ profil {}, koji miš sada koristi.", edit_p + 1) };
            v.uses.set(Some((u, &looks(u))), other, &tip);
        }
        None => v.uses.set(None, true, &format!("Uređuješ profil {}. {}.", edit_p + 1, labels::LIVE_UNKNOWN)),
    }
    v.switch.set_visible(other);
    view::set_badge(&v.switch_badge, &looks(edit_p), Some(edit_p));
    set_tip(&v.switch, &labels::switch_profile_button(edit_p));
    v.switch.set_sensitive(!ui.busy.get() && !profile(edit_p).is_some_and(|p| p.disabled));
    v.slot.set_visible(true);
}

fn render_problem(ui: &Rc<Ui>, status: MouseStatus) {
    let body = &ui.mouse.problem.body;
    match status {
        MouseStatus::NotConnected => {
            body.append(&text_label(
                "Spoji miš i pritisni F5.",
                &["warn"],
            ));
        }
        MouseStatus::ServiceUnavailable(e) => {
            body.append(&text_label(&format!("Ne mogu razgovarati s mišem. {e}"), &["warn"]));
            body.append(&text_label(
                "Pokreni servis u terminalu:",
                &["dim", "small"],
            ));
            let cmd = text_label("sudo systemctl enable --now ratbagd", &["cmd"]);
            cmd.set_selectable(true);
            body.append(&cmd);
        }
        MouseStatus::Error(e) => {
            body.append(&text_label(&format!("Miš ne odgovara ispravno: {e}"), &["warn"]));
        }
        MouseStatus::Ready(_) => {}
    }
}

// ---------------------------------------------------------------------------
// Test hooks
// ---------------------------------------------------------------------------

/// The profile circles as they are drawn.
#[cfg(test)]
pub fn circles(_ui: &Rc<Ui>) -> Vec<CircleInfo> {
    CTL.with(|c| c.borrow().as_ref().map(|c| c.circle_info.borrow().clone()).unwrap_or_default())
}
