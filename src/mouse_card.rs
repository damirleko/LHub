//! The "Miš" tab (step 4f look, izgled/mis.png): the G502 HERO drawing with its 11 buttons
//! around it, the five profiles as circles in their lighting colours, the DPI scale and the two
//! lighting zones. Collects changes, writes them with the check mark and restores the first
//! backup from the clock in the side bar. From 1000 px wide as in the picture; below that
//! without the drawing (the buttons are a grid of icons).
//!
//! Writing, checking and protecting the mouse are unchanged (see `edit`, `onboard`).

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, gdk, gio, glib};

use lhub::art::{self, Look};
use lhub::backup;
use lhub::edit::{self, Outcome};
use lhub::keys::{self, Captured, Mods};
use lhub::labels;
use lhub::levels;
use lhub::confirm::{self, Device};
use lhub::mouse::{self, BusError, Dpi, LedMode, Mapping, Mouse, MouseStatus, Profile, Resolution, SystemBus};
use lhub::onboard::{self, Live, LiveMouse};

use crate::svg::{self, set_tip};
use crate::view;
use crate::confirm_view;
use crate::{clear, text_label, Ui};

const SPECIAL: u32 = 1 << 30;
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
/// DPI scale: room left and right of the track, smallest distance between two dots (so their
/// numbers never overlap and each can be picked), height.
const DPI_PAD: f64 = 34.0;
pub const DPI_GAP: f64 = 58.0;
const DPI_H: i32 = 80;
const DPI_TRACK_Y: f64 = 46.0;
const BLUE: (f64, f64, f64) = (0x61 as f64 / 255.0, 0xD6 as f64 / 255.0, 1.0);
const WHITE: (f64, f64, f64) = (0.945, 0.945, 0.925);
const FONT: &str = "MonaspiceNe Nerd Font";

/// What the mouse itself uses right now (read over HID++, never from ratbagd's IsActive).
#[derive(Debug, Clone, PartialEq)]
pub enum LiveState {
    /// Not read yet.
    Unread,
    Known(Live),
    /// The mouse cannot be read directly (why).
    Unknown(String),
}

impl LiveState {
    pub fn live(&self) -> Option<Live> {
        match self {
            LiveState::Known(l) => Some(*l),
            _ => None,
        }
    }
}

thread_local! {
    /// The controls of the shown profile, so values change in place instead of a rebuild.
    static CTL: RefCell<Option<Ctl>> = const { RefCell::new(None) };
    /// True while values are put into controls: their signals must not edit anything.
    static SYNCING: Cell<bool> = const { Cell::new(false) };
    static POLL_TICKS: Cell<u32> = const { Cell::new(0) };
    static BUILDS: Cell<u32> = const { Cell::new(0) };
    /// The lighting zone picked with its circle, and whether its colour/brightness are open.
    static LED: Cell<u32> = const { Cell::new(0) };
    static LED_OPEN: Cell<bool> = const { Cell::new(false) };
    /// (profile, level) with a special value (not on libratbag's list) the person unlocked.
    static UNLOCKED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
}

const AMBER: (f64, f64, f64) = (0.910, 0.690, 0.494);

/// The level as read from the mouse (before any change in the app).
fn read_level(ui: &Ui, pi: u32, ri: u32) -> Option<Resolution> {
    ui.base.borrow().as_ref()?.profiles.iter().find(|p| p.index == pi)?.resolutions.iter().find(|r| r.index == ri).cloned()
}

/// A level whose value as read is not on libratbag's list stays locked (no drag, keys, typing
/// or switching off) until it is unlocked in its row, because that value cannot be set again.
pub fn locked(ui: &Ui, pi: u32, ri: u32) -> bool {
    let Some(r) = read_level(ui, pi, ri) else { return false };
    if r.disabled || !levels::is_special(&r) || UNLOCKED.with(|u| u.borrow().contains(&(pi, ri))) {
        return false;
    }
    // Still the value read from the mouse (a level already changed is no longer locked).
    let now = ui.edited.borrow().as_ref().and_then(|m| m.profiles.iter().find(|p| p.index == pi).and_then(|p| p.resolutions.iter().find(|x| x.index == ri)).cloned());
    now.map_or(true, |n| !n.disabled && n.dpi == r.dpi)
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

fn relock_all() {
    UNLOCKED.with(|u| u.borrow_mut().clear());
}

/// Values level `ri` can take: the offered ones plus its value as read, in order of size.
fn level_choices(ui: &Ui, pi: u32, r: &Resolution) -> Vec<u32> {
    levels::choices(r, read_level(ui, pi, r.index).as_ref())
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

/// One button tile: a menu button with the action's icon (or short text) and its list.
struct TileCtl {
    button: u32,
    menu: gtk::MenuButton,
    icon: gtk::DrawingArea,
    icon_name: RefCell<String>,
    text: gtk::Label,
    /// Each row of the list (`None` = "Druga tipka…") and its checkmark.
    rows: Vec<(Option<Mapping>, gtk::Widget)>,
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
pub fn dot_xs(m: &DpiModel, w: f64) -> Vec<f64> {
    let (min, max) = m.range();
    let (x0, x1) = (DPI_PAD, (w - DPI_PAD).max(DPI_PAD + 1.0));
    let raw: Vec<f64> = m.dots.iter().map(|(_, d, _)| x0 + art::dpi_frac(*d, min, max).clamp(0.0, 1.0) * (x1 - x0)).collect();
    art::spread(&raw, DPI_GAP, x0, x1)
}

struct DpiCtl {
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

struct LightCtl {
    zones: Vec<(u32, gtk::Button, gtk::DrawingArea)>,
    looks: Rc<RefCell<Vec<(u32, Look, bool)>>>,
    effects: Vec<(LedMode, gtk::Button)>,
    detail: gtk::Box,
    bright: gtk::Scale,
    bright_row: gtk::Box,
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
    /// The warning's fixed place: the warning, or a quiet line about the profile in use. Both
    /// take the same height (homogeneous), so switching never moves the profile circles.
    slot: gtk::Stack,
    same_text: gtk::Label,
    banner: gtk::Box,
    banner_text: gtk::Label,
    banner_button: gtk::Button,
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
        let banner = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        banner.add_css_class("card");
        banner.add_css_class("otherprofile");
        let banner_text = text_label("", &["warn"]);
        banner_text.set_hexpand(true);
        banner.append(&banner_text);
        let banner_button = gtk::Button::with_label("Prebaci miš");
        banner_button.add_css_class("chip");
        banner_button.add_css_class("on");
        banner_button.set_valign(gtk::Align::Center);
        view::key(&banner_button, "switch-profile");
        banner.append(&banner_button);
        let same = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        same.add_css_class("card");
        same.add_css_class("sameprofile");
        let same_text = text_label("", &["dim"]);
        same_text.set_hexpand(true);
        same.append(&same_text);
        let slot = gtk::Stack::new();
        slot.set_hhomogeneous(true);
        slot.set_vhomogeneous(true);
        slot.set_transition_type(gtk::StackTransitionType::None);
        slot.add_named(&banner, Some("warn"));
        slot.add_named(&same, Some("same"));
        slot.set_visible_child_name("same");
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
            same_text,
            actions_slot,
            banner,
            banner_text,
            banner_button,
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
        self.slot.get_visible() && self.slot.visible_child_name().as_deref() == Some("warn")
    }

    #[cfg(test)]
    pub fn banner_text(&self) -> String {
        self.banner_text.text().to_string()
    }

    /// The part with the buttons: the drawing with tiles (wide) or the icon grid (narrow).
    #[cfg(test)]
    pub fn buttons_area(&self) -> Option<gtk::Widget> {
        view::find_named(self.content.upcast_ref(), "buttons")
    }
}

/// The fake G502 from the tests, for `--demo-mis` screenshots. Profil 5 gets two zone colours
/// (as in izgled/mis.png) so the two-colour circle can be seen.
pub fn demo_mouse() -> MouseStatus {
    let mut m = lhub::fake::sample_g502();
    if let Some(l) = m.profiles.get_mut(4).and_then(|p| p.leds.get_mut(1)) {
        l.color = (237, 51, 59);
    }
    MouseStatus::Ready(m)
}

/// Demo: the mouse uses profile 4, level 2 (as the person's mouse on 2026-12-29).
pub fn demo_live() -> LiveState {
    LiveState::Known(Live { profile: 3, level: 1 })
}

/// Demo: `LHUB_DEMO_ISTI=1` shows the profile the mouse uses, otherwise Profil 3.
pub fn demo_shown_profile() -> u32 {
    if std::env::var_os("LHUB_DEMO_ISTI").is_some() {
        3
    } else {
        2
    }
}

pub fn read_mouse_now() -> MouseStatus {
    match SystemBus::connect() {
        Ok(bus) => mouse::read_mouse(&bus),
        Err(BusError::NoBus(e)) | Err(BusError::Call(e)) => {
            MouseStatus::ServiceUnavailable(format!("Sistemska sabirnica nije dostupna: {e}"))
        }
        Err(BusError::ServiceMissing) => MouseStatus::ServiceUnavailable("Usluga ratbagd ne radi.".into()),
    }
}

/// Asks the mouse itself which profile and level it uses (HID++ read functions only).
pub fn read_live_now() -> LiveState {
    match onboard::read_real() {
        Ok(l) => LiveState::Known(l),
        Err(e) => LiveState::Unknown(e.text()),
    }
}

/// Takes a fresh read. Unwritten changes survive only if the mouse is unchanged.
/// The active profile and level always come from `ui.live`, never from ratbagd.
pub fn set_mouse_status(ui: &Rc<Ui>, status: MouseStatus, render: bool) {
    take_status(ui, status, render, None);
}

fn take_status(ui: &Rc<Ui>, status: MouseStatus, render: bool, error: Option<&str>) {
    // The message about unwritten values stays while it is true, and goes when it is not.
    let was = holds_unwritten(ui);
    // So does the one about changes waiting for the mouse.
    let waited = ui.mouse_status.borrow().is_some() && ui.has_changes();
    let mut lines: Vec<(&str, &str)> = Vec::new();
    match status {
        MouseStatus::Ready(mut m) => {
            // The profile and level in use are no setting: a G key pressed meanwhile changes nothing.
            let live = ui.live.borrow().live();
            edit::with_live(&mut m, live);
            for kept in [&ui.base, &ui.edited] {
                if let Some(k) = kept.borrow_mut().as_mut() {
                    edit::with_live(k, live);
                }
            }
            let had_changes = ui.has_changes();
            let same = ui.base.borrow().as_ref().is_some_and(|b| b.same_settings(&m));
            if had_changes && same {
                if let Some(e) = ui.edited.borrow_mut().as_mut() {
                    e.take_paths_from(&m);
                }
                *ui.base.borrow_mut() = Some(m.clone());
            } else {
                if had_changes {
                    lines.push(("Miš se u međuvremenu promijenio, pa su nezapisane promjene odbačene.", "warn"));
                }
                *ui.edited.borrow_mut() = Some(m.clone());
                *ui.base.borrow_mut() = Some(m.clone());
                relock_all();
            }
            let keep = ui.shown_profile.get().filter(|i| m.profiles.iter().any(|p| p.index == *i));
            if keep.is_none() {
                ui.open_level.set(None);
            }
            // Always a chosen profile, also before the mouse said which one it uses: the warning
            // about the other profile needs it.
            ui.shown_profile.set(keep.or_else(|| m.active_profile().or(m.profiles.first()).map(|p| p.index)));
            *ui.mouse_status.borrow_mut() = None;
        }
        other => {
            // Unwritten changes wait for the mouse to come back.
            if ui.has_changes() {
                lines.push((labels::CHANGES_WAIT, "warn"));
            } else {
                *ui.base.borrow_mut() = None;
                *ui.edited.borrow_mut() = None;
                ui.shown_profile.set(None);
                ui.open_level.set(None);
            }
            *ui.mouse_status.borrow_mut() = Some(other);
        }
    }
    if holds_unwritten(ui) {
        lines.push((labels::UNWRITTEN, "warn"));
    }
    if was || waited || !lines.is_empty() {
        if let Some(e) = error {
            lines.insert(0, (e, "bad"));
        }
        set_result(ui, &lines, false);
    }
    if render {
        render_mouse(ui);
    }
    update_actions(ui);
}

/// ratbagd holds values that did not reach the mouse, so nothing may be written now.
fn holds_unwritten(ui: &Ui) -> bool {
    ui.base.borrow().as_ref().is_some_and(|m| !m.unwritten.is_empty())
}

/// A new answer from the mouse about its profile and level (e.g. after G7/G8/G9). Only the
/// marks move: unwritten changes stay, open lists stay open, nothing is rebuilt.
pub fn set_live(ui: &Rc<Ui>, state: LiveState) {
    if *ui.live.borrow() == state {
        return;
    }
    let l = state.live();
    *ui.live.borrow_mut() = state;
    for m in [&ui.base, &ui.edited] {
        if let Some(m) = m.borrow_mut().as_mut() {
            edit::with_live(m, l);
        }
    }
    refresh(ui);
}

/// Every second while the window is visible (also with unwritten changes): asks the mouse which
/// profile and level it uses. ratbagd itself is re-read only every 5 s and only without
/// unwritten changes (it does not see the mouse's own buttons anyway).
pub fn poll(ui: &Rc<Ui>) {
    if ui.demo_mouse || !ui.loaded.get() || !ui.window.is_visible() {
        return;
    }
    poll_live(ui);
    let tick = POLL_TICKS.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    });
    // With the mouse away it is looked for also with changes waiting.
    let editing = |u: &Ui| u.has_changes() && u.mouse_status.borrow().is_none();
    if tick % 5 != 0 || ui.busy.get() || ui.polling.get() || editing(ui) {
        return;
    }
    ui.polling.set(true);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(read_mouse_now).await;
        u.polling.set(false);
        let Ok(status) = res else { return };
        if u.busy.get() || editing(&u) {
            return;
        }
        let changed = match &status {
            MouseStatus::Ready(m) => {
                let mut m = m.clone();
                edit::with_live(&mut m, u.live.borrow().live());
                u.mouse_status.borrow().is_some() || u.base.borrow().as_ref() != Some(&m)
            }
            other => u.mouse_status.borrow().as_ref() != Some(other),
        };
        if changed {
            set_mouse_status(&u, status, true);
        }
    });
}

fn poll_live(ui: &Rc<Ui>) {
    if ui.busy.get() || ui.live_polling.get() {
        return;
    }
    ui.live_polling.set(true);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(read_live_now).await;
        u.live_polling.set(false);
        if let (Ok(state), false) = (res, u.busy.get()) {
            set_live(&u, state);
        }
    });
}

/// Connects the lasting buttons (once, when the window is built): "Prebaci miš na profil N",
/// the check mark and the cross.
pub fn wire(ui: &Rc<Ui>) {
    let u = Rc::downgrade(ui);
    ui.mouse.banner_button.connect_clicked(move |_| {
        let Some(u) = u.upgrade() else { return };
        let Some(p) = u.shown_profile.get() else { return };
        switch_job(&u, move |m| onboard::switch_profile(m, p));
    });
    let u = Rc::downgrade(ui);
    ui.mouse.apply.connect_clicked(move |_| {
        if let Some(u) = u.upgrade() {
            on_apply(&u);
        }
    });
    let u = Rc::downgrade(ui);
    ui.mouse.discard.connect_clicked(move |_| {
        if let Some(u) = u.upgrade() {
            on_discard(&u);
        }
    });
}

/// Switches the mouse at once (fn 3 or fn 12, no Primijeni, no Commit), then shows what the mouse
/// reports. Never in demo mode.
fn switch_job(ui: &Rc<Ui>, f: impl FnOnce(&mut dyn LiveMouse) -> Result<Live, String> + Send + 'static) {
    if ui.demo_mouse {
        ui.mouse_toast.show("Demo način: miš se ne prebacuje.");
        return;
    }
    if ui.busy.replace(true) {
        return;
    }
    refresh(ui);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || match onboard::open_real() {
            Ok(mut m) => f(&mut m),
            Err(e) => Err(format!("Miš se ne može izravno otvoriti: {}. Ništa nije prebačeno.", e.text())),
        })
        .await
        .unwrap_or_else(|_| Err("Prebacivanje je neočekivano prekinuto.".into()));
        u.busy.set(false);
        match res {
            Ok(l) => {
                set_live(&u, LiveState::Known(l));
                u.mouse_toast.show(&labels::mouse_now_toast(l.profile, l.level));
            }
            Err(e) => {
                set_result(&u, &[(e.as_str(), "bad")], false);
                // Show what the mouse really uses after the failed attempt.
                let state = gio::spawn_blocking(read_live_now).await.unwrap_or(LiveState::Unread);
                set_live(&u, state);
            }
        }
        refresh(&u);
    });
}

/// The cross and the check mark (with the number of changes) only when there are changes;
/// the clock in the side bar only when a first copy exists.
pub fn update_actions(ui: &Rc<Ui>) {
    let busy = ui.busy.get();
    let here = ui.mouse_status.borrow().is_none();
    let (n, problems) = match (&*ui.base.borrow(), &*ui.edited.borrow()) {
        (Some(b), Some(e)) if here => (edit::diff(b, e).len(), edit::validate(b, e)),
        _ => (0, vec![]),
    };
    let v = &ui.mouse;
    v.actions.set_visible(n > 0);
    v.apply_count.set_text(&n.to_string());
    v.apply.set_sensitive(!busy && n > 0);
    v.discard.set_sensitive(!busy && n > 0);
    set_tip(
        &v.apply,
        &if busy { "Radim s mišem…".to_string() } else { format!("Primijeni {n} {}", labels::changes_word_acc(n)) },
    );
    ui.restore.set_sensitive(!busy && here && ui.first_copy_exists() && ui.base.borrow().is_some());
    ui.problems.set_text(&problems.join("\n"));
    ui.problems.set_visible(!problems.is_empty());
}

/// Warnings and errors under the page; they stay until "Zatvori poruku".
/// With `offer_restore` a "Vrati prvu kopiju" button is added.
fn set_result(ui: &Rc<Ui>, lines: &[(&str, &str)], offer_restore: bool) {
    clear(&ui.result);
    if lines.is_empty() {
        ui.result.set_visible(false);
        return;
    }
    ui.result.add_css_class("card");
    for (text, class) in lines {
        // Not selectable: a message must never take the keyboard focus.
        let l = text_label(text, &[class, "small"]);
        ui.result.append(&l);
    }
    let btns = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if offer_restore && ui.first_copy_exists() {
        let b = gtk::Button::with_label("Vrati prvu kopiju");
        b.add_css_class("chip");
        b.add_css_class("on");
        let u = ui.clone();
        b.connect_clicked(move |_| on_restore(&u));
        btns.append(&b);
    }
    let close = gtk::Button::with_label("Zatvori poruku");
    close.add_css_class("chip");
    let u = ui.clone();
    close.connect_clicked(move |_| set_result(&u, &[], false));
    btns.append(&close);
    ui.result.append(&btns);
    ui.result.set_visible(true);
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

/// Actions offered for a button. Keyboard keys are single keys (see Piper issue 1076).
fn action_options() -> Vec<Mapping> {
    let mut v: Vec<Mapping> = (1..=5).map(Mapping::Button).collect();
    for s in [1, 9, 10, 7, 11, 12, 13, 2, 3, 4, 5, 17] {
        v.push(Mapping::Special(SPECIAL + s));
    }
    for k in [1, 28, 57, 15, 14, 113, 114, 115, 164, 163, 165] {
        v.push(Mapping::Key(k));
    }
    v.push(Mapping::None);
    v
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}


use crate::view::fill_looks;

fn centred_text(cr: &cairo::Context, text: &str, x: f64, baseline: f64, size: f64, c: (f64, f64, f64)) {
    cr.select_font_face(FONT, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    let w = cr.text_extents(text).map(|e| e.x_advance()).unwrap_or(0.0);
    cr.move_to(x - w / 2.0, baseline);
    cr.set_source_rgb(c.0, c.1, c.2);
    let _ = cr.show_text(text);
}

/// Name of a button in tooltips: "Tipka G7", "Lijeva tipka".
fn button_title(i: u32) -> String {
    match art::mouse_tile_label(i) {
        Some(g) => format!("Tipka {g}"),
        None => labels::g502_button_name(i),
    }
}

/// "Tipka G7: DPI dolje" (keyboard keys add how they are sent).
fn tile_tip(b: &mouse::Button) -> String {
    let mut t = format!("{}: {}", button_title(b.index), labels::mapping_text(&b.mapping));
    if labels::needs_key_note(std::slice::from_ref(b)) {
        t.push_str(". Šalje se kao kratki makro; nakon zapisivanja isprobaj tipku.");
    }
    t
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
    // Narrow: the banner's button goes under its text.
    let wide = ui.wide.get();
    v.banner.set_orientation(if wide { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical });
    v.banner_button.set_halign(if wide { gtk::Align::Fill } else { gtk::Align::Start });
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

/// A tile for one mouse button: icon of its action (or short text), list of actions on click.
fn build_tile(ui: &Rc<Ui>, pi: u32, b: &mouse::Button, options: &[Mapping]) -> TileCtl {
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

    let mut values: Vec<Mapping> = options.to_vec();
    if !values.iter().any(|o| edit::same_mapping(o, &b.mapping)) {
        values.insert(0, b.mapping.clone()); // e.g. an existing macro stays selectable
    }
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("actions");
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
    menu.set_popover(Some(&pop));
    // Opens with the focus on the current action.
    let l2 = list.clone();
    pop.connect_show(move |_| {
        let mut c = l2.first_child();
        while let Some(r) = c {
            // The group header has an arrow, not a check mark: never focus it here.
            let action = !r.has_css_class("group") && r.get_visible();
            if action && r.first_child().and_then(|h| h.last_child()).map(|k| k.opacity() > 0.5).unwrap_or(false) {
                let r = r.clone();
                glib::idle_add_local_once(move || {
                    r.grab_focus();
                });
                break;
            }
            c = r.next_sibling();
        }
    });
    let (u, pw) = (ui.clone(), pop.downgrade());
    let bi = b.index;
    list.connect_row_activated(move |_, row| {
        let i = row.index().max(0) as usize;
        match kinds.get(i) {
            Some(RowKind::KeysHeader) => {
                // Opens or closes the keyboard group; the list stays open.
                let open = !key_rows.borrow().first().map(|r| r.get_visible()).unwrap_or(false);
                for r in key_rows.borrow().iter() {
                    r.set_visible(open);
                }
                set_group_open(row, open);
                return;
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
    TileCtl { button: b.index, menu, icon, icon_name: RefCell::new("off".into()), text, rows }
}

/// Where everything around the drawing goes for a stage `w`×`h` px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geom {
    pub s: f64,
    pub ox: f64,
    pub oy: f64,
    pub dw: f64,
    pub dh: f64,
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
pub fn stage_geom(w: f64, h: f64) -> Geom {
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
fn build_stage(tiles: &[TileCtl], drawing: Rc<svg::Drawing>) -> (gtk::Overlay, gtk::DrawingArea) {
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
        cr.set_source_rgba(WHITE.0, WHITE.1, WHITE.2, 0.42);
        cr.set_line_width(1.2);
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
        for (x, y) in ends {
            cr.arc(x, y, 4.0, 0.0, 2.0 * PI);
            cr.set_source_rgb(WHITE.0, WHITE.1, WHITE.2);
            let _ = cr.fill();
        }
    });
    (o, area)
}

/// Narrow window: the buttons as a grid of icons, each with its short name.
fn button_grid(tiles: &[TileCtl]) -> gtk::FlowBox {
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

/// The DPI card: "gauge" (what the mouse uses now in its tooltip), the scale, and under it the
/// open level's exact value, "aktivna", "zadana", "isključi" and "+".
fn build_dpi(ui: &Rc<Ui>, p: &Profile) -> (gtk::Box, Option<DpiCtl>) {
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
        row.append(&text_label("Miš ne javlja DPI razine.", &["warn"]));
        return (card, None);
    }
    let pi = p.index;
    let model = Rc::new(RefCell::new(DpiModel::default()));
    let area = gtk::DrawingArea::new();
    area.set_content_height(DPI_H);
    area.set_hexpand(true);
    area.set_focusable(true);
    area.set_focus_on_click(true);
    area.add_css_class("dpiscale");
    view::key(&area, "dpi-scale");
    let star = svg::Svg::new(&svg::icon_source("star").replace("currentColor", "#B4B4AE"));
    let m2 = model.clone();
    area.set_draw_func(move |a, cr, w, _| {
        let m = m2.borrow();
        let xs = dot_xs(&m, w as f64);
        let (x0, x1) = (DPI_PAD, w as f64 - DPI_PAD);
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
        let focus = a.has_focus();
        for (i, (idx, dpi, def)) in m.dots.iter().enumerate() {
            let x = xs[i];
            let live = m.live == Some(*idx);
            let open = m.open == Some(*idx);
            let r = if live { 14.0 } else { 10.0 };
            if live {
                cr.arc(x, ty, r + 5.0, 0.0, 2.0 * PI);
                cr.set_source_rgba(BLUE.0, BLUE.1, BLUE.2, 0.22);
                let _ = cr.fill();
            }
            let special = m.special.contains(idx);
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
            if *def {
                if let Some(s) = &star {
                    s.render(cr, x - 7.0, ty + 17.0, 14.0, 14.0);
                }
            }
        }
    });
    // Press on a dot opens it; dragging moves it over the values the mouse offers.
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
            open_neighbour(&u, pi, next);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    area.add_controller(keys_ctl);
    let a2 = area.clone();
    area.connect_has_focus_notify(move |_| a2.queue_draw());
    row.append(&area);

    // The open level.
    let lrow = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    lrow.set_widget_name("level-row");
    lrow.set_margin_start(if ui.wide.get() { 40 } else { 0 });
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
        let Some(r) = shown(&u).and_then(|p| p.resolutions.into_iter().find(|r| r.index == open)) else { return };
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
    lrow.append(&spin);
    let act = svg::icon_button("gauge", 20, "Postavi kao aktivnu");
    view::key(&act, "set-active");
    let u = ui.clone();
    act.connect_clicked(move |_| {
        let Some(ri) = u.open_level.get() else { return };
        let active = shown(&u).and_then(|p| p.resolutions.iter().find(|r| r.index == ri).map(|r| r.active)).unwrap_or(true);
        if !active {
            switch_job(&u, move |m| onboard::switch_level(m, pi, ri));
        }
    });
    lrow.append(&act);
    let def = svg::icon_button("star", 20, "Postavi kao zadanu");
    view::key(&def, "lvl-def");
    let u = ui.clone();
    def.connect_clicked(move |_| {
        let Some(ri) = u.open_level.get() else { return };
        with_edit(&u, |m| {
            if let Some(p) = profile_mut(m, pi) {
                let _ = levels::make_default(p, ri);
            }
        });
        refresh(&u);
    });
    lrow.append(&def);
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
            if let Some(p) = profile_mut(m, pi) {
                done = levels::set_enabled(p, ri, false).is_ok();
            }
        });
        if done {
            u.open_level.set(None);
        }
        refresh(&u);
    });
    lrow.append(&off);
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
    if ui.wide.get() {
        lrow.append(&unlock_b);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    lrow.append(&spacer);
    lrow.append(&now_warn);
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
            if let Some(p) = profile_mut(m, pi) {
                if levels::set_enabled(p, r.index, true).is_ok() {
                    if let Some(x) = p.resolutions.iter_mut().find(|x| x.index == r.index) {
                        x.dpi = Dpi::Single(start);
                    }
                }
            }
        });
        u.open_level.set(Some(r.index));
        refresh(&u);
    });
    lrow.append(&plus);
    card.append(&lrow);
    if !ui.wide.get() {
        // Narrow: under the level's controls, so the row still fits.
        unlock_b.set_halign(gtk::Align::Start);
        card.append(&unlock_b);
    }
    (card, Some(DpiCtl { area, model, now, now_warn, spin, act, def, off, unlock: unlock_b, plus }))
}

fn set_level_dpi(ui: &Rc<Ui>, pi: u32, ri: u32, v: u32) {
    with_edit(ui, |m| {
        if let Some(p) = profile_mut(m, pi) {
            if let Some(x) = p.resolutions.iter_mut().find(|x| x.index == ri) {
                x.dpi = Dpi::Single(v);
            }
        }
    });
    refresh(ui);
}

/// Dragging a dot to pixel `x` of a scale `w` wide: the closest value the mouse offers.
fn drag_level_to(ui: &Rc<Ui>, pi: u32, ri: u32, x: f64, w: f64) {
    let Some(p) = shown(ui) else { return };
    let Some(r) = p.resolutions.iter().find(|r| r.index == ri) else { return };
    if locked(ui, pi, ri) {
        return;
    }
    let model = CTL.with(|c| c.borrow().as_ref().and_then(|c| c.dpi.as_ref().map(|d| d.model.borrow().clone())));
    let Some(model) = model else { return };
    let (min, max) = model.range();
    let frac = ((x - DPI_PAD) / (w - 2.0 * DPI_PAD).max(1.0)).clamp(0.0, 1.0);
    // The scale's own range, then the closest value this level accepts.
    let all: Vec<u32> = if r.supported.is_empty() { vec![] } else { level_choices(ui, pi, r) };
    let Some(v) = art::dpi_at(frac, &all).or_else(|| art::dpi_at(frac, &[min, max])) else { return };
    let cur = match r.dpi {
        Dpi::Single(d) => d,
        Dpi::Xy(x, _) => x,
    };
    if v != cur && !r.supported.is_empty() {
        set_level_dpi(ui, pi, ri, v);
    }
}

fn step_open_level(ui: &Rc<Ui>, pi: u32, up: bool) {
    let Some(ri) = ui.open_level.get() else { return };
    let Some(r) = shown(ui).and_then(|p| p.resolutions.into_iter().find(|r| r.index == ri)) else { return };
    if r.disabled || locked(ui, pi, ri) || r.supported.is_empty() {
        return;
    }
    let cur = levels::value(&r);
    if let Some(v) = art::dpi_step(cur, &level_choices(ui, pi, &r), up) {
        set_level_dpi(ui, pi, ri, v);
    }
}

fn open_neighbour(ui: &Rc<Ui>, _pi: u32, next: bool) {
    let Some(p) = shown(ui) else { return };
    let mut on: Vec<(u32, u32)> = p
        .resolutions
        .iter()
        .filter(|r| !r.disabled)
        .map(|r| (r.index, match r.dpi { Dpi::Single(d) => d, Dpi::Xy(x, _) => x }))
        .collect();
    on.sort_by_key(|(i, d)| (*d, *i));
    let pos = on.iter().position(|(i, _)| Some(*i) == ui.open_level.get()).unwrap_or(0);
    let new = if next { (pos + 1).min(on.len().saturating_sub(1)) } else { pos.saturating_sub(1) };
    if let Some((i, _)) = on.get(new) {
        ui.open_level.set(Some(*i));
        refresh(ui);
    }
}

fn led_modes(l: &mouse::Led) -> Vec<(LedMode, &'static str)> {
    [(LedMode::Off, "off"), (LedMode::On, "sun"), (LedMode::Breathing, "wave"), (LedMode::Cycle, "cyc")]
        .into_iter()
        .filter(|(m, _)| {
            let code = match m {
                LedMode::Off => 0,
                LedMode::On => 1,
                LedMode::Cycle => 2,
                LedMode::Breathing => 3,
                LedMode::Unknown(n) => *n,
            };
            l.modes.is_empty() || l.modes.contains(&code)
        })
        .collect()
}

/// The two zone circles, the four effects of the picked zone, and its colour and brightness.
fn build_light(ui: &Rc<Ui>, p: &Profile, wide: bool) -> (gtk::Box, Option<LightCtl>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.set_widget_name("light");
    if p.leds.is_empty() {
        row.append(&text_label("Miš ne javlja rasvjetu.", &["dim"]));
        let sp = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sp.set_hexpand(true);
        row.append(&sp);
        return (row, None);
    }
    let pi = p.index;
    let looks: Rc<RefCell<Vec<(u32, Look, bool)>>> = Rc::default();
    let zbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let mut zones = Vec::new();
    for l in &p.leds {
        let li = l.index;
        let d = gtk::DrawingArea::new();
        let size = if wide { 50 } else { 42 };
        d.set_content_width(size);
        d.set_content_height(size);
        let lk = looks.clone();
        d.set_draw_func(move |_, cr, w, h| {
            let lk = lk.borrow();
            let Some((_, look, sel)) = lk.iter().find(|x| x.0 == li) else { return };
            let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
            let outer = w.min(h) as f64 / 2.0;
            fill_looks(cr, cx, cy, outer - 6.0, &[*look]);
            if *sel {
                cr.arc(cx, cy, outer - 1.5, 0.0, 2.0 * PI);
                cr.set_source_rgb(WHITE.0, WHITE.1, WHITE.2);
                cr.set_line_width(2.0);
                let _ = cr.stroke();
            }
        });
        let b = gtk::Button::new();
        b.set_child(Some(&d));
        b.add_css_class("pcircle");
        view::key(&b, &format!("led-zone-{li}"));
        let u = ui.clone();
        b.connect_clicked(move |b| {
            if LED.with(|l| l.get()) == li {
                // The picked zone again: straight to the colour picker (when its effect has a colour).
                let led = shown(&u).and_then(|p| p.leds.into_iter().find(|x| x.index == li));
                match led {
                    Some(l) if edit::led_shows_color(l.mode) => {
                        let u2 = u.clone();
                        let title = format!("Boja: {}", labels::g502_led_name(li));
                        view::pick_color(b, &title, l.color, move |rgb| {
                            with_edit(&u2, |m| {
                                if let Some(p) = profile_mut(m, pi) {
                                    if let Some(x) = p.leds.iter_mut().find(|x| x.index == li) {
                                        x.color = rgb;
                                    }
                                }
                            });
                            refresh(&u2);
                        });
                        return;
                    }
                    _ => LED_OPEN.with(|o| o.set(!o.get())),
                }
            } else {
                LED.with(|l| l.set(li));
                LED_OPEN.with(|o| o.set(true));
            }
            refresh(&u);
        });
        zbox.append(&b);
        zones.push((li, b, d));
    }
    row.append(&zbox);

    let ebox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    ebox.set_valign(gtk::Align::Center);
    let mut effects = Vec::new();
    for (mode, icon) in [(LedMode::Off, "off"), (LedMode::On, "sun"), (LedMode::Breathing, "wave"), (LedMode::Cycle, "cyc")] {
        let b = svg::icon_button(icon, 22, &labels::led_mode_text(mode));
        b.add_css_class("eff");
        view::key(&b, &format!("led-mode-{icon}"));
        let u = ui.clone();
        b.connect_clicked(move |_| {
            let li = LED.with(|l| l.get());
            with_edit(&u, |m| {
                if let Some(p) = profile_mut(m, pi) {
                    if let Some(x) = p.leds.iter_mut().find(|x| x.index == li) {
                        edit::set_led_mode(x, mode);
                    }
                }
            });
            refresh(&u);
        });
        ebox.append(&b);
        effects.push((mode, b));
    }
    row.append(&ebox);

    // Colour and brightness of the picked zone (a click on its circle opens them).
    let detail = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    detail.set_valign(gtk::Align::Center);
    let bright_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bright_row.append(&svg::icon("sun", 18));
    let bright = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 255.0, 1.0);
    bright.set_draw_value(false);
    bright.set_size_request(if wide { 150 } else { 120 }, -1);
    bright.set_hexpand(!wide);
    view::key(&bright, "led-bright");
    set_tip(&bright, "Svjetlina");
    let u = ui.clone();
    bright.connect_value_changed(move |s| {
        if syncing() {
            return;
        }
        let v = s.value().round().clamp(0.0, 255.0) as u32;
        let li = LED.with(|l| l.get());
        with_edit(&u, |m| {
            if let Some(p) = profile_mut(m, pi) {
                if let Some(x) = p.leds.iter_mut().find(|x| x.index == li) {
                    x.brightness = v;
                }
            }
        });
    });
    bright_row.append(&bright);
    detail.append(&bright_row);
    if wide {
        row.append(&detail);
        (row, Some(LightCtl { zones, looks, effects, detail, bright, bright_row }))
    } else {
        // Narrow: zones and effects in one row, colour and brightness under them.
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 8);
        outer.set_widget_name("light");
        row.set_widget_name("");
        outer.append(&row);
        outer.append(&detail);
        (outer, Some(LightCtl { zones, looks, effects, detail, bright, bright_row }))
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
            let on = mapping.as_ref().map(|x| edit::same_mapping(x, &b.mapping)).unwrap_or(false);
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

fn fill_dpi(ui: &Rc<Ui>, c: &DpiCtl, base: &Mouse, p: &Profile, live: &LiveState) {
    let pi = p.index;
    let used = live.live();
    let mouse_uses_this = used.map(|l| l.profile) == Some(pi);
    let busy = ui.busy.get();

    // What the mouse uses now (read from the mouse itself): the gauge's tooltip.
    match live {
        LiveState::Known(l) => {
            let dpi = base
                .profiles
                .iter()
                .find(|x| x.index == l.profile)
                .and_then(|x| x.resolutions.iter().find(|r| r.index == l.level))
                .map(|r| r.dpi.label());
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
        .filter(|i| p.resolutions.iter().any(|r| r.index == *i && !r.disabled))
        .or_else(|| p.resolutions.iter().find(|r| r.active && !r.disabled).map(|r| r.index))
        .or_else(|| p.resolutions.iter().find(|r| !r.disabled).map(|r| r.index));
    ui.open_level.set(open);
    {
        let mut m = c.model.borrow_mut();
        m.dots = p
            .resolutions
            .iter()
            .filter(|r| !r.disabled)
            .map(|r| (r.index, match r.dpi { Dpi::Single(d) => d, Dpi::Xy(x, _) => x }, r.default))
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

    let Some(r) = open.and_then(|o| p.resolutions.iter().find(|r| r.index == o)) else {
        for w in [c.act.upcast_ref::<gtk::Widget>(), c.def.upcast_ref(), c.off.upcast_ref(), c.spin.upcast_ref()] {
            w.set_sensitive(false);
        }
        c.unlock.set_visible(false);
        set_tip(&c.area, "DPI: nijedna razina nije uključena");
        return;
    };
    let current = match r.dpi {
        Dpi::Single(d) => d,
        Dpi::Xy(x, _) => x,
    };
    let mut tags: Vec<&str> = vec![];
    if r.active {
        tags.push("aktivna");
    }
    if r.default {
        tags.push("zadana");
    }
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
    let off_on_mouse = base.profiles.iter().find(|x| x.index == pi).and_then(|x| x.resolutions.iter().find(|x| x.index == r.index)).is_some_and(|x| x.disabled);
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

fn fill_light(c: &LightCtl, p: &Profile, busy: bool) {
    let li = LED.with(|l| l.get());
    let open = LED_OPEN.with(|o| o.get());
    *c.looks.borrow_mut() = p.leds.iter().map(|l| (l.index, art::led_look(l), l.index == li)).collect();
    for (i, b, d) in &c.zones {
        d.queue_draw();
        if let Some(l) = p.leds.iter().find(|l| l.index == *i) {
            set_tip(b, &format!("{}: {}", labels::g502_led_name(*i), labels::led_mode_text(l.mode)));
        }
        b.set_sensitive(!busy);
    }
    let Some(led) = p.leds.iter().find(|l| l.index == li) else { return };
    let usable: Vec<LedMode> = led_modes(led).into_iter().map(|(m, _)| m).collect();
    for (mode, b) in &c.effects {
        set_class(b, "on", led.mode == *mode);
        b.set_sensitive(usable.contains(mode) && !busy);
        set_tip(b, &format!("{}: {}", labels::g502_led_name(li), labels::led_mode_text(*mode)));
    }
    // In "Stalno" and "Isključeno" the mouse reports brightness 0 even while it lights.
    c.detail.set_visible(open && edit::led_shows_brightness(led.mode));
    c.bright_row.set_visible(edit::led_shows_brightness(led.mode));
    // The picked zone's circle opens the colour picker when clicked again.
    for (i, b, _) in &c.zones {
        if *i == li && edit::led_shows_color(led.mode) {
            set_tip(b, &format!("{}: boja {}. Klikni za drugu boju.", labels::g502_led_name(li), art::hex(led.color)));
        }
    }
    if (c.bright.value() - led.brightness.min(255) as f64).abs() > 0.5 {
        c.bright.set_value(led.brightness.min(255) as f64);
    }
    c.bright.set_sensitive(!busy);
}

/// The banner over the tab: the edited profile is not the one the mouse uses (DPI, buttons and
/// lighting are then felt only after switching the mouse to it).
fn update_banner(ui: &Rc<Ui>) {
    let v = &ui.mouse;
    let shown = ui.shown_profile.get();
    let live = ui.live.borrow().live();
    let ready = ui.mouse_status.borrow().is_none() && ui.base.borrow().is_some();
    match (ready, shown, live) {
        (true, Some(edit_p), Some(l)) if edit_p != l.profile => {
            v.slot.set_visible(true);
            v.slot.set_visible_child_name("warn");
            v.banner_text.set_text(&labels::other_profile_note(edit_p, l.profile));
            v.banner_button.set_label(&labels::switch_profile_button(edit_p));
            let disabled = ui
                .edited
                .borrow()
                .as_ref()
                .and_then(|m| m.profiles.iter().find(|p| p.index == edit_p).map(|p| p.disabled))
                .unwrap_or(false);
            v.banner_button.set_sensitive(!ui.busy.get() && !disabled);
        }
        // The same place, quietly: nothing below moves when the warning comes or goes.
        (true, Some(edit_p), live) => {
            v.slot.set_visible(true);
            // The hidden warning keeps its text: its height (three lines and the button in a
            // narrow window) is what the place takes.
            v.banner_text.set_text(&labels::other_profile_note(edit_p, edit_p));
            v.banner_button.set_label(&labels::switch_profile_button(edit_p));
            v.same_text.set_text(&match live {
                Some(_) => format!("Uređuješ profil {}, koji miš sada koristi.", edit_p + 1),
                None => format!("Uređuješ profil {}. {}.", edit_p + 1, labels::LIVE_UNKNOWN),
            });
            v.slot.set_visible_child_name("same");
        }
        _ => v.slot.set_visible(false),
    }
}

fn set_mapping(m: &mut Mouse, pi: u32, bi: u32, mapping: Mapping) {
    if let Some(p) = profile_mut(m, pi) {
        if let Some(x) = p.buttons.iter_mut().find(|x| x.index == bi) {
            x.mapping = mapping;
        }
    }
}

/// "Druga tipka…": waits for a key or combination; Esc cancels.
fn capture_key(ui: &Rc<Ui>, pi: u32, bi: u32) {
    let d = view::alert(
        &format!("{}: druga tipka", button_title(bi)),
        "Pritisni tipku ili kombinaciju, npr. Ctrl+Shift+T. Esc odustaje.",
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

fn render_problem(ui: &Rc<Ui>, status: MouseStatus) {
    let body = &ui.mouse.problem.body;
    match status {
        MouseStatus::NotConnected => {
            body.append(&text_label(
                "Miš G502 HERO nije pronađen. Provjeri je li spojen (USB 046d:c08b) pa pritisni F5.",
                &["warn"],
            ));
        }
        MouseStatus::ServiceUnavailable(e) => {
            body.append(&text_label(&format!("Ne mogu razgovarati s mišem. {e}"), &["warn"]));
            body.append(&text_label(
                "Uslugu ratbagd možeš pokrenuti sam u terminalu (aplikacija to ne radi umjesto tebe):",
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

/// The DPI scale as drawn: model and the x of every dot (at the scale's real width).
#[cfg(test)]
pub fn dpi_scale(_ui: &Rc<Ui>) -> Option<(DpiModel, Vec<f64>, f64)> {
    CTL.with(|c| {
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
    let pi = CTL.with(|c| c.borrow().as_ref().map(|c| c.profile)).unwrap_or(0);
    if (to - x).abs() >= 2.0 {
        drag_level_to(ui, pi, idx, xs[i] + (to - x), w);
    }
}

/// Scale of the drawing at the stage's real size (`None` without drawing).
#[cfg(test)]
pub fn stage_scale(_ui: &Rc<Ui>) -> Option<f64> {
    CTL.with(|c| {
        let c = c.borrow();
        let a = c.as_ref()?.stage.as_ref()?;
        Some(stage_geom(a.width() as f64, a.height() as f64).s)
    })
}

// ---------------------------------------------------------------------------
// Primijeni / Odbaci / Vrati prvu kopiju
// ---------------------------------------------------------------------------

/// A message in the confirmation's style (no title: the text says it all).
fn info_dialog(ui: &Rc<Ui>, class: &str, body: &str, lines: &[String]) {
    let mut all: Vec<(String, &str)> = vec![(body.to_string(), class)];
    all.extend(lines.iter().map(|l| (format!("• {l}"), class)));
    confirm_view::message(&ui.window, Device::Mouse, &all, None);
}

pub fn on_discard(ui: &Rc<Ui>) {
    relock_all();
    let base = ui.base.borrow().clone();
    *ui.edited.borrow_mut() = base;
    refresh(ui);
}

/// `--demo-potvrda`: a sample change on the fake mouse (Profil 2, razina 4: 2400 → 2500,
/// and default), then the confirmation. Nothing can be written in demo mode.
pub fn demo_confirmation(ui: &Rc<Ui>) {
    let kind = DEMO_KIND.with(|k| k.borrow().clone());
    let special = (1u32 << 30) + 13;
    let mut shown = 1;
    let base = ui.base.borrow().clone();
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        match kind.as_str() {
            // izgled/potvrda.png, left: Profil 4, Logo and Crtice from yellow to red.
            "boje" => {
                shown = 3;
                *ui.live.borrow_mut() = LiveState::Known(Live { profile: 3, level: 1 });
                if let Some(p) = profile_mut(m, 3) {
                    p.leds[0].color = (224, 27, 36);
                    p.leds[1].color = (192, 28, 40);
                }
            }
            // Right: Profil 1 while the mouse uses profile 4; 6400 → 7000 (cannot come back), G6.
            "mijesano" => {
                shown = 0;
                if let Some(p) = profile_mut(m, 0) {
                    p.resolutions[3].dpi = Dpi::Single(7000);
                    p.buttons[5].mapping = Mapping::Special(special);
                    p.report_rate = Some(500);
                    edit::set_led_mode(&mut p.leds[1], LedMode::Breathing);
                    p.leds[1].color = (97, 214, 255);
                    p.leds[0].brightness = 128;
                    let _ = levels::set_enabled(p, 1, false);
                }
            }
            // Two profiles and many changes (the list scrolls, the buttons stay).
            "dva" => {
                shown = 1;
                if let Some(p) = profile_mut(m, 1) {
                    p.resolutions[0].dpi = Dpi::Single(450);
                    p.resolutions[1].dpi = Dpi::Single(1000);
                    p.resolutions[3].dpi = Dpi::Single(3000);
                    p.leds[0].color = (255, 120, 0);
                    p.leds[1].color = (255, 120, 0);
                    p.report_rate = Some(500);
                    p.buttons[3].mapping = Mapping::Key(30);
                    p.buttons[6].mapping = Mapping::Button(3);
                }
                if let Some(p) = profile_mut(m, 4) {
                    p.leds[0].color = (0, 200, 120);
                    p.buttons[7].mapping = Mapping::None;
                    p.buttons[8].mapping = Mapping::Special(special);
                }
            }
            _ => {
                if let Some(p) = profile_mut(m, 1) {
                    if let Some(r) = p.resolutions.iter_mut().find(|r| r.index == 3) {
                        r.dpi = Dpi::Single(2500);
                    }
                    let _ = levels::make_default(p, 3);
                }
            }
        }
    }
    ui.shown_profile.set(Some(shown));
    ui.open_level.set(Some(3));
    render_mouse(ui);
    if kind == "vrati" {
        // "Vrati prvu kopiju" with a sample copy: the mouse now has 3000 where the copy has 2950.
        let Some(copy) = base else { return };
        let mut now = copy.clone();
        now.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
        now.profiles[1].report_rate = Some(500);
        now.profiles[1].leds[0].color = (255, 120, 0);
        now.profiles[4].buttons[5].mapping = Mapping::Key(30);
        let sheet = confirm::mouse_restore_sheet(&now, &copy);
        let u = ui.clone();
        confirm_view::show(&ui.window, &sheet, move || u.mouse_toast.show("Demo način: ništa se ne vraća."));
        return;
    }
    on_apply(ui);
}

thread_local! {
    /// `--demo-potvrda <vrsta>`: boje, mijesano, dva, vrati (empty = the old sample).
    static DEMO_KIND: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn set_demo_kind(kind: &str) {
    DEMO_KIND.with(|k| *k.borrow_mut() = kind.to_string());
}

pub fn on_apply(ui: &Rc<Ui>) {
    let (Some(base), Some(edited)) = (ui.base.borrow().clone(), ui.edited.borrow().clone()) else { return };
    if holds_unwritten(ui) {
        info_dialog(ui, "warn", labels::UNWRITTEN, &[]);
        return;
    }
    let problems = edit::validate(&base, &edited);
    if !problems.is_empty() {
        info_dialog(ui, "warn", "Ovo se ne može zapisati. Ispravi pa pokušaj ponovno:", &problems);
        return;
    }
    if edit::diff(&base, &edited).is_empty() {
        return;
    }
    let Some(dir) = ui.backup_dir.clone() else {
        info_dialog(ui, "bad", "Ne znam gdje spremiti prvu kopiju (HOME nije postavljen), pa ništa ne zapisujem.", &[]);
        return;
    };
    // The first copy is still saved before the first write (in apply_changes); if that fails,
    // nothing is written and the error is shown as text.
    let sheet = confirm::write_sheet(&base, &edited, ui.live.borrow().live().map(|l| l.profile));
    let u = ui.clone();
    confirm_view::show(&ui.window, &sheet, move || {
        if u.demo_mouse {
            u.mouse_toast.show("Demo način: ništa se ne zapisuje.");
            return;
        }
        run_job(&u, false, {
            let (dir, base, edited) = (dir.clone(), base.clone(), edited.clone());
            move |bus, live| edit::apply_changes(bus, live, &dir, &base, &edited, edit::Timing::REAL)
        });
    });
}

pub fn on_restore(ui: &Rc<Ui>) {
    // Also reached from an older message's "Vrati", when the clock itself would be off.
    if ui.busy.get() {
        info_dialog(ui, "warn", labels::MOUSE_BUSY, &[]);
        return;
    }
    if ui.mouse_status.borrow().is_some() || ui.base.borrow().is_none() {
        info_dialog(ui, "warn", labels::RESTORE_NEEDS_MOUSE, &[]);
        return;
    }
    if ui.demo_mouse {
        ui.mouse_toast.show("Demo način: ništa se ne vraća.");
        return;
    }
    let Some(dir) = ui.backup_dir.clone() else { return };
    let saved = match backup::load_first_copy(&dir) {
        Ok(Some(b)) => b,
        Ok(None) => {
            info_dialog(ui, "dim", "Na miš još ništa nije zapisano, pa nema prve kopije za vratiti.", &[]);
            return;
        }
        Err(e) => {
            info_dialog(ui, "bad", &format!("Prva kopija se ne može pročitati: {e}"), &[]);
            return;
        }
    };
    let Some(base) = ui.base.borrow().clone() else { return };
    if holds_unwritten(ui) {
        info_dialog(ui, "warn", labels::UNWRITTEN, &[]);
        return;
    }
    let sheet = confirm::mouse_restore_sheet(&base, &saved.mouse);
    if sheet.rows().next().is_none() {
        if sheet.notes.is_empty() {
            info_dialog(ui, "dim", "Miš već ima postavke iz prve kopije.", &[]);
        } else {
            info_dialog(ui, "warn", "Sve ostalo je već kao u prvoj kopiji. Ovo se ne može vratiti:", &sheet.notes);
        }
        return;
    }
    let u = ui.clone();
    confirm_view::show(&ui.window, &sheet, move || {
        let dir = dir.clone();
        run_job(&u, true, move |bus, live| edit::restore_first_copy(bus, live, &dir, edit::Timing::REAL));
    });
}

/// The test hook for `--demo-potvrda` text checks.
#[cfg(test)]
pub fn confirmation_body(ui: &Rc<Ui>) -> Option<String> {
    let (Some(base), Some(edited)) = (ui.base.borrow().clone(), ui.edited.borrow().clone()) else { return None };
    labels::write_target_note(&edit::written_profiles(&edit::diff(&base, &edited)), ui.live.borrow().live().map(|l| l.profile))
}

/// The mouse's own interface when it could not be opened: every use says why.
struct Unopened(onboard::LiveError);

impl LiveMouse for Unopened {
    fn read(&mut self) -> Result<onboard::Live, onboard::LiveError> {
        Err(self.0.clone())
    }
    fn set_profile(&mut self, _: u32) -> Result<(), onboard::LiveError> {
        Err(self.0.clone())
    }
    fn set_level(&mut self, _: u32) -> Result<(), onboard::LiveError> {
        Err(self.0.clone())
    }
}

/// Runs a write/restore in a worker thread with ratbagd and the mouse's own HID++ interface
/// (to keep its profile and level), then shows the outcome and the mouse as read back.
fn run_job(
    ui: &Rc<Ui>,
    restoring: bool,
    job: impl FnOnce(&SystemBus, Option<&mut dyn LiveMouse>) -> Outcome + Send + 'static,
) {
    if ui.busy.replace(true) {
        ui.mouse_toast.show(labels::MOUSE_BUSY);
        return;
    }
    refresh(ui);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || match SystemBus::connect() {
            Ok(bus) => match onboard::open_real() {
                Ok(mut live) => job(&bus, Some(&mut live)),
                // The job says why nothing can be written.
                Err(e) => job(&bus, Some(&mut Unopened(e))),
            },
            Err(e) => Outcome { error: Some(format!("Nema veze s ratbagd: {e:?}. Ništa nije zapisano.")), ..Default::default() },
        })
        .await;
        let out = res.unwrap_or_else(|_| Outcome { error: Some("Posao je neočekivano prekinut.".into()), ..Default::default() });
        show_outcome(&u, &out, restoring);
        let live = match out.live_after {
            Some(l) => LiveState::Known(l),
            None => gio::spawn_blocking(read_live_now).await.unwrap_or(LiveState::Unread),
        };
        *u.live.borrow_mut() = live;
        let status = match out.readback.clone() {
            Some(m) => MouseStatus::Ready(m),
            None => gio::spawn_blocking(read_mouse_now).await.unwrap_or(MouseStatus::Error("Čitanje nije uspjelo.".into())),
        };
        // Only now does the window show the mouse as it is after the job.
        u.busy.set(false);
        finish_job(&u, &out, status);
    });
}

/// Shows what the mouse really reports now. The collected changes are dropped only when a write
/// was tried; when nothing was sent, they stay (as long as the mouse is as it was).
pub fn finish_job(ui: &Rc<Ui>, out: &Outcome, status: MouseStatus) {
    if out.wrote {
        *ui.edited.borrow_mut() = None;
        *ui.base.borrow_mut() = None;
    }
    // Why nothing was written must not give way to what the new read has to say.
    let why = out.error.as_deref().filter(|_| !out.wrote);
    take_status(ui, status, true, why);
}

/// Success: one line that disappears after 4 s. Warnings and errors stay until closed.
#[cfg(test)]
pub fn show_test_error(ui: &Rc<Ui>, text: &str) {
    // Nothing written (wrote = false), so no dialog opens.
    show_outcome(ui, &Outcome { error: Some(text.into()), ..Default::default() }, false);
}

/// A write that failed half way (wrote = true): the message in the confirmation's style.
#[cfg(test)]
pub fn show_test_failed_write(ui: &Rc<Ui>, text: &str) {
    show_outcome(ui, &Outcome { wrote: true, error: Some(text.into()), ..Default::default() }, false);
}

#[cfg(test)]
pub fn show_test_success(ui: &Rc<Ui>) {
    show_outcome(ui, &Outcome { wrote: true, ..Default::default() }, true);
}

fn show_outcome(ui: &Rc<Ui>, out: &Outcome, restoring: bool) {
    if out.ok() {
        let mut t = if restoring && !out.not_restored.is_empty() {
            labels::MOUSE_RESTORED_EXCEPT.to_string()
        } else if out.wrote {
            labels::mouse_done(restoring).to_string()
        } else {
            "Nije bilo ničega za promijeniti.".into()
        };
        if out.first_copy_created {
            t.push_str(" Prva kopija je spremljena.");
        }
        ui.mouse_toast.show(&t);
    }
    let mut lines: Vec<(String, &str)> = Vec::new();
    if let Some(e) = &out.error {
        lines.push((e.clone(), "bad"));
    }
    if !out.mismatches.is_empty() {
        lines.push(("Nakon zapisivanja miš ne javlja ovo kako treba:".into(), "bad"));
        for m in &out.mismatches {
            lines.push((format!("• {m}"), "bad"));
        }
    }
    if !out.not_restored.is_empty() {
        lines.push(("Nije vraćeno:".into(), "warn"));
        for n in &out.not_restored {
            lines.push((format!("• {n}"), "warn"));
        }
    }
    for n in &out.notes {
        lines.push((n.clone(), "warn"));
    }
    let failed = !out.ok() && out.wrote;
    // Always replaced: after a successful write or restore an old red error must go.
    let refs: Vec<(&str, &str)> = lines.iter().map(|(t, c)| (t.as_str(), *c)).collect();
    let unwritten = out.readback.as_ref().is_some_and(|m| !m.unwritten.is_empty());
    set_result(ui, &refs, failed && !unwritten);
    if failed {
        // Text, in the confirmation's style.
        let mut all: Vec<(String, &str)> = vec![("Zapisivanje nije uspjelo do kraja.".into(), "bad")];
        all.extend(out.error.iter().map(|e| (e.clone(), "bad")));
        all.extend(out.mismatches.iter().map(|m| (format!("• {m}"), "bad")));
        let restore: Option<Rc<dyn Fn()>> = if unwritten {
            // Nothing can be brought back until ratbagd reads the mouse again.
            all.push((labels::UNWRITTEN.into(), "warn"));
            None
        } else if ui.first_copy_exists() {
            all.push(("Možeš vratiti prvu kopiju.".into(), "dim"));
            let u = ui.clone();
            Some(Rc::new(move || on_restore(&u)))
        } else {
            None
        };
        confirm_view::message(&ui.window, Device::Mouse, &all, restore);
    }
}
