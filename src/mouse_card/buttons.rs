//! The mouse's buttons: a tile for each with its list of actions, around the drawing (wide) or as
//! a grid (narrow), and catching a key for "Druga tipka…".

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use lhub::art;
use lhub::edit;
use lhub::keys::{self, Captured, Mods};
use lhub::labels;
use lhub::mouse::{self, Mapping, Mouse};

use crate::svg::{self, set_tip};
use crate::view;
use crate::Ui;

use super::{refresh, with_edit};
#[cfg(test)]
use super::CONTROLS;

/// Last entry of every button list: catch any key or combination.
const OTHER_KEY: &str = "Druga tipka…";
/// Button tile around the drawing (px).
const TILE: f64 = 48.0;
/// Room for a "G7" label next to a tile.
const LABEL: f64 = 40.0;
/// Smallest and largest scale of the drawing (1248×2088). At the smallest the six tiles on the
/// left still do not touch.
const MIN_SCALE: f64 = 0.16;
const MAX_SCALE: f64 = 0.42;

/// One button tile: a menu button with the action's icon (or short text) and its list.
pub(super) struct TileControls {
    pub(super) button: u32,
    pub(super) menu: gtk::MenuButton,
    pub(super) icon: gtk::DrawingArea,
    pub(super) icon_name: RefCell<String>,
    pub(super) text: gtk::Label,
    /// Each row of the list (`None` = "Druga tipka…") and its checkmark.
    pub(super) rows: Vec<(Option<Mapping>, gtk::Widget)>,
}

/// Actions offered for a button. Keyboard keys are single keys (see Piper issue 1076).
pub(super) fn action_options() -> Vec<Mapping> {
    let mut v: Vec<Mapping> = (1..=5).map(Mapping::Button).collect();
    for s in [1, 9, 10, 7, 11, 12, 13, 2, 3, 4, 5, 17] {
        v.push(Mapping::Special(mouse::SPECIAL_BASE + s));
    }
    for k in [1, 28, 57, 15, 14, 113, 114, 115, 164, 163, 165] {
        v.push(Mapping::Key(k));
    }
    v.push(Mapping::None);
    v
}

/// Name of a button in tooltips: "Tipka G7", "Lijeva tipka".
fn button_title(i: u32) -> String {
    match art::mouse_tile_label(i) {
        Some(g) => format!("Tipka {g}"),
        None => labels::g502_button_name(i),
    }
}

/// "Tipka G7: DPI dolje" (keyboard keys add how they are sent).
pub(super) fn tile_tip(b: &mouse::Button) -> String {
    let mut t = format!("{}: {}", button_title(b.index), labels::mapping_text(&b.mapping));
    if labels::needs_key_note(std::slice::from_ref(b)) {
        t.push_str(". Šalje se kao kratki makro; nakon zapisivanja isprobaj tipku.");
    }
    t
}

fn action_row(icon: Option<&str>, text: &str) -> (gtk::ListBoxRow, gtk::Widget) {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let ic: gtk::Widget = match icon {
        Some(n) => svg::icon(n, 18).upcast(),
        None => {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            b.set_size_request(18, 18);
            b.upcast()
        }
    };
    h.append(&ic);
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_hexpand(true);
    h.append(&l);
    let check = svg::icon("check", 16);
    check.add_css_class("ddcheck");
    check.set_opacity(0.0);
    h.append(&check);
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&h));
    (row, check.upcast())
}

/// What a row of a button's list does.
enum RowKind {
    Other,
    Action(Mapping),
    KeysHeader,
}

/// The header of the keyboard group: its name and an arrow (› closed, ⌄ open).
fn group_row(text: &str, open: bool) -> gtk::ListBoxRow {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_hexpand(true);
    l.add_css_class("grouphead");
    h.append(&l);
    let a = gtk::Label::new(Some(if open { "⌄" } else { "›" }));
    a.add_css_class("grouparrow");
    h.append(&a);
    let row = gtk::ListBoxRow::new();
    row.add_css_class("group");
    row.set_child(Some(&h));
    set_group_open(&row, open);
    row
}

fn set_group_open(row: &gtk::ListBoxRow, open: bool) {
    if let Some(a) = row.first_child().and_then(|h| h.last_child()).and_downcast::<gtk::Label>() {
        a.set_text(if open { "⌄" } else { "›" });
    }
    row.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
    let name = row.first_child().and_then(|h| h.first_child()).and_downcast::<gtk::Label>().map(|l| l.text().to_string()).unwrap_or_default();
    set_tip(row, &format!("{name}: {}", if open { "zatvori popis tipki" } else { "otvori popis tipki" }));
}

/// The list of a button's actions, in its popover.
struct ActionList {
    pop: gtk::Popover,
    list: gtk::ListBox,
    /// Each action and its checkmark, as in `TileControls`.
    rows: Vec<(Option<Mapping>, gtk::Widget)>,
    /// What each row of the list does, in order.
    kinds: Vec<RowKind>,
    key_rows: Rc<RefCell<Vec<gtk::ListBoxRow>>>,
}

fn action_list(b: &mouse::Button, options: &[Mapping]) -> ActionList {
    let mut values: Vec<Mapping> = options.to_vec();
    if !values.iter().any(|o| edit::same_mapping(o, &b.mapping)) {
        values.insert(0, b.mapping.clone()); // e.g. an existing macro stays selectable
    }
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    // "Druga tipka…" first, then the mouse's own actions, then the keyboard keys in their own
    // group (closed unless the button already sends one of them), so the list is short.
    let mut rows = Vec::new();
    let mut kinds: Vec<RowKind> = Vec::new();
    let (row, check) = action_row(None, OTHER_KEY);
    list.append(&row);
    rows.push((None, check));
    kinds.push(RowKind::Other);
    let is_key = |m: &Mapping| matches!(m, Mapping::Key(_));
    for m in values.iter().filter(|m| !is_key(m)) {
        let (row, check) = action_row(art::action_icon(m), &labels::mapping_text(m));
        list.append(&row);
        rows.push((Some(m.clone()), check));
        kinds.push(RowKind::Action(m.clone()));
    }
    let keys: Vec<Mapping> = values.iter().filter(|m| is_key(m)).cloned().collect();
    let key_rows: Rc<RefCell<Vec<gtk::ListBoxRow>>> = Rc::default();
    if !keys.is_empty() {
        let open = keys.iter().any(|k| edit::same_mapping(k, &b.mapping));
        let header = group_row("Tipkovnica", open);
        view::key(&header, &format!("keys-group-{}", b.index));
        list.append(&header);
        kinds.push(RowKind::KeysHeader);
        for m in &keys {
            let (row, check) = action_row(None, &labels::mapping_text(m));
            row.add_css_class("keyrow");
            row.set_visible(open);
            list.append(&row);
            key_rows.borrow_mut().push(row);
            rows.push((Some(m.clone()), check));
            kinds.push(RowKind::Action(m.clone()));
        }
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_max_content_height(380);
    scroll.set_child(Some(&list));
    let pop = gtk::Popover::new();
    pop.add_css_class("actionlist");
    pop.set_child(Some(&scroll));
    focus_current(&pop, &list);
    ActionList { pop, list, rows, kinds, key_rows }
}

/// The popover opens with the focus on the current action.
fn focus_current(pop: &gtk::Popover, list: &gtk::ListBox) {
    let l2 = list.clone();
    pop.connect_show(move |_| {
        let mut c = l2.first_child();
        while let Some(r) = c {
            // The group header has an arrow, not a check mark: never focus it here.
            let action = !r.has_css_class("group") && r.get_visible();
            if action && r.first_child().and_then(|h| h.last_child()).is_some_and(|k| k.opacity() > 0.5) {
                let r = r.clone();
                glib::idle_add_local_once(move || {
                    r.grab_focus();
                });
                break;
            }
            c = r.next_sibling();
        }
    });
}

/// A tile for one mouse button: icon of its action (or short text), list of actions on click.
pub(super) fn build_tile(ui: &Rc<Ui>, pi: u32, b: &mouse::Button, options: &[Mapping]) -> TileControls {
    let menu = gtk::MenuButton::new();
    menu.add_css_class("tile");
    view::key(&menu, &format!("btn-{}", b.index));
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Center);
    let icon = svg::icon("off", 24);
    let text = gtk::Label::new(None);
    text.add_css_class("tiletext");
    text.set_wrap(true);
    // Breaks only where the text allows it (after "+"), never inside a word.
    text.set_wrap_mode(gtk::pango::WrapMode::Word);
    text.set_max_width_chars(9);
    text.set_justify(gtk::Justification::Center);
    inner.append(&icon);
    inner.append(&text);
    menu.set_child(Some(&inner));

    let ActionList { pop, list, rows, kinds, key_rows } = action_list(b, options);
    menu.set_popover(Some(&pop));
    let (u, pw) = (ui.clone(), pop.downgrade());
    let bi = b.index;
    list.connect_row_activated(move |_, row| {
        let i = row.index().max(0) as usize;
        match kinds.get(i) {
            Some(RowKind::KeysHeader) => {
                // Opens or closes the keyboard group; the list stays open.
                let open = !key_rows.borrow().first().is_some_and(|r| r.get_visible());
                for r in key_rows.borrow().iter() {
                    r.set_visible(open);
                }
                set_group_open(row, open);
            }
            Some(RowKind::Action(m)) => {
                if let Some(p) = pw.upgrade() {
                    p.popdown();
                }
                let m = m.clone();
                with_edit(&u, |mouse| set_mapping(mouse, pi, bi, m));
                refresh(&u);
            }
            Some(RowKind::Other) | None => {
                if let Some(p) = pw.upgrade() {
                    p.popdown();
                }
                let u = u.clone();
                // After the list closed.
                glib::idle_add_local_once(move || capture_key(&u, pi, bi));
            }
        }
    });
    TileControls { button: b.index, menu, icon, icon_name: RefCell::new("off".into()), text, rows }
}

/// Where everything around the drawing goes for a stage `w`×`h` px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geom {
    s: f64,
    ox: f64,
    oy: f64,
    dw: f64,
    dh: f64,
}

impl Geom {
    fn at(&self, f: (f64, f64)) -> (f64, f64) {
        (self.ox + f.0 * self.dw, self.oy + f.1 * self.dh)
    }
    fn anchor(&self, a: (f64, f64)) -> (f64, f64) {
        (self.ox + a.0 * self.s, self.oy + a.1 * self.s)
    }
}

/// The drawing as large as the stage allows (between `MIN_SCALE` and `MAX_SCALE`), with the
/// tiles and their labels around it, centred left to right.
fn stage_geom(w: f64, h: f64) -> Geom {
    let (mw, mh) = art::MOUSE_SIZE;
    let side = TILE / 2.0 + LABEL;
    let sw = (w - 2.0 * side) / (1.86 * mw);
    let sh = (h - TILE / 2.0 - 8.0) / (1.105 * mh);
    let s = sw.min(sh).clamp(MIN_SCALE, MAX_SCALE);
    let (dw, dh) = (s * mw, s * mh);
    let total = 1.86 * dw + 2.0 * side;
    let ox = ((w - total) / 2.0).max(0.0) + 0.42 * dw + side;
    let oy = 0.105 * dh + TILE / 2.0 + 4.0;
    Geom { s, ox, oy, dw, dh }
}

fn stage_min() -> (i32, i32) {
    let (mw, mh) = art::MOUSE_SIZE;
    let w = 1.86 * MIN_SCALE * mw + 2.0 * (TILE / 2.0 + LABEL);
    let h = 1.105 * MIN_SCALE * mh + TILE / 2.0 + 8.0;
    (w.ceil() as i32, h.ceil() as i32)
}

#[derive(Clone)]
enum Place {
    Tile(u32),
    /// The label next to a tile ("G7", or a small mouse for the wheel tilts).
    Label(u32, gtk::Widget),
}

/// The mouse drawing with the tiles around it and lines to their buttons (wide window).
pub(super) fn build_stage(tiles: &[TileControls], drawing: Rc<svg::Drawing>) -> (gtk::Overlay, gtk::DrawingArea) {
    let area = gtk::DrawingArea::new();
    area.set_hexpand(true);
    area.set_vexpand(true);
    let (mw, mh) = stage_min();
    area.set_size_request(mw, mh);
    let o = gtk::Overlay::new();
    o.set_child(Some(&area));
    o.set_widget_name("buttons");
    o.set_hexpand(true);
    let placed: Rc<RefCell<Vec<(gtk::Widget, Place)>>> = Rc::default();
    let mut buttons = Vec::new();
    // Overlays in the order of the picture, so Tab goes top row, left column, right column.
    for bi in art::MOUSE_GRID_ORDER {
        let Some(t) = tiles.iter().find(|t| t.button == bi) else { continue };
        if art::mouse_tile_place(bi).is_none() {
            continue;
        }
        buttons.push(bi);
        let label: Option<gtk::Widget> = match art::mouse_tile_label(bi) {
            Some(g) => {
                let l = gtk::Label::new(Some(g));
                l.add_css_class("glabel");
                Some(l.upcast())
            }
            None if bi == 9 || bi == 10 => {
                let i = svg::icon("mouse", 18);
                i.add_css_class("glabel");
                Some(i.upcast())
            }
            None => None,
        };
        o.add_overlay(&t.menu);
        placed.borrow_mut().push((t.menu.clone().upcast(), Place::Tile(bi)));
        if let Some(l) = label {
            l.set_can_target(false);
            o.add_overlay(&l);
            placed.borrow_mut().push((l, Place::Label(bi, t.menu.clone().upcast())));
        }
    }
    let p2 = placed.clone();
    o.connect_get_child_position(move |o, child| {
        let g = stage_geom(o.width() as f64, o.height() as f64);
        let placed = p2.borrow();
        let (_, place) = placed.iter().find(|(c, _)| c == child)?;
        let size = |w: &gtk::Widget| {
            let (_, nat) = w.preferred_size();
            (nat.width().max(TILE as i32), nat.height().max(TILE as i32))
        };
        match place {
            Place::Tile(b) => {
                let (cx, cy) = g.at(art::mouse_tile_place(*b)?);
                let (w, h) = size(child);
                Some(gdk::Rectangle::new((cx - w as f64 / 2.0).round() as i32, (cy - h as f64 / 2.0).round() as i32, w, h))
            }
            Place::Label(b, tile) => {
                let f = art::mouse_tile_place(*b)?;
                let (cx, cy) = g.at(f);
                let (tw, _) = size(tile);
                let (_, nat) = child.preferred_size();
                let (w, h) = (nat.width(), nat.height());
                let x = if f.0 < 0.5 { cx - tw as f64 / 2.0 - 8.0 - w as f64 } else { cx + tw as f64 / 2.0 + 8.0 };
                Some(gdk::Rectangle::new(x.round() as i32, (cy - h as f64 / 2.0).round() as i32, w, h))
            }
        }
    });
    area.set_draw_func(move |_, cr, w, h| {
        let g = stage_geom(w as f64, h as f64);
        drawing.render(cr, g.ox, g.oy, g.dw, g.dh);
        view::leader_style(cr);
        let mut ends = Vec::new();
        for b in &buttons {
            let (Some(f), Some(a)) = (art::mouse_tile_place(*b), art::mouse_anchor(*b)) else { continue };
            let (cx, cy) = g.at(f);
            let (ax, ay) = g.anchor(a);
            cr.move_to(cx, cy);
            if f.1 < 0.0 {
                // Top row: straight down to the button.
            } else if f.0 < 0.0 {
                let edge = cx + TILE / 2.0;
                cr.line_to(edge + 0.45 * (ax - edge), cy);
            } else if f.0 > 1.0 {
                let edge = cx - TILE / 2.0;
                cr.line_to(edge - 0.25 * (edge - ax), cy);
            }
            cr.line_to(ax, ay);
            let _ = cr.stroke();
            ends.push((ax, ay));
        }
        view::leader_dots(cr, &ends);
    });
    (o, area)
}

/// Narrow window: the buttons as a grid of icons, each with its short name.
pub(super) fn button_grid(tiles: &[TileControls]) -> gtk::FlowBox {
    let fb = gtk::FlowBox::new();
    fb.set_widget_name("buttons");
    fb.set_homogeneous(true);
    fb.set_selection_mode(gtk::SelectionMode::None);
    fb.set_min_children_per_line(3);
    fb.set_max_children_per_line(6);
    fb.set_column_spacing(6);
    fb.set_row_spacing(8);
    for bi in art::MOUSE_GRID_ORDER {
        let Some(t) = tiles.iter().find(|t| t.button == bi) else { continue };
        let cell = gtk::Box::new(gtk::Orientation::Vertical, 4);
        t.menu.set_halign(gtk::Align::Center);
        cell.append(&t.menu);
        let l = gtk::Label::new(Some(&art::mouse_button_short(bi)));
        l.add_css_class("glabel");
        cell.append(&l);
        fb.append(&cell);
        if let Some(c) = cell.parent() {
            c.set_focusable(false); // focus goes to the tile itself
        }
    }
    // Buttons without a place in the picture (another model) still get a tile.
    for t in tiles.iter().filter(|t| !art::MOUSE_GRID_ORDER.contains(&t.button)) {
        let cell = gtk::Box::new(gtk::Orientation::Vertical, 4);
        cell.append(&t.menu);
        cell.append(&gtk::Label::new(Some(&art::mouse_button_short(t.button))));
        fb.append(&cell);
    }
    fb
}

fn set_mapping(m: &mut Mouse, pi: u32, bi: u32, mapping: Mapping) {
    if let Some(x) = m.profile_mut(pi).and_then(|p| p.button_mut(bi)) {
        x.mapping = mapping;
    }
}

/// "Druga tipka…": waits for a key or combination; Esc cancels.
fn capture_key(ui: &Rc<Ui>, pi: u32, bi: u32) {
    let d = view::alert(
        &format!("{}: druga tipka", button_title(bi)),
        "Pritisni tipku. Esc odustaje",
    );
    let shown = gtk::Label::new(Some("Čekam tipku…"));
    shown.add_css_class("capture");
    d.set_extra_child(Some(&shown));
    d.add_response("cancel", "Odustani");
    d.set_close_response("cancel");
    let keys_ctl = gtk::EventControllerKey::new();
    keys_ctl.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (u, dw) = (ui.clone(), d.downgrade());
    keys_ctl.connect_key_pressed(move |ctl, _, keycode, state| {
        // The layout this key was typed in names it.
        crate::set_layout_group(ctl.group());
        let mods = Mods {
            ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            alt: state.contains(gdk::ModifierType::ALT_MASK),
            super_: state.contains(gdk::ModifierType::SUPER_MASK),
        };
        match keys::capture(keycode, mods) {
            Captured::Waiting => {}
            Captured::Cancel => {
                if let Some(d) = dw.upgrade() {
                    d.close();
                }
            }
            Captured::Action(m) => {
                with_edit(&u, |mouse| set_mapping(mouse, pi, bi, m));
                if let Some(d) = dw.upgrade() {
                    d.close();
                }
            }
        }
        glib::Propagation::Stop
    });
    d.add_controller(keys_ctl);
    let u = ui.clone();
    // Cancelled or caught: the tile shows the button's current action.
    d.connect_closed(move |_| refresh(&u));
    d.present(Some(&ui.window));
}

/// Scale of the drawing at the stage's real size (`None` without drawing).
#[cfg(test)]
pub fn stage_scale(_ui: &Rc<Ui>) -> Option<f64> {
    CONTROLS.with(|c| {
        let c = c.borrow();
        let a = c.as_ref()?.stage.as_ref()?;
        Some(stage_geom(a.width() as f64, a.height() as f64).s)
    })
}
