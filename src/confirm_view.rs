//! Step 4h: the confirmation window of izgled/potvrda.png, shared by "Primijeni" (mouse) and
//! "Vrati prvu kopiju" (mouse and headset), and the same style for messages (a failed write…).
//!
//! On top: the profile circle in its current lighting → the device (one circle and list per
//! profile when several are written; only the device icon when restoring). Then the orange
//! profile warning, the list of changes (the only part that scrolls) and the buttons: a cross
//! (Odustani, focused at first, Esc does the same) and a wide blue "Zapiši" / "Vrati".

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, glib};

use moji_uredjaji::art::Look;
use moji_uredjaji::confirm::{Device, Group, Row, Sheet, Val};

use crate::{svg, view};

const FONT: &str = "MonaspiceNe Nerd Font";
/// Widest the window gets (it is narrower in a narrow window).
pub const MAX_W: i32 = 480;

thread_local! {
    /// The last window and the sentence of each of its rows (tests read them).
    static LAST: RefCell<Option<(adw::Dialog, Vec<(gtk::ListBoxRow, String)>)>> = const { RefCell::new(None) };
}

/// The last window and its rows with their accessible sentences.
#[cfg(test)]
pub fn last() -> Option<(adw::Dialog, Vec<(gtk::ListBoxRow, String)>)> {
    LAST.with(|l| l.borrow().clone())
}

fn text_in(cr: &cairo::Context, text: &str, cx: f64, cy: f64, size: f64, c: (f64, f64, f64)) {
    cr.select_font_face(FONT, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    if let Ok(e) = cr.text_extents(text) {
        cr.move_to(cx - e.x_advance() / 2.0, cy + e.height() / 2.0);
    }
    cr.set_source_rgb(c.0, c.1, c.2);
    let _ = cr.show_text(text);
}

/// The profile circle: white ring, the profile's lighting, a white centre with its number.
pub fn profile_circle(looks: &[Look], number: u32, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    a.set_valign(gtk::Align::Center);
    a.add_css_class("cprofile");
    let looks = looks.to_vec();
    a.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = cx.min(cy) - 1.0;
        cr.arc(cx, cy, r, 0.0, 2.0 * PI);
        cr.set_source_rgb(0.95, 0.95, 0.93);
        cr.set_line_width(2.5);
        let _ = cr.stroke();
        view::fill_looks(cr, cx, cy, r - 5.0, &looks);
        cr.arc(cx, cy, r * 0.34, 0.0, 2.0 * PI);
        cr.set_source_rgb(1.0, 0.98, 0.9);
        let _ = cr.fill();
        text_in(cr, &number.to_string(), cx, cy, r * 0.42, (0.05, 0.06, 0.08));
    });
    svg::set_tip(&a, &format!("Profil {number}"));
    a
}

fn device_tile(d: Device, size: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("ctile");
    b.set_valign(gtk::Align::Center);
    b.append(&svg::icon(d.icon(), size));
    view::key(&b, "confirm-device");
    svg::set_tip(&b, if d == Device::Mouse { "Miš" } else { "Slušalice" });
    b
}

fn arrow(class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some("→"));
    l.add_css_class("carrow");
    l.add_css_class(class);
    l.set_valign(gtk::Align::Center);
    l
}

fn header(group: &Group, device: Device, size: i32) -> gtk::Box {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    h.set_halign(gtk::Align::Center);
    h.add_css_class("chead");
    if let Some(p) = group.profile {
        h.append(&profile_circle(&group.looks, p + 1, size));
        h.append(&arrow("big"));
    }
    h.append(&device_tile(device, (size as f64 * 0.42) as i32));
    h
}

fn colour_circle(look: Look, new: bool) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    let size = if new { 46 } else { 34 };
    a.set_content_width(size);
    a.set_content_height(size);
    a.set_valign(gtk::Align::Center);
    a.add_css_class(if new { "cnew" } else { "cold" });
    a.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = if new { 18.0 } else { 13.0 };
        if new {
            if let Look::Color(c) = look {
                // A soft glow around the new colour, as in the picture.
                let g = cairo::RadialGradient::new(cx, cy, r * 0.6, cx, cy, r + 5.0);
                let (rr, gg, bb) = (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
                g.add_color_stop_rgba(0.0, rr, gg, bb, 0.45);
                g.add_color_stop_rgba(1.0, rr, gg, bb, 0.0);
                cr.arc(cx, cy, r + 5.0, 0.0, 2.0 * PI);
                let _ = cr.set_source(&g);
                let _ = cr.fill();
            }
        }
        cr.push_group();
        view::fill_looks(cr, cx, cy, r, &[look]);
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(if new { 1.0 } else { 0.8 });
    });
    a
}

/// A small equalizer: one column per band from the zero line (up = more, down = less).
fn eq_chart(bands: &[i8], new: bool) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    let (w, h) = if new { (72, 40) } else { (58, 32) };
    a.set_content_width(w);
    a.set_content_height(h);
    a.add_css_class("ceq");
    a.add_css_class(if new { "cnew" } else { "cold" });
    let bands = bands.to_vec();
    a.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        let (w, h) = (w as f64, h as f64);
        let n = bands.len().max(1) as f64;
        let mid = h / 2.0;
        let max = bands.iter().map(|b| b.unsigned_abs()).max().unwrap_or(1).max(6) as f64;
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.3);
        cr.rectangle(0.0, mid - 0.5, w, 1.0);
        let _ = cr.fill();
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
        let step = w / n;
        let bar = (step * 0.62).max(2.0);
        for (i, b) in bands.iter().enumerate() {
            let x = i as f64 * step + (step - bar) / 2.0;
            let len = (*b as f64 / max) * (mid - 1.0);
            let (y, hh) = if len >= 0.0 { (mid - len, len) } else { (mid, -len) };
            cr.rectangle(x, y, bar, hh.max(1.5));
        }
        let _ = cr.fill();
    });
    a
}

fn value(v: &Val, tip: &str, new: bool) -> gtk::Widget {
    let side = if new { "cnew" } else { "cold" };
    let w: gtk::Widget = match v {
        Val::Num(t) => {
            let l = gtk::Label::new(Some(t));
            l.add_css_class("cnum");
            l.add_css_class(side);
            l.upcast()
        }
        Val::Text(t) => {
            let l = gtk::Label::new(Some(t));
            l.add_css_class("ctext");
            l.add_css_class(side);
            l.set_wrap(true);
            l.set_max_width_chars(12);
            l.set_justify(gtk::Justification::Center);
            l.upcast()
        }
        Val::Look(look) => colour_circle(*look, new).upcast(),
        Val::Eq(bands) => eq_chart(bands, new).upcast(),
        Val::Icon(name) => {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            b.add_css_class("cval");
            b.add_css_class(side);
            b.append(&svg::icon(name, if new { 26 } else { 22 }));
            b.upcast()
        }
    };
    w.set_valign(gtk::Align::Center);
    w.set_widget_name(if new { "confirm-new" } else { "confirm-old" });
    svg::set_tip(&w, tip);
    if let Val::Eq(_) = v {
        // The numbers for screen readers too (the chart alone says nothing).
        w.update_property(&[gtk::accessible::Property::Description(&format!("Ekvilizator, dB po pojasu: {tip}"))]);
    }
    w
}

fn row_widget(r: &Row) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.add_css_class("crow");
    line.append(&svg::icon(r.icon, 22));
    let name = gtk::Label::new(Some(&r.name));
    name.set_xalign(0.0);
    name.set_hexpand(true);
    name.set_wrap(true);
    name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    name.add_css_class("cname");
    line.append(&name);
    // Old and new each have a fixed column so the arrows line up.
    let cols = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let old = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    old.set_size_request(64, -1);
    let ov = value(&r.old, &r.old_tip, false);
    ov.set_halign(gtk::Align::Center);
    ov.set_hexpand(true);
    old.append(&ov);
    let new = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    new.set_size_request(72, -1);
    let nv = value(&r.new, &r.new_tip, true);
    nv.set_halign(gtk::Align::Center);
    nv.set_hexpand(true);
    new.append(&nv);
    cols.append(&old);
    cols.append(&arrow("small"));
    cols.append(&new);
    line.append(&cols);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.append(&line);
    if let Some(w) = &r.warn {
        let wb = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        wb.add_css_class("cwarnline");
        wb.append(&svg::icon("upozorenje", 18));
        let l = gtk::Label::new(Some(w));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        wb.append(&l);
        view::key(&wb, "confirm-lost");
        body.append(&wb);
    }
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);
    row.set_child(Some(&body));
    // Screen readers read the whole sentence: "Logo: iz #FFDC00 u #E01B24".
    row.update_property(&[gtk::accessible::Property::Label(&r.sentence)]);
    row
}

/// A box of orange (or red) lines with an icon in front, like the profile warning.
fn notice(icon: &str, lines: &[(String, &str)], key: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.add_css_class("cnotice");
    let i = svg::icon(icon, 22);
    i.set_valign(gtk::Align::Start);
    b.append(&i);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (t, class) in lines {
        let l = gtk::Label::new(Some(t));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_hexpand(true);
        l.add_css_class(class);
        col.append(&l);
    }
    if lines.iter().any(|(_, c)| *c == "bad") {
        b.add_css_class("bad");
    }
    b.append(&col);
    view::key(&b, key);
    b
}

fn buttons(d: &adw::Dialog, ok: Option<(&'static str, &'static str)>, on_ok: Rc<dyn Fn()>) -> (gtk::Box, gtk::Button) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("cbuttons");
    let cancel = svg::icon_button("x", 24, "Odustani");
    cancel.add_css_class("ccancel");
    view::key(&cancel, "confirm-cancel");
    let dw = d.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = dw.upgrade() {
            d.close();
        }
    });
    row.append(&cancel);
    if let Some((icon, label)) = ok {
        let b = gtk::Button::new();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        inner.set_halign(gtk::Align::Center);
        inner.append(&svg::icon(icon, 24));
        inner.append(&gtk::Label::new(Some(label)));
        b.set_child(Some(&inner));
        b.add_css_class("cok");
        b.set_hexpand(true);
        view::key(&b, "confirm-ok");
        let dw = d.downgrade();
        b.connect_clicked(move |_| {
            if let Some(d) = dw.upgrade() {
                d.close();
            }
            on_ok();
        });
        row.append(&b);
    } else {
        cancel.set_hexpand(true);
        svg::set_tip(&cancel, "Zatvori");
    }
    (row, cancel)
}

fn new_dialog() -> (adw::Dialog, gtk::Box) {
    let d = adw::Dialog::new();
    d.add_css_class("moji");
    d.add_css_class("confirm");
    d.set_content_width(MAX_W);
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 16);
    outer.add_css_class("cbody");
    d.set_child(Some(&outer));
    (d, outer)
}

/// Size of the window around `parent`.
fn window_size(parent: &impl IsA<gtk::Widget>) -> (i32, i32) {
    let w = parent.as_ref();
    match w.root() {
        Some(r) => (r.width(), r.height()),
        None => (w.width(), w.height()),
    }
}

/// The widget to present on: the window's content (a widget inside the window).
fn anchor(parent: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let p = parent.as_ref();
    if let Some(w) = p.downcast_ref::<adw::ApplicationWindow>() {
        w.content().unwrap_or_else(|| p.clone())
    } else if p.is::<gtk::Window>() {
        p.first_child().unwrap_or_else(|| p.clone())
    } else {
        p.clone()
    }
}

/// Width of the window's content (the same rule as in `present`).
fn content_width(parent: &impl IsA<gtk::Widget>) -> i32 {
    let (w, _) = window_size(parent);
    if w > 0 {
        MAX_W.min(w - 24).max(300)
    } else {
        MAX_W
    }
}

/// The list shows at its natural height up to the room the window has; only above that it
/// scrolls. (A dialog would otherwise give the scrolled list its minimum height.) It follows the
/// window while the dialog is open, so the buttons always stay visible.
fn fit_scroll(scroll: &gtk::ScrolledWindow, child: &impl IsA<gtk::Widget>, parent: &impl IsA<gtk::Widget>) {
    let (child, parent) = (child.as_ref(), parent.as_ref());
    fit_now(scroll, child, parent);
    let (s, c, p) = (scroll.downgrade(), child.downgrade(), parent.downgrade());
    let waiting = Rc::new(Cell::new(false));
    // Right after the layout, not during it.
    let refit = Rc::new(move || {
        if waiting.replace(true) {
            return;
        }
        let (s, c, p, waiting) = (s.clone(), c.clone(), p.clone(), waiting.clone());
        glib::idle_add_local_once(move || {
            waiting.set(false);
            if let (Some(s), Some(c), Some(p)) = (s.upgrade(), c.upgrade(), p.upgrade()) {
                fit_now(&s, &c, &p);
                update_fade(&s);
            }
        });
    });
    let r = refit.clone();
    scroll.vadjustment().connect_changed(move |_| r());
    let s = scroll.downgrade();
    scroll.vadjustment().connect_value_changed(move |_| {
        if let Some(s) = s.upgrade() {
            update_fade(&s);
        }
    });
    if let Some(surface) = parent.native().and_then(|n| n.surface()) {
        let id = surface.connect_layout(move |_, _, _| refit());
        let id = Cell::new(Some(id));
        scroll.connect_destroy(move |_| {
            if let Some(id) = id.take() {
                surface.disconnect(id);
            }
        });
    }
}

/// Gives the list its height from what it and the other parts (top, warnings, buttons) need.
fn fit_now(scroll: &gtk::ScrolledWindow, child: &gtk::Widget, parent: &gtk::Widget) {
    // The real width once laid out (the window may be narrower than at first).
    let inner = if scroll.width() > 0 { scroll.width() } else { content_width(parent) - 48 };
    let nat = child.measure(gtk::Orientation::Vertical, inner).1;
    let mut others = 0;
    let outer = scroll.parent().and_then(|p| if p.is::<gtk::Overlay>() { p.parent() } else { Some(p) });
    if let Some(outer) = &outer {
        let mut c = outer.first_child();
        while let Some(w) = c {
            if !scroll.is_ancestor(&w) && w.is_visible() {
                others += w.measure(gtk::Orientation::Vertical, inner).1 + 16;
            }
            c = w.next_sibling();
        }
    }
    let (_, h) = window_size(parent);
    let height = nat.min((h - others - BODY_MARGINS - AROUND).max(96));
    if height == scroll.min_content_height() && height == scroll.max_content_height() {
        return;
    }
    // GTK refuses a minimum above the maximum, so the maximum is lifted first.
    scroll.set_max_content_height(-1);
    scroll.set_min_content_height(height);
    scroll.set_max_content_height(height);
}

/// The body's margins (24 + 22) and the room the dialog keeps around itself in the window.
const BODY_MARGINS: i32 = 46;
const AROUND: i32 = 60;

thread_local! {
    static FADES: RefCell<Vec<(glib::WeakRef<gtk::ScrolledWindow>, glib::WeakRef<gtk::Widget>)>> = const { RefCell::new(Vec::new()) };
}

/// The list in an overlay with a soft fade over its bottom edge, shown while there is more below.
fn with_fade(scroll: &gtk::ScrolledWindow) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_child(Some(scroll));
    let fade = gtk::Box::new(gtk::Orientation::Vertical, 0);
    fade.add_css_class("cfade");
    fade.set_valign(gtk::Align::End);
    fade.set_size_request(-1, 36);
    fade.set_can_target(false);
    fade.set_visible(false);
    view::key(&fade, "confirm-fade");
    o.add_overlay(&fade);
    FADES.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|(s, _)| s.upgrade().is_some());
        f.push((scroll.downgrade(), fade.upcast_ref::<gtk::Widget>().downgrade()));
    });
    o
}

fn update_fade(scroll: &gtk::ScrolledWindow) {
    let adj = scroll.vadjustment();
    let more = adj.upper() - adj.page_size() - adj.value() > 1.0;
    FADES.with(|f| {
        for (s, fade) in f.borrow().iter() {
            if s.upgrade().as_ref() == Some(scroll) {
                if let Some(fade) = fade.upgrade() {
                    fade.set_visible(more);
                }
            }
        }
    });
}

fn present(d: &adw::Dialog, parent: &impl IsA<gtk::Widget>, cancel: &gtk::Button, rows: Vec<(gtk::ListBoxRow, String)>) {
    // At most 480 px, less in a narrow window (it must fit at 400 px).
    d.set_content_width(content_width(parent));
    // libadwaita opens a separate window when the app window is not resizable (only the
    // fixed --size of screenshots): resizable for that moment, so it opens inside.
    let win = parent.as_ref().root().and_downcast::<gtk::Window>().filter(|w| !w.is_resizable());
    if let Some(w) = &win {
        w.set_resizable(true);
    }
    d.present(Some(&anchor(parent)));
    if let Some(w) = &win {
        w.set_resizable(false);
    }
    // Odustani has the focus at first: Enter or Space never writes by accident.
    d.set_focus(Some(cancel));
    cancel.grab_focus();
    LAST.with(|l| *l.borrow_mut() = Some((d.clone(), rows)));
}

/// The confirmation for `sheet`. `on_ok` runs after "Zapiši" / "Vrati" (never on Odustani/Esc).
pub fn show(parent: &impl IsA<gtk::Widget>, sheet: &Sheet, on_ok: impl Fn() + 'static) -> adw::Dialog {
    let (d, outer) = new_dialog();
    let several = sheet.groups.len() > 1;
    // Top: profile → device (writing one profile) or the device (restoring / several profiles).
    if sheet.restoring || several {
        let h = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        h.set_halign(gtk::Align::Center);
        h.add_css_class("chead");
        if sheet.restoring {
            h.append(&device_tile(sheet.device, 30));
        } else {
            for g in &sheet.groups {
                if let Some(p) = g.profile {
                    h.append(&profile_circle(&g.looks, p + 1, 52));
                }
            }
            h.append(&arrow("big"));
            h.append(&device_tile(sheet.device, 30));
        }
        outer.append(&h);
    } else if let Some(g) = sheet.groups.first() {
        outer.append(&header(g, sheet.device, 72));
    }
    if let Some(w) = &sheet.warning {
        outer.append(&notice(sheet.device.icon(), &[(w.clone(), "warn")], "confirm-warning"));
    }
    let list = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let mut rows = Vec::new();
    for g in &sheet.groups {
        if g.rows.is_empty() {
            continue;
        }
        if several {
            // Each profile: its own circle and its own list.
            let h = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            h.add_css_class("cgroup");
            if let Some(p) = g.profile {
                h.append(&profile_circle(&g.looks, p + 1, 36));
                let l = gtk::Label::new(Some(&format!("Profil {}", p + 1)));
                l.add_css_class("cname");
                h.append(&l);
            }
            list.append(&h);
        }
        let lb = gtk::ListBox::new();
        lb.set_selection_mode(gtk::SelectionMode::None);
        lb.add_css_class("clist");
        for r in &g.rows {
            let w = row_widget(r);
            lb.append(&w);
            rows.push((w, r.sentence.clone()));
        }
        list.append(&lb);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&list));
    view::key(&scroll, "confirm-list");
    outer.append(&with_fade(&scroll));
    // What cannot come back stays visible under the list (it never scrolls away).
    if !sheet.notes.is_empty() {
        let lines: Vec<(String, &str)> = sheet.notes.iter().map(|n| (n.clone(), "warn")).collect();
        outer.append(&notice("upozorenje", &lines, "confirm-notes"));
    }
    let ok = if sheet.restoring { ("hist", "Vrati") } else { ("check", "Zapiši") };
    let (row, cancel) = buttons(&d, Some(ok), Rc::new(on_ok));
    outer.append(&row);
    present(&d, parent, &cancel, rows);
    // Measured once shown (with the window's style), so the list gets its real height.
    fit_scroll(&scroll, &list, parent);
    d
}

/// A message in the same style: the device on top, lines of text (class "bad", "warn" or "dim")
/// and a cross; with `restore`, also "Vrati" (opens Vrati prvu kopiju).
pub fn message(parent: &impl IsA<gtk::Widget>, device: Device, lines: &[(String, &str)], restore: Option<Rc<dyn Fn()>>) -> adw::Dialog {
    let (d, outer) = new_dialog();
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    h.set_halign(gtk::Align::Center);
    h.add_css_class("chead");
    h.append(&device_tile(device, 30));
    outer.append(&h);
    let icon = if lines.iter().any(|(_, c)| *c == "bad" || *c == "warn") { "upozorenje" } else { device.icon() };
    let n = notice(icon, lines, "confirm-message");
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&n));
    outer.append(&with_fade(&scroll));
    let (row, cancel) = match restore {
        Some(f) => buttons(&d, Some(("hist", "Vrati")), f),
        None => buttons(&d, None, Rc::new(|| {})),
    };
    outer.append(&row);
    present(&d, parent, &cancel, Vec::new());
    fit_scroll(&scroll, &n, parent);
    d
}
