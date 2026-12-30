//! The confirmation window, shared by "Primijeni" (mouse) and "Vrati prvu kopiju" (mouse and
//! headset), and the same style for messages (a failed write…).
//!
//! On top: the circle of the written profile (of all of them when several) and, on the right,
//! "Miš koristi ④" (orange when that is not the profile written). Then the changes as tiles
//! old → new (the only part that scrolls), grouped under the profile's circle when several are
//! written, and the buttons: a cross (Odustani, focused at first, Esc does the same) and a wide
//! blue "Zapiši" / "Vrati".

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, glib};

use lhub::art::Look;
use lhub::confirm::{Device, Row, Sheet, Val};
use lhub::labels;

use crate::{svg, view};

const FONT: &str = "MonaspiceNe Nerd Font";
/// Widest the window gets (it is narrower in a narrow window).
pub const MAX_W: i32 = 480;
/// Narrowest window content with room for three tiles in a row.
const THREE_FROM: i32 = 440;

thread_local! {
    /// The last window and the sentence of each of its tiles (tests read them).
    static LAST: RefCell<Option<(adw::Dialog, Vec<(gtk::Box, String)>)>> = const { RefCell::new(None) };
}

/// The last window and its tiles with their accessible sentences.
#[cfg(test)]
pub fn last() -> Option<(adw::Dialog, Vec<(gtk::Box, String)>)> {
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

fn arrow() -> gtk::Label {
    let l = gtk::Label::new(Some("→"));
    l.add_css_class("carrow");
    l.set_valign(gtk::Align::Center);
    l
}

/// The fixed top: which profile (or the headset) on the left, the mouse's profile on the right.
/// With several profiles the circle is the one whose tiles are at the top of the list; the
/// returned stack holds them, named by their place in `sheet.groups`.
fn header(sheet: &Sheet) -> (gtk::Box, gtk::Stack) {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    h.add_css_class("chead");
    let circles = gtk::Stack::new();
    for (i, g) in sheet.groups.iter().enumerate() {
        if let Some(p) = g.profile {
            circles.add_named(&profile_circle(&g.looks, p + 1, 62), Some(&i.to_string()));
        }
    }
    if circles.first_child().is_some() {
        view::key(&circles, "confirm-profile");
        h.append(&circles);
    }
    match &sheet.used {
        None => h.append(&device_tile(sheet.device, 30)),
        Some(used) => {
            let mark = view::UsesMark::new();
            let tip = sheet.warning.clone().unwrap_or_else(|| match &used.profile {
                Some((p, _)) => format!("Miš koristi profil {}", p + 1),
                None => labels::LIVE_UNKNOWN.to_string(),
            });
            mark.set(used.profile.as_ref().map(|(p, l)| (*p, l.as_slice())), used.other, &tip);
            mark.root.set_hexpand(true);
            mark.root.set_halign(gtk::Align::End);
            view::key(&mark.root, "confirm-uses");
            h.append(&mark.root);
        }
    }
    (h, circles)
}

fn colour_circle(look: Look, new: bool) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    let size = if new { 40 } else { 24 };
    a.set_content_width(size);
    a.set_content_height(size);
    a.set_valign(gtk::Align::Center);
    a.add_css_class(if new { "cnew" } else { "cold" });
    a.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = if new { 15.0 } else { 11.0 };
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
    let (w, h) = if new { (48, 34) } else { (34, 24) };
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

/// Text too long for half a tile (a shortcut, a macro).
fn long(v: &Val) -> bool {
    matches!(v, Val::Text(t) if t.chars().count() > 8)
}

/// The two texts need the tile's whole width, one above the other: one is long, or both are close
/// to it ("PageDown" and "Ctrl+F12").
fn stacked(r: &Row) -> bool {
    let len = |v: &Val| if let Val::Text(t) = v { t.chars().count() } else { 0 };
    long(&r.old) || long(&r.new) || len(&r.old) + len(&r.new) >= 16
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
            // "0,0 s" or "100%" stay on one line; only longer text (a shortcut) may wrap.
            l.set_wrap(long(v));
            // A long one breaks between its keys, and inside one only when nothing else fits:
            // it never widens the window.
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
            let attrs = gtk::pango::AttrList::new();
            attrs.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
            l.set_attributes(Some(&attrs));
            l.set_max_width_chars(24);
            l.set_justify(gtk::Justification::Center);
            l.upcast()
        }
        Val::Look(look) => colour_circle(*look, new).upcast(),
        Val::Eq(bands) => eq_chart(bands, new).upcast(),
        Val::Icon(name) => {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            b.add_css_class("cval");
            b.add_css_class(side);
            b.append(&svg::icon(name, if new { 22 } else { 18 }));
            b.upcast()
        }
    };
    w.set_valign(gtk::Align::Center);
    // Under or above a long text an icon keeps its own width.
    w.set_halign(gtk::Align::Center);
    w.set_widget_name(if new { "confirm-new" } else { "confirm-old" });
    svg::set_tip(&w, tip);
    if let Val::Eq(_) = v {
        // The numbers for screen readers too (the chart alone says nothing).
        w.update_property(&[gtk::accessible::Property::Description(&format!("Ekvilizator, dB po pojasu: {tip}"))]);
    }
    w
}

/// One change as a tile: what (icons and a short tag) and old → new; under a value that cannot
/// come back, that warning over the tile's whole width.
fn tile(r: &Row, compact: bool) -> gtk::Box {
    // Screen readers read the whole sentence: "Logo: iz #FFDC00 u #E01B24".
    let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).accessible_role(gtk::AccessibleRole::Group).build();
    t.add_css_class("cchange");
    if compact {
        t.add_css_class("compact");
        t.set_spacing(0);
    }
    t.set_focusable(true);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    head.add_css_class("cwhat");
    // One height with and without an icon, so the values of a row of tiles line up.
    head.set_size_request(-1, 22);
    if !r.icon.is_empty() {
        head.append(&svg::icon(r.icon, 20));
    }
    if let Some(k) = r.kind {
        head.append(&svg::icon(k, 18));
    }
    if !r.tag.is_empty() {
        let l = gtk::Label::new(Some(&r.tag));
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_xalign(0.0);
        head.append(&l);
    }
    t.append(&head);
    let values = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    values.set_halign(gtk::Align::Center);
    values.set_size_request(-1, if compact { 36 } else { 40 });
    let arrow = arrow();
    // Long texts go one above the other, so each has the tile's whole width.
    if stacked(r) {
        values.set_orientation(gtk::Orientation::Vertical);
        values.set_spacing(0);
        arrow.set_text("↓");
    }
    values.append(&value(&r.old, &r.old_tip, false));
    values.append(&arrow);
    values.append(&value(&r.new, &r.new_tip, true));
    t.append(&values);
    if let Some(w) = &r.warn {
        t.add_css_class("lost");
        let wb = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        wb.add_css_class("cwarnline");
        wb.set_halign(gtk::Align::Center);
        wb.append(&svg::icon("upozorenje", 20));
        let l = gtk::Label::new(Some(w));
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        wb.append(&l);
        view::key(&wb, "confirm-lost");
        t.append(&wb);
    }
    svg::set_tip(&t, &r.name);
    t.update_property(&[gtk::accessible::Property::Label(&r.sentence)]);
    t
}

/// The tiles of one profile: its grid and each tile with "takes a whole row" (one with a warning
/// or with a long text).
struct Tiles {
    grid: gtk::Grid,
    items: Vec<(gtk::Box, bool)>,
    cols: Cell<i32>,
}

impl Tiles {
    fn new(rows: &[Row], compact: bool, out: &mut Vec<(gtk::Box, String)>) -> Tiles {
        let grid = gtk::Grid::new();
        grid.add_css_class("cgrid");
        grid.set_row_spacing(10);
        grid.set_column_spacing(10);
        grid.set_column_homogeneous(true);
        let whole_row = |r: &Row| r.warn.is_some() || stacked(r);
        let mut items: Vec<(gtk::Box, bool)> = rows.iter().map(|r| (tile(r, compact), whole_row(r))).collect();
        out.extend(items.iter().zip(rows).map(|((t, _), r)| (t.clone(), r.sentence.clone())));
        // The whole rows come first, so no row is left half empty above them.
        items.sort_by_key(|(_, wide)| !wide);
        Tiles { grid, items, cols: Cell::new(0) }
    }

    /// The narrowest a tile can be (those with a whole row to themselves do not count).
    fn min_width(&self) -> i32 {
        let narrow = self.items.iter().filter(|(_, wide)| !wide);
        narrow.map(|(t, _)| t.measure(gtk::Orientation::Horizontal, -1).0).max().unwrap_or(0)
    }

    /// Puts the tiles `cols` in a row (again, when the window's width asks for another number).
    fn arrange(&self, cols: i32) {
        if self.cols.replace(cols) == cols {
            return;
        }
        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        let (mut col, mut line) = (0, 0);
        for (t, wide) in &self.items {
            if *wide {
                self.grid.attach(t, 0, line, cols, 1);
                line += 1;
                continue;
            }
            self.grid.attach(t, col, line, 1, 1);
            col += 1;
            if col == cols {
                col = 0;
                line += 1;
            }
        }
        // A single tile still takes only its share of the width.
        for c in 0..cols {
            if self.grid.child_at(c, 0).is_none() {
                let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                self.grid.attach(&gap, c, 0, 1, 1);
            }
        }
    }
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
fn fit_scroll(scroll: &gtk::ScrolledWindow, child: &impl IsA<gtk::Widget>, parent: &impl IsA<gtk::Widget>, arrange: Rc<dyn Fn()>) {
    let (child, parent) = (child.as_ref(), parent.as_ref());
    arrange();
    fit_now(scroll, child, parent);
    let (s, c, p) = (scroll.downgrade(), child.downgrade(), parent.downgrade());
    let waiting = Rc::new(Cell::new(false));
    // Right after the layout, not during it.
    let refit = Rc::new(move || {
        if waiting.replace(true) {
            return;
        }
        let (s, c, p, waiting, arrange) = (s.clone(), c.clone(), p.clone(), waiting.clone(), arrange.clone());
        glib::idle_add_local_once(move || {
            waiting.set(false);
            if let (Some(s), Some(c), Some(p)) = (s.upgrade(), c.upgrade(), p.upgrade()) {
                arrange();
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

fn present(d: &adw::Dialog, parent: &impl IsA<gtk::Widget>, cancel: &gtk::Button, rows: Vec<(gtk::Box, String)>) {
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
    let (head, circles) = header(sheet);
    outer.append(&head);
    // Two tiles in a row; for many changes lower ones, three in a row when the window is wide
    // enough for them.
    let many = sheet.rows().count() > 4;
    let mut grids = Vec::new();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let mut rows = Vec::new();
    // The circles inside the list: one above every group but the first (that one is on top).
    let mut marks: Vec<(String, gtk::DrawingArea)> = Vec::new();
    for (i, g) in sheet.groups.iter().enumerate() {
        if g.rows.is_empty() {
            continue;
        }
        if list.first_child().is_some() {
            if let Some(p) = g.profile {
                let c = profile_circle(&g.looks, p + 1, 42);
                c.set_halign(gtk::Align::Start);
                c.add_css_class("cgroup");
                list.append(&c);
                marks.push((i.to_string(), c));
            }
        } else if g.profile.is_some() {
            circles.set_visible_child_name(&i.to_string());
        }
        let t = Tiles::new(&g.rows, many, &mut rows);
        list.append(&t.grid);
        grids.push(t);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&list));
    view::key(&scroll, "confirm-list");
    if let Some(first) = circles.visible_child_name().filter(|_| !marks.is_empty()) {
        // Once a group's circle has scrolled away, its tiles are never shown under another's.
        let l = list.downgrade();
        let show = Rc::new(move |adj: &gtk::Adjustment| {
            let Some(list) = l.upgrade() else { return };
            let passed = |c: &gtk::DrawingArea| c.compute_bounds(&list).is_some_and(|b| f64::from(b.y()) <= adj.value());
            let name = marks.iter().rev().find(|(_, c)| passed(c)).map(|(n, _)| n.as_str()).unwrap_or(first.as_str());
            circles.set_visible_child_name(name);
        });
        let s = show.clone();
        scroll.vadjustment().connect_value_changed(move |adj| s(adj));
        // A resize moves the tiles under the same scroll position; looked at after the layout.
        scroll.vadjustment().connect_changed(move |adj| {
            let (show, adj) = (show.clone(), adj.clone());
            glib::idle_add_local_once(move || show(&adj));
        });
    }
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
    let p = parent.as_ref().downgrade();
    let arrange: Rc<dyn Fn()> = Rc::new(move || {
        let Some(p) = p.upgrade() else { return };
        // Three only when the widest tile fits three times, with the two gaps and the body's margins.
        let widest = grids.iter().map(Tiles::min_width).max().unwrap_or(0);
        let room = content_width(&p) - 48;
        let cols = if many && content_width(&p) >= THREE_FROM && 3 * widest + 20 <= room { 3 } else { 2 };
        grids.iter().for_each(|g| g.arrange(cols));
    });
    // Measured once shown (with the window's style), so the list gets its real height.
    fit_scroll(&scroll, &list, parent, arrange);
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
    fit_scroll(&scroll, &n, parent, Rc::new(|| {}));
    d
}
