//! Window helpers shared by the "Miš" and "Slušalice" tabs: the short success line, colour
//! circles, keeping focus and scroll position across a rebuild, dropdowns and dialogs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use lhub::art::Look;

/// Each row of a drop-down list with its checkmark.
type CheckRows = Vec<(glib::WeakRef<gtk::ListItem>, gtk::Image)>;
/// Answers the colour picker: from its title and first colour, the chosen one (`None` = cancel).
type PickHook = Box<dyn Fn(&str, (u8, u8, u8)) -> Option<(u8, u8, u8)>>;
/// What a colour circle shows and the colour its picker opens on, shared.
pub type CircleState = Rc<RefCell<(Look, (u8, u8, u8))>>;

/// The app's font and colours where something is drawn (elsewhere they come from style.css).
pub const FONT: &str = "MonaspiceNe Nerd Font";
pub const BLUE: (f64, f64, f64) = (0x61 as f64 / 255.0, 0xD6 as f64 / 255.0, 1.0);
pub const WHITE: (f64, f64, f64) = (0.945, 0.945, 0.925);

pub fn text_label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// Shows warnings and errors under a page, with their classes; without `lines` the box is hidden.
/// Gives the cross that closes them, which the page places and connects itself.
pub fn message_lines<S: AsRef<str>>(b: &gtk::Box, lines: &[(S, &str)]) -> Option<gtk::Button> {
    clear(b);
    b.set_visible(!lines.is_empty());
    if lines.is_empty() {
        return None;
    }
    b.add_css_class("card");
    for (text, class) in lines {
        // Not selectable: a message must never take the keyboard focus.
        b.append(&text_label(text.as_ref(), &[class, "small"]));
    }
    Some(crate::svg::icon_button("x", 18, "Zatvori poruku"))
}

/// A one-line success message over the bottom of the page: it never moves the content and
/// disappears after 4 seconds.
pub struct Toast {
    pub label: gtk::Label,
    gen: Rc<Cell<u32>>,
}

const TOAST_TIME: Duration = Duration::from_secs(4);

impl Toast {
    pub fn new() -> Self {
        let label = gtk::Label::new(None);
        label.add_css_class("toast");
        label.set_halign(gtk::Align::Center);
        label.set_valign(gtk::Align::Start);
        label.set_margin_top(8);
        label.set_margin_start(12);
        label.set_margin_end(12);
        // Never cut with "…": in a narrow window it may take two lines.
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        // Narrow enough to stay clear of the button at the right of the profile note.
        label.set_max_width_chars(46);
        label.set_justify(gtk::Justification::Center);
        label.set_can_target(false);
        label.set_focusable(false);
        label.set_visible(false);
        Toast { label, gen: Rc::new(Cell::new(0)) }
    }

    pub fn show(&self, text: &str) {
        let g = self.gen.get().wrapping_add(1);
        self.gen.set(g);
        self.label.set_text(text);
        self.label.set_visible(true);
        let label = self.label.clone();
        let gen = self.gen.clone();
        // The timer only hides the message it was started for.
        glib::timeout_add_local_once(TOAST_TIME, move || {
            if gen.get() == g {
                label.set_visible(false);
            }
        });
    }

    pub fn hide(&self) {
        self.gen.set(self.gen.get().wrapping_add(1));
        self.label.set_visible(false);
    }

    pub fn visible_text(&self) -> Option<String> {
        self.label.get_visible().then(|| self.label.text().to_string())
    }
}

/// Wraps `content` so a toast can float over it.
/// The success line floats at the top centre of the page: over the profile note (Miš) or the
/// headband of the drawing (Slušalice), never over the controls at the bottom (effects, the
/// equalizer's bands). It takes no room, so nothing moves when it comes and goes.
pub fn with_toast(content: &impl IsA<gtk::Widget>, toast: &Toast) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_child(Some(content));
    o.add_overlay(&toast.label);
    o.set_vexpand(true);
    o
}

/// Names given to controls so focus can find the same control after a rebuild.
pub const KEY_PREFIX: &str = "k-";

pub fn key(w: &impl IsA<gtk::Widget>, name: &str) {
    w.set_widget_name(&format!("{KEY_PREFIX}{name}"));
}

/// Focus and scroll position of a page, taken before its cards are rebuilt.
pub struct Kept {
    pub focus: Option<String>,
    pub scroll: f64,
}

pub fn keep(window: &impl IsA<gtk::Window>, page: &impl IsA<gtk::Widget>, scroll: &gtk::ScrolledWindow) -> Kept {
    let mut focus = None;
    let mut w = gtk::prelude::GtkWindowExt::focus(window.as_ref());
    while let Some(x) = w {
        if !x.is_ancestor(page) {
            break;
        }
        let n = x.widget_name();
        if n.starts_with(KEY_PREFIX) {
            focus = Some(n.to_string());
            break;
        }
        w = x.parent();
    }
    Kept { focus, scroll: scroll.vadjustment().value() }
}

/// `root` or the first widget inside it that `wanted` accepts.
pub fn find(root: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if wanted(root) {
        return Some(root.clone());
    }
    let mut c = root.first_child();
    while let Some(w) = c {
        if let Some(f) = find(&w, wanted) {
            return Some(f);
        }
        c = w.next_sibling();
    }
    None
}

pub fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    find(root, &|w| w.widget_name() == name)
}

/// Puts focus back on the same control and the page back where it was.
pub fn restore(k: &Kept, page: &impl IsA<gtk::Widget>, scroll: &gtk::ScrolledWindow) {
    let adj = scroll.vadjustment();
    if let Some(name) = &k.focus {
        if let Some(w) = find_named(page.as_ref(), name) {
            w.grab_focus();
        }
    }
    let v = k.scroll;
    let put = move |adj: &gtk::Adjustment| {
        if (adj.value() - v).abs() > 0.5 {
            adj.set_value(v);
        }
    };
    put(&adj);
    // Once more after the new cards were measured (layout runs before default-idle sources).
    glib::idle_add_local_once(move || put(&adj));
}

/// A dropdown that opens on the current value; with `shrink` its button may shorten long
/// texts (the list always shows them whole).
pub fn dropdown(items: &[String], selected: usize, shrink: bool) -> gtk::DropDown {
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let d = gtk::DropDown::from_strings(&refs);
    d.set_selected(selected as u32);
    d.set_valign(gtk::Align::Center);
    if shrink {
        let f = gtk::SignalListItemFactory::new();
        f.connect_setup(|_, item| {
            let l = gtk::Label::new(None);
            l.set_xalign(0.0);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&l));
        });
        f.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let text = item.item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default();
            if let Some(l) = item.child().and_downcast::<gtk::Label>() {
                l.set_text(&text);
                l.set_tooltip_text(Some(&text));
            }
        });
        d.set_factory(Some(&f));
        // The list shows whole texts, with a checkmark right before the current choice
        // (GTK's own checkmark is gone once the list has its own rows).
        let rows: Rc<RefCell<CheckRows>> = Rc::default();
        let lf = gtk::SignalListItemFactory::new();
        let r = rows.clone();
        lf.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.add_css_class("ddcheck");
            check.set_opacity(0.0);
            row.append(&check);
            let l = gtk::Label::new(None);
            l.set_xalign(0.0);
            row.append(&l);
            item.set_child(Some(&row));
            r.borrow_mut().push((item.downgrade(), check));
        });
        let dd = d.downgrade();
        lf.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let text = item.item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default();
            let Some(row) = item.child() else { return };
            if let Some(l) = row.last_child().and_downcast::<gtk::Label>() {
                l.set_text(&text);
            }
            if let (Some(check), Some(dd)) = (row.first_child(), dd.upgrade()) {
                check.set_opacity(if item.position() == dd.selected() { 1.0 } else { 0.0 });
            }
        });
        let r = rows.clone();
        d.connect_selected_notify(move |dd| {
            r.borrow_mut().retain(|(item, check)| match item.upgrade() {
                Some(item) => {
                    check.set_opacity(if item.position() == dd.selected() { 1.0 } else { 0.0 });
                    true
                }
                None => false,
            });
        });
        d.set_list_factory(Some(&lf));
    }
    // GTK opens the list at its top (e.g. at 100 DPI); scroll it to the chosen value.
    if let Some(p) = find_popover(&d) {
        let dd = d.downgrade();
        p.connect_map(move |p| {
            let (dd, p) = (dd.clone(), p.clone());
            // The list stays invisible until it is centred on the chosen value, so it never
            // shows at the top first and then jumps.
            p.set_opacity(0.0);
            let shown = Rc::new(Cell::new(false));
            let show = {
                let (p, shown) = (p.clone(), shown.clone());
                move || {
                    if !shown.replace(true) {
                        p.set_opacity(1.0);
                    }
                }
            };
            // Never stays hidden, whatever happens.
            let fallback = show.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(250), fallback);
            // After the list got its size, otherwise GTK ignores the scroll.
            glib::idle_add_local_once(move || {
                let Some(dd) = dd.upgrade() else { return show() };
                let lv = find(p.upcast_ref(), &|w| w.is::<gtk::ListView>()).and_downcast::<gtk::ListView>();
                let Some(lv) = lv else { return show() };
                let pos = dd.selected();
                if pos == gtk::INVALID_LIST_POSITION {
                    return show();
                }
                lv.scroll_to(pos, gtk::ListScrollFlags::FOCUS, None);
                // Then put the chosen value in the middle of the list, and only then show it.
                let n = dd.model().map(|m| m.n_items()).unwrap_or(0);
                glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || {
                    if let (Some(adj), true) = (lv.vadjustment(), n > 0) {
                        adj.set_value(centred(pos, n, adj.upper(), adj.page_size()));
                    }
                    glib::idle_add_local_once(show);
                });
            });
        });
    }
    d
}

/// Scroll value that puts row `pos` of `n` in the middle of the visible part.
pub fn centred(pos: u32, n: u32, upper: f64, page: f64) -> f64 {
    let row = upper / n.max(1) as f64;
    let v = pos as f64 * row - (page - row) / 2.0;
    v.clamp(0.0, (upper - page).max(0.0))
}

pub fn find_popover(d: &gtk::DropDown) -> Option<gtk::Popover> {
    find(d.upcast_ref(), &|w| w.is::<gtk::Popover>()).and_downcast()
}

/// A confirmation dialog in the app's font and blue, about 480 px wide.
pub fn alert(heading: &str, body: &str) -> adw::AlertDialog {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_css_class("moji");
    // About 480 px wide when the window has room for it (a narrow window keeps the default).
    d.connect_map(|d| {
        set_class(d, "w480", d.root().is_some_and(|r| r.width() >= 560));
    });
    d
}

const OFF_GREY: (f64, f64, f64) = (0x39 as f64 / 255.0, 0x42 as f64 / 255.0, 0x4E as f64 / 255.0);
const RAINBOW: [(f64, f64, f64); 6] =
    [(1.0, 0.35, 0.35), (1.0, 0.85, 0.3), (0.4, 0.9, 0.5), (0.38, 0.84, 1.0), (0.45, 0.45, 1.0), (0.8, 0.4, 1.0)];

/// Fills a circle with how zones look: one colour, two halves, a rainbow or grey (off).
pub fn fill_looks(cr: &gtk::cairo::Context, cx: f64, cy: f64, r: f64, looks: &[Look]) {
    use std::f64::consts::PI;
    let parts: Vec<Look> = if looks.is_empty() { vec![Look::Off] } else { looks.to_vec() };
    let n = parts.len() as f64;
    for (i, look) in parts.iter().enumerate() {
        // Halves split vertically (left = first zone), as in the picture.
        let a0 = PI / 2.0 + i as f64 * 2.0 * PI / n;
        let a1 = PI / 2.0 + (i + 1) as f64 * 2.0 * PI / n;
        let slice = |b0: f64, b1: f64, c: (f64, f64, f64)| {
            cr.move_to(cx, cy);
            cr.arc(cx, cy, r, b0, b1);
            cr.close_path();
            cr.set_source_rgb(c.0, c.1, c.2);
            let _ = cr.fill();
        };
        match look {
            Look::Rainbow => {
                let k = RAINBOW.len() as f64;
                for (j, c) in RAINBOW.iter().enumerate() {
                    slice(a0 + (a1 - a0) * j as f64 / k, a0 + (a1 - a0) * (j + 1) as f64 / k, *c);
                }
            }
            Look::Color(c) => slice(a0, a1, (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0)),
            Look::Off => slice(a0, a1, OFF_GREY),
        }
    }
}

/// The light middle of a profile circle with the profile's number.
pub fn number_disc(cr: &gtk::cairo::Context, cx: f64, cy: f64, r: f64, number: &str, size: f64) {
    cr.arc(cx, cy, r, 0.0, 2.0 * std::f64::consts::PI);
    cr.set_source_rgb(1.0, 0.98, 0.9);
    let _ = cr.fill();
    cr.select_font_face(FONT, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
    cr.set_font_size(size);
    if let Ok(e) = cr.text_extents(number) {
        cr.move_to(cx - e.x_advance() / 2.0, cy + e.height() / 2.0);
    }
    cr.set_source_rgb(0.05, 0.06, 0.08);
    let _ = cr.show_text(number);
}

/// For the lines from a tile to its part on a device drawing.
pub fn leader_style(cr: &gtk::cairo::Context) {
    cr.set_source_rgba(WHITE.0, WHITE.1, WHITE.2, 0.42);
    cr.set_line_width(1.2);
}

/// The dots where those lines end.
pub fn leader_dots(cr: &gtk::cairo::Context, ends: &[(f64, f64)]) {
    cr.set_source_rgb(WHITE.0, WHITE.1, WHITE.2);
    for (x, y) in ends {
        cr.arc(*x, *y, 4.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.fill();
    }
}

/// A small profile circle: the lighting with the number on a white disc ("?" when not known).
pub fn badge(size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    a.set_valign(gtk::Align::Center);
    set_badge(&a, &[], None);
    a
}

pub fn set_badge(a: &gtk::DrawingArea, looks: &[Look], number: Option<u32>) {
    let looks = looks.to_vec();
    let text = number.map(|n| (n + 1).to_string()).unwrap_or_else(|| "?".into());
    // Tests read the number from the name.
    a.set_widget_name(&format!("badge-{text}"));
    a.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = cx.min(cy);
        fill_looks(cr, cx, cy, r, &looks);
        number_disc(cr, cx, cy, r * 0.54, &text, r * 0.72);
    });
    a.queue_draw();
}

/// "Miš koristi ④": the profile the mouse really uses; orange when the profile being edited or
/// written is not that one, or when it is not known.
pub struct UsesMark {
    pub root: gtk::Box,
    text: gtk::Label,
    badge: gtk::DrawingArea,
}

impl UsesMark {
    pub fn new() -> Self {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(8).accessible_role(gtk::AccessibleRole::Group).build();
        root.add_css_class("usesmark");
        root.set_valign(gtk::Align::Center);
        root.append(&crate::svg::icon("mouse", 22));
        let text = gtk::Label::new(None);
        root.append(&text);
        let badge = badge(28);
        root.append(&badge);
        UsesMark { root, text, badge }
    }

    /// `used` = number (from 0) and lighting of the profile in use, `None` when not known.
    pub fn set(&self, used: Option<(u32, &[Look])>, other: bool, tip: &str) {
        self.text.set_text(if used.is_some() { "Miš koristi" } else { "Profil miša nije poznat" });
        set_badge(&self.badge, used.map(|u| u.1).unwrap_or(&[]), used.map(|u| u.0));
        set_class(&self.root, "other", other || used.is_none());
        crate::svg::set_tip(&self.root, tip);
    }
}

thread_local! {
    /// Tests answer the colour picker themselves (no real picker window opens).
    static PICK_HOOK: RefCell<Option<PickHook>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn set_pick_hook(f: Option<PickHook>) {
    PICK_HOOK.with(|h| *h.borrow_mut() = f);
}

/// Opens the colour picker on `initial`; `on_pick` gets the chosen colour (not on cancel).
pub fn pick_color(w: &impl IsA<gtk::Widget>, title: &str, initial: (u8, u8, u8), on_pick: impl Fn((u8, u8, u8)) + 'static) {
    let hooked = PICK_HOOK.with(|h| h.borrow().as_ref().map(|f| f(title, initial)));
    if let Some(answer) = hooked {
        if let Some(c) = answer {
            on_pick(c);
        }
        return;
    }
    let dialog = gtk::ColorDialog::new();
    dialog.set_with_alpha(false);
    dialog.set_title(title);
    let c = initial;
    let rgba = gtk::gdk::RGBA::new(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, 1.0);
    let window = w.as_ref().root().and_downcast::<gtk::Window>();
    dialog.choose_rgba(window.as_ref(), Some(&rgba), gtk::gio::Cancellable::NONE, move |res| {
        if let Ok(c) = res {
            on_pick(((c.red() * 255.0).round() as u8, (c.green() * 255.0).round() as u8, (c.blue() * 255.0).round() as u8));
        }
    });
}

/// A round colour button (the colour, a rainbow for colour cycling, grey when off); a click
/// opens the colour chooser.
pub struct ColorCircle {
    pub button: gtk::Button,
    area: gtk::DrawingArea,
    state: CircleState,
}

impl ColorCircle {
    pub fn new(size: i32, title: &str, on_pick: impl Fn((u8, u8, u8)) + 'static) -> Self {
        let state: CircleState = Rc::new(RefCell::new((Look::Off, (0, 0, 0))));
        let area = gtk::DrawingArea::new();
        area.set_content_width(size);
        area.set_content_height(size);
        let st = state.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
            let r = w.min(h) as f64 / 2.0 - 1.5;
            fill_looks(cr, cx, cy, r, &[st.borrow().0]);
            cr.arc(cx, cy, r, 0.0, 2.0 * std::f64::consts::PI);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        });
        let button = gtk::Button::new();
        button.set_child(Some(&area));
        button.add_css_class("pcircle");
        button.set_valign(gtk::Align::Center);
        let (st, title) = (state.clone(), title.to_string());
        let on_pick = Rc::new(on_pick);
        button.connect_clicked(move |b| {
            let f = on_pick.clone();
            pick_color(b, &title, st.borrow().1, move |rgb| f(rgb));
        });
        ColorCircle { button, area, state }
    }

    pub fn set(&self, look: Look, rgb: (u8, u8, u8)) {
        if *self.state.borrow() != (look, rgb) {
            *self.state.borrow_mut() = (look, rgb);
            self.area.queue_draw();
        }
    }

    /// What the circle shows, shared (tests read it).
    pub fn rgb_handle(&self) -> CircleState {
        self.state.clone()
    }
}
