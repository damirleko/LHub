//! The DPI card: the scale with a dot per level, the open level's controls, and levels locked
//! because their value cannot be set again.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{cairo, gdk, glib};

use lhub::art;
use lhub::labels;
use lhub::levels;
use lhub::mouse::{Dpi, Mouse, Profile, Resolution};
use lhub::onboard;

use crate::svg::{self, set_tip};
use crate::view::{self, set_class, text_label, BLUE, WHITE};
use crate::Ui;

use super::live::{switch_job, LiveState};
use super::{centred_text, refresh, shown, syncing, with_edit, CONTROLS};

/// DPI scale: room left and right of the track, smallest distance between two dots (so their
/// numbers never overlap and each can be picked), height.
const DPI_PAD: f64 = 34.0;
pub const DPI_GAP: f64 = 58.0;
const DPI_H: i32 = 80;
const DPI_TRACK_Y: f64 = 46.0;
const AMBER: (f64, f64, f64) = (0.910, 0.690, 0.494);

thread_local! {
    /// (profile, level) with a special value (not on libratbag's list) the person unlocked.
    static UNLOCKED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
}

/// The level as read from the mouse (before any change in the app).
fn read_level(ui: &Ui, pi: u32, ri: u32) -> Option<Resolution> {
    ui.base.borrow().as_ref()?.profile(pi)?.level(ri).cloned()
}

/// A level whose value as read is not on libratbag's list stays locked (no drag, keys, typing
/// or switching off) until it is unlocked in its row, because that value cannot be set again.
fn locked(ui: &Ui, pi: u32, ri: u32) -> bool {
    let Some(r) = read_level(ui, pi, ri) else { return false };
    if r.disabled || !levels::is_special(&r) || UNLOCKED.with(|u| u.borrow().contains(&(pi, ri))) {
        return false;
    }
    // Still the value read from the mouse (a level already changed is no longer locked).
    let now = ui.edited.borrow().as_ref().and_then(|m| m.profile(pi)?.level(ri).cloned());
    now.is_none_or(|n| !n.disabled && n.dpi == r.dpi)
}

fn unlock(ui: &Rc<Ui>, pi: u32, ri: u32) {
    UNLOCKED.with(|u| {
        let mut u = u.borrow_mut();
        if !u.contains(&(pi, ri)) {
            u.push((pi, ri));
        }
    });
    refresh(ui);
}

pub(super) fn relock_all() {
    UNLOCKED.with(|u| u.borrow_mut().clear());
}

/// Values level `ri` can take: the offered ones plus its value as read, in order of size.
fn level_choices(ui: &Ui, pi: u32, r: &Resolution) -> Vec<u32> {
    levels::choices(r, read_level(ui, pi, r.index).as_ref())
}

/// What the DPI scale shows.
#[derive(Default, Clone, Debug)]
pub struct DpiModel {
    /// (level index, dpi, default) of the enabled levels.
    pub dots: Vec<(u32, u32, bool)>,
    pub offered: Vec<u32>,
    pub open: Option<u32>,
    /// The level the mouse uses, when it uses this profile.
    pub live: Option<u32>,
    /// Levels whose value is not on libratbag's list (cannot be set again once changed).
    pub special: Vec<u32>,
    /// Levels locked against changes.
    pub locked: Vec<u32>,
}

impl DpiModel {
    fn range(&self) -> (u32, u32) {
        let min = self.offered.iter().copied().min().unwrap_or(100);
        let max = self.offered.iter().copied().max().unwrap_or(25600);
        (min, max)
    }
}

/// Pixel x of every dot on a scale `w` wide: logarithmic, then kept `DPI_GAP` apart.
fn dot_xs(m: &DpiModel, w: f64) -> Vec<f64> {
    let (min, max) = m.range();
    let (x0, x1) = (DPI_PAD, (w - DPI_PAD).max(DPI_PAD + 1.0));
    let raw: Vec<f64> = m.dots.iter().map(|(_, d, _)| x0 + art::dpi_frac(*d, min, max).clamp(0.0, 1.0) * (x1 - x0)).collect();
    art::spread(&raw, DPI_GAP, x0, x1)
}

pub(super) struct DpiControls {
    area: gtk::DrawingArea,
    model: Rc<RefCell<DpiModel>>,
    now: gtk::Box,
    now_warn: gtk::Label,
    spin: gtk::SpinButton,
    act: gtk::Button,
    def: gtk::Button,
    off: gtk::Button,
    unlock: gtk::Button,
    plus: gtk::Button,
}

/// The DPI card: "gauge" (what the mouse uses now in its tooltip), the scale, and under it the
/// open level's exact value, "aktivna", "zadana", "isključi" and "+".
pub(super) fn build_dpi(ui: &Rc<Ui>, p: &Profile) -> (gtk::Box, Option<DpiControls>) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("card");
    card.add_css_class("dpicard");
    card.set_widget_name("dpi");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, if ui.wide.get() { 12 } else { 4 });
    let now = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    now.append(&svg::icon("gauge", 28));
    now.add_css_class("accent");
    now.set_valign(gtk::Align::Center);
    view::key(&now, "mouse-now");
    row.append(&now);
    card.append(&row);
    let now_warn = text_label("", &["warn", "small"]);
    now_warn.set_visible(false);
    if p.resolutions.is_empty() {
        row.append(&text_label("DPI nije pročitan", &["warn"]));
        return (card, None);
    }
    let pi = p.index;
    let model = Rc::new(RefCell::new(DpiModel::default()));
    let area = build_scale(ui, pi, &model);
    row.append(&area);

    // The open level.
    let lrow = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    lrow.set_widget_name("level-row");
    lrow.set_margin_start(if ui.wide.get() { 40 } else { 0 });
    let spin = value_field(ui, p);
    lrow.append(&spin);
    let act = active_button(ui, pi);
    lrow.append(&act);
    let def = default_button(ui, pi);
    lrow.append(&def);
    let off = off_button(ui, pi);
    lrow.append(&off);
    let unlock_b = unlock_button(ui, pi);
    if ui.wide.get() {
        lrow.append(&unlock_b);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    lrow.append(&spacer);
    lrow.append(&now_warn);
    let plus = add_button(ui, pi);
    lrow.append(&plus);
    card.append(&lrow);
    if !ui.wide.get() {
        // Narrow: under the level's controls, so the row still fits.
        unlock_b.set_halign(gtk::Align::Start);
        card.append(&unlock_b);
    }
    (card, Some(DpiControls { area, model, now, now_warn, spin, act, def, off, unlock: unlock_b, plus }))
}

/// The scale: a click on a dot opens its level, dragging and the arrows change it.
fn build_scale(ui: &Rc<Ui>, pi: u32, model: &Rc<RefCell<DpiModel>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(DPI_H);
    area.set_hexpand(true);
    area.set_focusable(true);
    area.set_focus_on_click(true);
    area.add_css_class("dpiscale");
    view::key(&area, "dpi-scale");
    let star = svg::Svg::new(&svg::icon_source("star").replace("currentColor", "#B4B4AE"));
    let m = model.clone();
    area.set_draw_func(move |a, cr, w, _| draw_scale(cr, &m.borrow(), w as f64, a.has_focus(), star.as_ref()));
    drag_dots(ui, pi, &area, model);
    scale_keys(ui, pi, &area);
    let a2 = area.clone();
    area.connect_has_focus_notify(move |_| a2.queue_draw());
    area
}

fn draw_scale(cr: &cairo::Context, m: &DpiModel, w: f64, focus: bool, star: Option<&svg::Svg>) {
    let xs = dot_xs(m, w);
    let (x0, x1) = (DPI_PAD, w - DPI_PAD);
    let ty = DPI_TRACK_Y;
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(6.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    cr.move_to(x0, ty);
    cr.line_to(x1, ty);
    let _ = cr.stroke();
    // Blue up to the level the mouse uses (as in the picture).
    if let Some(i) = m.live.and_then(|l| m.dots.iter().position(|d| d.0 == l)) {
        cr.set_source_rgb(BLUE.0, BLUE.1, BLUE.2);
        cr.move_to(x0, ty);
        cr.line_to(xs[i], ty);
        let _ = cr.stroke();
    }
    for (dot, x) in m.dots.iter().zip(xs) {
        draw_dot(cr, m, *dot, x, focus, star);
    }
}

fn draw_dot(cr: &cairo::Context, m: &DpiModel, (idx, dpi, def): (u32, u32, bool), x: f64, focus: bool, star: Option<&svg::Svg>) {
    let ty = DPI_TRACK_Y;
    let live = m.live == Some(idx);
    let open = m.open == Some(idx);
    let r = if live { 14.0 } else { 10.0 };
    if live {
        cr.arc(x, ty, r + 5.0, 0.0, 2.0 * PI);
        cr.set_source_rgba(BLUE.0, BLUE.1, BLUE.2, 0.22);
        let _ = cr.fill();
    }
    let special = m.special.contains(&idx);
    cr.arc(x, ty, r, 0.0, 2.0 * PI);
    let c = if live { BLUE } else if special { AMBER } else { WHITE };
    cr.set_source_rgb(c.0, c.1, c.2);
    let _ = cr.fill();
    if special {
        // A special value: amber dashed ring (and amber number). Closer around the big
        // dot of the level in use, so it stays clear of its number.
        cr.arc(x, ty, r + if live { 6.5 } else { 8.5 }, 0.0, 2.0 * PI);
        cr.set_source_rgb(AMBER.0, AMBER.1, AMBER.2);
        cr.set_line_width(1.5);
        cr.set_dash(&[3.0, 3.0], 0.0);
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }
    if open {
        // White ring = the level open below (blue while the scale has the focus).
        cr.arc(x, ty, r + 4.0, 0.0, 2.0 * PI);
        let c = if focus { BLUE } else { WHITE };
        cr.set_source_rgb(c.0, c.1, c.2);
        cr.set_line_width(2.5);
        let _ = cr.stroke();
    }
    let (size, col) = if live { (22.0, BLUE) } else if special { (15.0, AMBER) } else { (15.0, WHITE) };
    // The big number of the level in use sits higher, above its ring.
    centred_text(cr, &dpi.to_string(), x, if live { ty - 26.0 } else { ty - 22.0 }, size, col);
    if let (true, Some(s)) = (def, star) {
        s.render(cr, x - 7.0, ty + 17.0, 14.0, 14.0);
    }
}

/// Press on a dot opens it; dragging moves it over the values the mouse offers.
fn drag_dots(ui: &Rc<Ui>, pi: u32, area: &gtk::DrawingArea, model: &Rc<RefCell<DpiModel>>) {
    let drag = gtk::GestureDrag::new();
    let start: Rc<Cell<Option<(u32, f64)>>> = Rc::default();
    let (u, m2, s2, aw) = (ui.clone(), model.clone(), start.clone(), area.downgrade());
    drag.connect_drag_begin(move |_, x, _| {
        let Some(a) = aw.upgrade() else { return };
        a.grab_focus();
        // No tooltip while a dot is dragged.
        a.set_has_tooltip(false);
        let m = m2.borrow().clone();
        let xs = dot_xs(&m, a.width() as f64);
        match art::dot_at(&xs, x, 18.0) {
            Some(i) => {
                let idx = m.dots[i].0;
                s2.set(if m.locked.contains(&idx) { None } else { Some((idx, xs[i])) });
                if u.open_level.get() != Some(idx) {
                    u.open_level.set(Some(idx));
                    refresh(&u);
                }
            }
            None => s2.set(None),
        }
    });
    let (u, aw) = (ui.clone(), area.downgrade());
    drag.connect_drag_update(move |_, dx, _| {
        let (Some((idx, x)), Some(a)) = (start.get(), aw.upgrade()) else { return };
        if dx.abs() >= 2.0 {
            drag_level_to(&u, pi, idx, x + dx, a.width() as f64);
        }
    });
    let aw = area.downgrade();
    drag.connect_drag_end(move |_, _, _| {
        if let Some(a) = aw.upgrade() {
            a.set_has_tooltip(true);
        }
    });
    area.add_controller(drag);
}

/// Left and right change the open level, up and down open another one.
fn scale_keys(ui: &Rc<Ui>, pi: u32, area: &gtk::DrawingArea) {
    let keys_ctl = gtk::EventControllerKey::new();
    let u = ui.clone();
    keys_ctl.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gdk::Key::Left | gdk::Key::KP_Left => Some(false),
            gdk::Key::Right | gdk::Key::KP_Right => Some(true),
            _ => None,
        };
        if let Some(up) = step {
            step_open_level(&u, pi, up);
            return glib::Propagation::Stop;
        }
        let pick = match key {
            gdk::Key::Up | gdk::Key::Page_Up => Some(true),
            gdk::Key::Down | gdk::Key::Page_Down => Some(false),
            _ => None,
        };
        if let Some(next) = pick {
            open_neighbour(&u, next);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    area.add_controller(keys_ctl);
}

/// The open level's exact value.
fn value_field(ui: &Rc<Ui>, p: &Profile) -> gtk::SpinButton {
    let pi = p.index;
    let (min, max) = {
        let all: Vec<u32> = p.resolutions.iter().flat_map(|r| r.supported.iter().copied()).collect();
        (all.iter().copied().min().unwrap_or(100), all.iter().copied().max().unwrap_or(25600))
    };
    let spin = gtk::SpinButton::with_range(min.min(100) as f64, max.max(25600) as f64, 50.0);
    spin.set_numeric(true);
    spin.set_width_chars(5);
    spin.set_digits(0);
    spin.add_css_class("dpispin");
    view::key(&spin, "dpi-value");
    set_tip(&spin, "Točan DPI otvorene razine");
    let u = ui.clone();
    spin.connect_value_changed(move |s| {
        if syncing() {
            return;
        }
        let Some(open) = u.open_level.get() else { return };
        let Some(r) = shown(&u).and_then(|p| p.level(open).cloned()) else { return };
        let cur = levels::value(&r);
        if locked(&u, pi, open) {
            s.set_value(cur as f64);
            return;
        }
        let v = s.value().round() as u32;
        let values = level_choices(&u, pi, &r);
        // The arrows go to the next value the mouse offers; a typed number to the closest one.
        let target = if v.abs_diff(cur) == 50 {
            art::dpi_step(cur, &values, v > cur).unwrap_or(cur)
        } else {
            values.iter().copied().min_by_key(|x| x.abs_diff(v)).unwrap_or(cur)
        };
        set_level_dpi(&u, pi, open, target);
    });
    spin
}

/// "aktivna": switches the mouse to the open level at once.
fn active_button(ui: &Rc<Ui>, pi: u32) -> gtk::Button {
    let act = svg::icon_button("gauge", 20, "Postavi kao aktivnu");
    view::key(&act, "set-active");
    let u = ui.clone();
    act.connect_clicked(move |_| {
        let Some(ri) = u.open_level.get() else { return };
        let active = shown(&u).and_then(|p| p.level(ri).map(|r| r.active)).unwrap_or(true);
        if !active {
            switch_job(&u, move |m| onboard::switch_level(m, pi, ri));
        }
    });
    act
}

fn default_button(ui: &Rc<Ui>, pi: u32) -> gtk::Button {
    let def = svg::icon_button("star", 20, "Postavi kao zadanu");
    view::key(&def, "lvl-def");
    let u = ui.clone();
    def.connect_clicked(move |_| {
        let Some(ri) = u.open_level.get() else { return };
        with_edit(&u, |m| {
            if let Some(p) = m.profile_mut(pi) {
                let _ = levels::make_default(p, ri);
            }
        });
        refresh(&u);
    });
    def
}

fn off_button(ui: &Rc<Ui>, pi: u32) -> gtk::Button {
    let off = svg::icon_button("off", 20, "Isključi razinu");
    view::key(&off, "lvl-off");
    let u = ui.clone();
    off.connect_clicked(move |_| {
        let Some(ri) = u.open_level.get() else { return };
        if locked(&u, pi, ri) {
            return;
        }
        let mut done = false;
        with_edit(&u, |m| {
            if let Some(p) = m.profile_mut(pi) {
                done = levels::set_enabled(p, ri, false).is_ok();
            }
        });
        if done {
            u.open_level.set(None);
        }
        refresh(&u);
    });
    off
}

fn unlock_button(ui: &Rc<Ui>, pi: u32) -> gtk::Button {
    let unlock_b = gtk::Button::new();
    let ub = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    ub.append(&svg::icon("lokot", 18));
    ub.append(&gtk::Label::new(Some("Otključaj")));
    unlock_b.set_child(Some(&ub));
    unlock_b.add_css_class("ib");
    unlock_b.add_css_class("unlock");
    view::key(&unlock_b, "lvl-unlock");
    unlock_b.set_visible(false);
    let u = ui.clone();
    unlock_b.connect_clicked(move |_| {
        if let Some(ri) = u.open_level.get() {
            unlock(&u, pi, ri);
        }
    });
    unlock_b
}

/// "+": switches on the first level that is off, at 800 DPI.
fn add_button(ui: &Rc<Ui>, pi: u32) -> gtk::Button {
    let plus = svg::icon_button("plus", 20, "Dodaj razinu (800 DPI)");
    view::key(&plus, "lvl-add");
    let u = ui.clone();
    plus.connect_clicked(move |_| {
        let Some(p) = shown(&u) else { return };
        let Some(r) = p.resolutions.iter().find(|r| r.disabled).cloned() else { return };
        let start = if r.supported.contains(&levels::ENABLED_START_DPI) || r.supported.is_empty() {
            levels::ENABLED_START_DPI
        } else {
            r.supported.iter().copied().min_by_key(|x| x.abs_diff(levels::ENABLED_START_DPI)).unwrap_or(levels::ENABLED_START_DPI)
        };
        with_edit(&u, |m| {
            if let Some(p) = m.profile_mut(pi) {
                if levels::set_enabled(p, r.index, true).is_ok() {
                    if let Some(x) = p.level_mut(r.index) {
                        x.dpi = Dpi::Single(start);
                    }
                }
            }
        });
        u.open_level.set(Some(r.index));
        refresh(&u);
    });
    plus
}

fn set_level_dpi(ui: &Rc<Ui>, pi: u32, ri: u32, v: u32) {
    with_edit(ui, |m| {
        if let Some(x) = m.profile_mut(pi).and_then(|p| p.level_mut(ri)) {
            x.dpi = Dpi::Single(v);
        }
    });
    refresh(ui);
}

/// Dragging a dot to pixel `x` of a scale `w` wide: the closest value the mouse offers.
fn drag_level_to(ui: &Rc<Ui>, pi: u32, ri: u32, x: f64, w: f64) {
    let Some(p) = shown(ui) else { return };
    let Some(r) = p.level(ri) else { return };
    if locked(ui, pi, ri) {
        return;
    }
    let model = CONTROLS.with(|c| c.borrow().as_ref().and_then(|c| c.dpi.as_ref().map(|d| d.model.borrow().clone())));
    let Some(model) = model else { return };
    let (min, max) = model.range();
    let frac = ((x - DPI_PAD) / (w - 2.0 * DPI_PAD).max(1.0)).clamp(0.0, 1.0);
    // The scale's own range, then the closest value this level accepts.
    let all: Vec<u32> = if r.supported.is_empty() { vec![] } else { level_choices(ui, pi, r) };
    let Some(v) = art::dpi_at(frac, &all).or_else(|| art::dpi_at(frac, &[min, max])) else { return };
    let cur = levels::value(r);
    if v != cur && !r.supported.is_empty() {
        set_level_dpi(ui, pi, ri, v);
    }
}

fn step_open_level(ui: &Rc<Ui>, pi: u32, up: bool) {
    let Some(ri) = ui.open_level.get() else { return };
    let Some(r) = shown(ui).and_then(|p| p.level(ri).cloned()) else { return };
    if r.disabled || locked(ui, pi, ri) || r.supported.is_empty() {
        return;
    }
    let cur = levels::value(&r);
    if let Some(v) = art::dpi_step(cur, &level_choices(ui, pi, &r), up) {
        set_level_dpi(ui, pi, ri, v);
    }
}

fn open_neighbour(ui: &Rc<Ui>, next: bool) {
    let Some(p) = shown(ui) else { return };
    let mut on: Vec<(u32, u32)> = p
        .resolutions
        .iter()
        .filter(|r| !r.disabled)
        .map(|r| (r.index, levels::value(r)))
        .collect();
    on.sort_by_key(|(i, d)| (*d, *i));
    let pos = on.iter().position(|(i, _)| Some(*i) == ui.open_level.get()).unwrap_or(0);
    let new = if next { (pos + 1).min(on.len().saturating_sub(1)) } else { pos.saturating_sub(1) };
    if let Some((i, _)) = on.get(new) {
        ui.open_level.set(Some(*i));
        refresh(ui);
    }
}

pub(super) fn fill_dpi(ui: &Rc<Ui>, c: &DpiControls, base: &Mouse, p: &Profile, live: &LiveState) {
    let pi = p.index;
    let used = live.live();
    let mouse_uses_this = used.map(|l| l.profile) == Some(pi);
    let busy = ui.busy.get();

    // What the mouse uses now (read from the mouse itself): the gauge's tooltip.
    match live {
        LiveState::Known(l) => {
            let dpi = base.profile(l.profile).and_then(|x| x.level(l.level)).map(|r| r.dpi.label());
            set_tip(&c.now, &labels::mouse_now(l.profile, l.level, dpi.as_deref()));
            c.now_warn.set_visible(false);
        }
        LiveState::Unknown(why) => {
            set_tip(&c.now, &format!("{}: {why}", labels::LIVE_UNKNOWN));
            c.now_warn.set_text(labels::LIVE_UNKNOWN);
            c.now_warn.set_visible(true);
        }
        LiveState::Unread => {
            set_tip(&c.now, "Čitam što miš sada koristi…");
            c.now_warn.set_visible(false);
        }
    }

    // The open level: kept if it is still on, otherwise the one in use, otherwise the first.
    let open = ui
        .open_level
        .get()
        .filter(|i| p.level(*i).is_some_and(|r| !r.disabled))
        .or_else(|| p.resolutions.iter().find(|r| r.active && !r.disabled).map(|r| r.index))
        .or_else(|| p.resolutions.iter().find(|r| !r.disabled).map(|r| r.index));
    ui.open_level.set(open);
    {
        let mut m = c.model.borrow_mut();
        m.dots = p
            .resolutions
            .iter()
            .filter(|r| !r.disabled)
            .map(|r| (r.index, levels::value(r), r.default))
            .collect();
        m.offered = p.resolutions.iter().find(|r| !r.supported.is_empty()).map(|r| r.supported.clone()).unwrap_or_default();
        m.open = open;
        m.live = p.resolutions.iter().find(|r| r.active).map(|r| r.index);
        m.special = p.resolutions.iter().filter(|r| !r.disabled && levels::is_special(r)).map(|r| r.index).collect();
        m.locked = p.resolutions.iter().filter(|r| locked(ui, pi, r.index)).map(|r| r.index).collect();
    }
    c.area.queue_draw();
    c.plus.set_visible(p.resolutions.iter().any(|r| r.disabled));
    c.plus.set_sensitive(!busy);
    // What is changed while the mouse is being written would be lost with the read after it.
    c.area.set_sensitive(!busy);

    let Some(r) = open.and_then(|o| p.level(o)) else {
        for w in [c.act.upcast_ref::<gtk::Widget>(), c.def.upcast_ref(), c.off.upcast_ref(), c.spin.upcast_ref()] {
            w.set_sensitive(false);
        }
        c.unlock.set_visible(false);
        set_tip(&c.area, "DPI: nijedna razina nije uključena");
        return;
    };
    let current = levels::value(r);
    let tags = levels::tags(r);
    let tail = if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) };
    let is_locked = locked(ui, pi, r.index);
    let special_tip = levels::is_special(r).then(|| levels::special_tip(&r.dpi.label()));
    let lock_tail = if is_locked { " Zaključano: otključaj je gumbom Otključaj u redu ispod." } else { "" };
    // Short tooltip; what the keys do goes to the description screen readers read.
    let short = format!("Razina {}: {current} DPI", r.index + 1);
    c.area.set_tooltip_text(Some(&match &special_tip {
        Some(t) => format!("{short}. {t}"),
        None => short.clone(),
    }));
    c.area.update_property(&[
        gtk::accessible::Property::Label(&format!("DPI, razina {}: {current}{tail}", r.index + 1)),
        gtk::accessible::Property::Description(&format!(
            "{}Strelice lijevo i desno mijenjaju vrijednost, gore i dolje biraju razinu.{lock_tail}",
            special_tip.as_ref().map(|t| format!("{t} ")).unwrap_or_default()
        )),
    ]);
    if (c.spin.value() - current as f64).abs() > 0.5 {
        c.spin.set_value(current as f64);
    }
    c.spin.set_sensitive(!busy && !is_locked);
    set_class(&c.spin, "special", special_tip.is_some());
    set_tip(&c.spin, special_tip.as_deref().unwrap_or("Točan DPI otvorene razine"));
    c.unlock.set_visible(is_locked);
    c.unlock.set_sensitive(!busy);
    if let Some(t) = &special_tip {
        set_tip(&c.unlock, &format!("Otključaj razinu {}. {t}", r.index + 1));
    }

    // "aktivna" switches the mouse at once; only for the profile it uses, and only to a level the
    // mouse itself has on (not one switched on here and not written yet).
    let off_on_mouse = base.profile(pi).and_then(|x| x.level(r.index)).is_some_and(|x| x.disabled);
    let act_why = if r.active {
        None
    } else if let Some(why) = levels::activate_blocked(r) {
        Some(why.to_string())
    } else if off_on_mouse {
        Some("Razina na mišu još nije uključena. Prvo zapiši promjene.".to_string())
    } else if used.is_none() {
        Some(labels::LIVE_UNKNOWN.to_string() + ".")
    } else if !mouse_uses_this {
        Some(format!("Miš koristi drugi profil. Prvo prebaci miš na profil {}.", pi + 1))
    } else {
        None
    };
    set_class(&c.act, "on", r.active);
    c.act.set_sensitive(!r.active && act_why.is_none() && !busy);
    set_tip(
        &c.act,
        &if r.active {
            "Aktivna razina: miš je sada koristi".to_string()
        } else {
            act_why.unwrap_or_else(|| "Postavi kao aktivnu (miš se odmah prebacuje)".into())
        },
    );
    let def_block = levels::default_blocked(r);
    set_class(&c.def, "on", r.default);
    c.def.set_sensitive(!r.default && def_block.is_none() && !busy);
    set_tip(&c.def, if r.default { "Zadana razina" } else { def_block.unwrap_or("Postavi kao zadanu") });
    let off_block = levels::disable_blocked(r);
    c.off.set_sensitive(off_block.is_none() && !is_locked && !busy);
    match (&special_tip, off_block) {
        (_, Some(why)) => set_tip(&c.off, why),
        (Some(t), None) if is_locked => set_tip(&c.off, &format!("{t} Ponovno uključivanje ne vraća tu vrijednost. Prvo otključaj razinu.")),
        (Some(t), None) => set_tip(&c.off, &format!("Isključi razinu. {t}")),
        (None, None) => set_tip(&c.off, "Isključi razinu"),
    }
}

/// The DPI scale as drawn: model and the x of every dot (at the scale's real width).
#[cfg(test)]
pub fn dpi_scale(_ui: &Rc<Ui>) -> Option<(DpiModel, Vec<f64>, f64)> {
    CONTROLS.with(|c| {
        let c = c.borrow();
        let d = c.as_ref()?.dpi.as_ref()?;
        let m = d.model.borrow().clone();
        let w = d.area.width() as f64;
        let xs = dot_xs(&m, w);
        Some((m, xs, w))
    })
}

/// Presses on the DPI scale at `x` and drags to `to` (as the drag gesture does).
#[cfg(test)]
pub fn press_and_drag_dpi(ui: &Rc<Ui>, x: f64, to: f64) {
    let Some((m, xs, w)) = dpi_scale(ui) else { return };
    let Some(i) = art::dot_at(&xs, x, 18.0) else { return };
    let idx = m.dots[i].0;
    if ui.open_level.get() != Some(idx) {
        ui.open_level.set(Some(idx));
        refresh(ui);
    }
    let pi = CONTROLS.with(|c| c.borrow().as_ref().map(|c| c.profile)).unwrap_or(0);
    if (to - x).abs() >= 2.0 {
        drag_level_to(ui, pi, idx, xs[i] + (to - x), w);
    }
}
