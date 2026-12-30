//! The "Slušalice" tab (izgled/slusalice.png): the G733 drawing in its lighting
//! colours, tiles for the upper and lower LEDs and auto power-off on the right, the sidetone at the
//! microphone, the equalizer presets and the 10-band equalizer below. Battery from
//! headsetcontrol, everything else over HID++ 2.0. "Čisti mikrofon" under the sidetone is a
//! PipeWire filter on the computer (`lhub::mic`), so it works with the headset off too. The
//! drawn microphone is lit red when muted and green when live, with a small sign under it; that
//! comes from the sound itself (`lhub::mic_live`), heard only while the page can be seen.
//!
//! Everything shown is read from the headset. A switched-off headset is grey with its controls
//! off and no battery value. Sliders write when released; every write is read back and compared
//! (see `g733::apply`). Lighting is written temporarily (last byte 0); only the disk button
//! stores it (1).
//!
//! Byte layouts and preset curves: felipearomani/g733-control, MIT License.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, gdk, gio, glib};

use lhub::art;
use lhub::g733::{
    self, Change, G733State, Light, Outcome, ReadError, EFFECT_BREATHE, EFFECT_CYCLE, EFFECT_OFF, EFFECT_STATIC,
};
use lhub::headset::{self as hc, Battery, HeadsetStatus, SystemRunner};
use lhub::labels;
use lhub::mic::{self, MicPaths, MicStatus};

use crate::svg::{self, set_tip};
use crate::view;
use lhub::confirm;
use crate::confirm_view;
use crate::{clear, text_label, Ui};

const AUTO_OFF_CHOICES: [u8; 5] = [5, 15, 30, 60, 0];
const EFFECT_ORDER: [u16; 4] = [EFFECT_OFF, EFFECT_STATIC, EFFECT_BREATHE, EFFECT_CYCLE];
const PRESET_ICONS: [&str; 4] = ["flat", "bass", "steps", "film"];
/// Tile widths around the drawing (px) and the drawing's smallest and largest scale.
const RIGHT_W: f64 = 240.0;
const MIC_W: f64 = 200.0;
const MIN_SCALE: f64 = 0.17;
const MAX_SCALE: f64 = 0.5;
const OFF_TEXT: &str = "Slušalice su ugašene";

/// `LHUB_DEMO_SLUSALICE=1`: show a fake G733 (to check the layout without the
/// headset). Nothing is ever written in this mode.
fn demo() -> bool {
    std::env::var_os("LHUB_DEMO_SLUSALICE").is_some()
}

fn demo_refused(ui: &Rc<Ui>) -> bool {
    if demo() {
        ui.hs_toast.show("Demo način: ništa se ne zapisuje.");
    }
    demo()
}

thread_local! {
    /// Changes made while another headset request was running; sent right after it.
    static QUEUE: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    /// "Vrati" confirmed while another request was running; done right after it.
    static RESTORE: RefCell<Option<Restore>> = const { RefCell::new(None) };
    /// The lines of the message shown.
    static RESULT: RefCell<Vec<(String, &'static str)>> = const { RefCell::new(Vec::new()) };
    /// Changes being written right now.
    static SENDING: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    /// The error of the last save of "Moj": a write that succeeds does not take it away.
    static MY_EQ_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The message shown says only that the headset was off and nothing was written: it goes by
    /// itself when the headset is back.
    static ONLY_OFF: Cell<bool> = const { Cell::new(false) };
    /// The run just started waited behind another one: its success must not take away the error
    /// of that one.
    static WAITED: Cell<bool> = const { Cell::new(false) };
    /// Last light seen for (zone, effect) and last colour of a zone, so that switching an effect
    /// off and on brings back what it had.
    static SEEN_LIGHTS: RefCell<HashMap<(u8, u16), Light>> = RefCell::new(HashMap::new());
    static SEEN_COLORS: RefCell<HashMap<u8, (u8, u8, u8)>> = RefCell::new(HashMap::new());
    #[cfg(test)]
    static SENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The lighting was changed since it was last stored in the headset. The headset cannot
    /// tell what it has stored, so this follows the writes made from this window.
    static LIGHT_UNSAVED: Cell<bool> = const { Cell::new(false) };
}

/// A confirmed "Vrati".
pub struct Restore {
    pub dir: PathBuf,
    /// The lighting differs from the copy (or could not be read).
    pub lights_back: bool,
    /// What the first copy brings back.
    pub copy: Vec<Change>,
}

/// End of a headset request: show the result, then send what waited in the queue. `wrote`: it was
/// a write or a restore, so an error it left must stay when what waited succeeds.
pub fn finish(ui: &Rc<Ui>, wrote: bool) {
    ui.headset_busy.set(false);
    SENDING.with(|s| s.borrow_mut().clear());
    render(ui);
    send_waiting(ui, wrote);
}

fn send_waiting(ui: &Rc<Ui>, behind_write: bool) {
    if let Some(r) = RESTORE.with(|r| r.borrow_mut().take()) {
        // What is in the queue now was changed after "Vrati": the end of the restore sends it.
        restore(ui, r);
        return;
    }
    let waiting: Vec<Change> = QUEUE.with(|q| q.borrow_mut().drain(..).collect());
    if !waiting.is_empty() {
        WAITED.with(|w| w.set(behind_write));
        run(ui, waiting);
        WAITED.with(|w| w.set(false));
    }
}

/// A write of `changes` is running, as far as the page knows (tests).
#[cfg(test)]
pub fn hold_sending(ui: &Ui, changes: Vec<Change>) {
    ui.headset_busy.set(true);
    SENDING.with(|s| *s.borrow_mut() = changes);
}

/// Something still waits to be sent, or the clean microphone is being changed.
pub fn waiting() -> bool {
    QUEUE.with(|q| !q.borrow().is_empty())
        || RESTORE.with(|r| r.borrow().is_some())
        || MIC.with(|m| {
            let m = m.borrow();
            m.running.is_some_and(|op| op != MicOp::Read) || m.pending.is_some()
        })
}

/// Tests never send anything: what would be sent is only noted. True when noted.
fn noted(_what: impl FnOnce() -> String) -> bool {
    #[cfg(test)]
    SENT.with(|s| s.borrow_mut().push(_what()));
    cfg!(test)
}

#[cfg(test)]
pub fn take_sent() -> Vec<String> {
    SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// What one read of the headset gives: battery (headsetcontrol) and the G733 state.
pub type Reader = fn() -> (HeadsetStatus, Result<G733State, ReadError>);

/// Reads battery (headsetcontrol) and the G733 state (HID++, read functions only).
fn read_now() -> (HeadsetStatus, Result<G733State, ReadError>) {
    if demo() {
        let mut f = lhub::fake_g733::FakeG733::new();
        f.eq = [7, 6, 4, 2, 0, 0, 0, 0, 0, 0];
        f.sidetone = 20;
        let mut h = lhub::hidpp::Hidpp::new(f);
        let battery = HeadsetStatus::Ready(hc::Headset {
            capabilities: vec![],
            battery: Battery::Level { percent: 64, charging: false },
        });
        return (battery, g733::read_state(&mut h));
    }
    let battery = hc::read_headset(&SystemRunner::default());
    let state = g733::open_real().and_then(|mut h| g733::read_state(&mut h));
    (battery, state)
}

/// How often the open headset page checks whether the headset is on and its battery.
pub const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    /// A slider of the headset page is held (no check may change values under the pointer).
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    /// Quiet checks started (tests count them).
    static POLLS: Cell<u32> = const { Cell::new(0) };
}

#[cfg(test)]
pub fn polls() -> u32 {
    POLLS.with(|p| p.get())
}

#[cfg(test)]
pub fn set_dragging(on: bool) {
    DRAGGING.with(|d| d.set(on));
}

/// A quiet check may run: the headset page is open, the window can be seen, nothing is being
/// written or read, and no slider is held.
pub fn poll_allowed(ui: &Ui) -> bool {
    page_seen(ui) && !ui.headset_busy.get() && !DRAGGING.with(|d| d.get())
}

/// The headset page is open and the window can be seen.
fn page_seen(ui: &Ui) -> bool {
    let page = ui.stack.visible_child_name().as_deref() == Some("slusalice");
    let seen = ui.window.is_visible()
        && ui.window.is_mapped()
        && ui
            .window
            .surface()
            .and_downcast::<gdk::Toplevel>()
            .map(|t| !t.state().intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED))
            .unwrap_or(true);
    page && seen
}

// ---------------------------------------------------------------------------
// The light on the drawn microphone
// ---------------------------------------------------------------------------

/// What tells whether the microphone is muted (`None` = unknown); dropping it ends the listening.
pub type Feed = Box<dyn Fn() -> Option<bool>>;

/// Demo mode never listens: `LHUB_DEMO_MIKROFON=ugasen` or `ukljucen`; anything else is unknown.
#[cfg_attr(test, allow(dead_code))]
fn demo_listen() -> Feed {
    let muted = match std::env::var("LHUB_DEMO_MIKROFON").as_deref() {
        Ok("ugasen") => Some(true),
        Ok("ukljucen") => Some(false),
        _ => None,
    };
    Box::new(move || muted)
}

/// Tests can never reach the real sound system.
fn listen() -> Feed {
    #[cfg(test)]
    return crate::ui_tests::fake_listen();
    #[cfg(not(test))]
    if demo() {
        demo_listen()
    } else {
        let l = lhub::mic_live::listen();
        Box::new(move || l.muted())
    }
}

#[derive(Default)]
pub struct MicLight {
    /// Held while the page can be seen and the headset is on.
    feed: RefCell<Option<Feed>>,
    muted: Cell<Option<bool>>,
    /// Puts `muted` on the drawing now on the page.
    show: RefCell<Option<Rc<dyn Fn()>>>,
}

/// How often the microphone's state is put on the page, and listening started or ended.
const LIGHT_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// Follows the microphone for as long as the window lives.
pub fn watch_mic(ui: &Rc<Ui>) {
    let weak = Rc::downgrade(ui);
    glib::timeout_add_local(LIGHT_EVERY, move || match weak.upgrade() {
        Some(ui) => {
            update_mic_light(&ui);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    // A closed window ends the listening at once: the program may end before the next look.
    let weak = Rc::downgrade(ui);
    ui.window.connect_unmap(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.mic_light.feed.borrow_mut().take();
        }
    });
}

fn update_mic_light(ui: &Ui) {
    // The narrow window has no drawing, and a headset that is off has no microphone.
    let wanted = page_seen(ui) && ui.wide.get() && matches!(*ui.g733.borrow(), Some(Ok(_)));
    let muted = {
        let mut feed = ui.mic_light.feed.borrow_mut();
        if wanted {
            feed.get_or_insert_with(listen)()
        } else {
            *feed = None;
            None
        }
    };
    if ui.mic_light.muted.replace(muted) != muted {
        let show = ui.mic_light.show.borrow().clone();
        if let Some(show) = show {
            show();
        }
    }
}

/// Puts the state on the drawing (`drawing`, on `area`) and on the sign under the microphone.
fn mic_light_on_stage(ui: &Rc<Ui>, drawing: &Rc<svg::Drawing>, area: &gtk::DrawingArea, sign: &gtk::Box) {
    let icon = svg::icon("mic", 18);
    sign.append(&icon);
    icon.set_hexpand(true);
    let weak = Rc::downgrade(ui);
    let (drawing, area, sign) = (drawing.clone(), area.downgrade(), sign.downgrade());
    let show: Rc<dyn Fn()> = Rc::new(move || {
        let (Some(ui), Some(area), Some(sign)) = (weak.upgrade(), area.upgrade(), sign.upgrade()) else { return };
        let state = current(&ui);
        let muted = ui.mic_light.muted.get().filter(|_| state.is_some());
        if let Some(s) = &state {
            if drawing.set(art::headset_svg(Some(s), muted)) {
                area.queue_draw();
            }
        }
        sign.set_visible(muted.is_some());
        let Some(muted) = muted else { return };
        let name = if muted { "micoff" } else { "mic" };
        svg::set_icon(&icon, name);
        icon.set_widget_name(&format!("icon-{name}"));
        sign.remove_css_class(if muted { "live" } else { "muted" });
        sign.add_css_class(if muted { "muted" } else { "live" });
        set_tip(&sign, if muted { "Mikrofon je ugašen" } else { "Mikrofon je uključen" });
    });
    show();
    *ui.mic_light.show.borrow_mut() = Some(show);
}

/// Every `POLL_EVERY` while the page is open: reads (only reads) whether the headset is on and
/// its battery. Switching off greys the page; switching on loads the settings again and removes
/// the old red message. Returns whether a read was started.
pub fn poll(ui: &Rc<Ui>) -> bool {
    poll_with(ui, read_now)
}

pub fn poll_with(ui: &Rc<Ui>, reader: Reader) -> bool {
    if !poll_allowed(ui) {
        return false;
    }
    POLLS.with(|p| p.set(p.get() + 1));
    // The clean microphone too: the filter or the default source can change without us.
    mic_run(ui, MicOp::Read);
    // Busy (without greying anything): a write asked for meanwhile waits in the queue.
    ui.headset_busy.set(true);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(reader).await;
        if DRAGGING.with(|d| d.get()) || QUEUE.with(|q| !q.borrow().is_empty()) {
            // A slider was grabbed or moved meanwhile: what was read is old and must not move it
            // back. The next check tells the rest.
            u.headset_busy.set(false);
            update_busy(&u);
            send_waiting(&u, false);
            return;
        }
        let was_on = matches!(*u.g733.borrow(), Some(Ok(_)));
        match res {
            Ok((b, Ok(s))) => {
                *u.headset.borrow_mut() = Some(b);
                *u.g733.borrow_mut() = Some(Ok(s));
                if !was_on && ONLY_OFF.with(|o| o.get()) {
                    // Back on: the old message that they were off is not true any more.
                    set_result(&u, &[]);
                }
            }
            Ok((b, Err(e))) => {
                *u.headset.borrow_mut() = Some(b);
                *u.g733.borrow_mut() = Some(Err(e));
            }
            Err(_) => {}
        }
        finish(&u, false);
    });
    true
}

/// Reads battery (headsetcontrol) and the G733 state (HID++, read functions only).
pub fn reload(ui: &Rc<Ui>) {
    mic_run(ui, MicOp::Read);
    if ui.headset_busy.replace(true) {
        return;
    }
    update_busy(ui);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(read_now).await;
        match res {
            Ok((b, s)) => {
                *u.headset.borrow_mut() = Some(b);
                *u.g733.borrow_mut() = Some(s);
            }
            Err(_) => *u.g733.borrow_mut() = Some(Err(ReadError::Other("čitanje je prekinuto".into()))),
        }
        finish(&u, false);
        if demo() {
            demo_steps(&u);
        }
    });
}

/// Screenshots only, in demo mode: `LHUB_DEMO_DOLJE=1` scrolls the page to the bottom;
/// `LHUB_DEMO_BOJA=RRGGBB` then changes the first zone's colour in the shown state,
/// the same way a read-back after a write does; `LHUB_DEMO_UGASENE=1` shows the
/// headset switched off. Nothing is sent to any device.
fn demo_steps(ui: &Rc<Ui>) {
    let down = std::env::var_os("LHUB_DEMO_DOLJE").is_some();
    let off = std::env::var_os("LHUB_DEMO_UGASENE").is_some();
    let color = std::env::var("LHUB_DEMO_BOJA").ok().and_then(|h| {
        let v = u32::from_str_radix(h.trim_start_matches('#'), 16).ok()?;
        Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
    });
    if off {
        *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("demo".into())));
        render(ui);
    }
    if !down && color.is_none() {
        return;
    }
    let u = ui.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
        if down {
            let adj = u.hs_scroll.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
        }
        let Some(col) = color else { return };
        let u2 = u.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(Ok(s)) = u2.g733.borrow_mut().as_mut() {
                if let Some((_, l)) = s.lights.first_mut() {
                    *l = l.with_color(col);
                }
            }
            render(&u2);
        });
    });
}

/// Battery number and colour class; `None` = nothing to show.
fn battery_text(ui: &Ui) -> Option<(String, String, &'static str)> {
    match ui.headset.borrow().as_ref() {
        Some(HeadsetStatus::Ready(h)) => match &h.battery {
            Battery::Level { percent, charging } => Some((
                percent.to_string(),
                format!("Baterija {percent}%{}", if *charging { ", puni se" } else { "" }),
                if *percent >= 40 { "ok" } else if *percent >= 15 { "low" } else { "bad" },
            )),
            Battery::Charging => Some(("⚡".into(), "Baterija se puni".into(), "ok")),
            Battery::Unavailable(_) => Some(("—".into(), "Baterija se ne može pročitati".into(), "dim")),
            Battery::NotSupported => None,
        },
        Some(HeadsetStatus::NotConnected) => None,
        Some(HeadsetStatus::ToolMissing) => Some(("—".into(), "Baterija: headsetcontrol nije instaliran".into(), "dim")),
        Some(HeadsetStatus::Error(_)) => Some(("—".into(), "Baterija se ne može pročitati".into(), "dim")),
        None => None,
    }
}

/// Puts new values into controls that already exist (no rebuild, so nothing on the page moves).
type Updater = Box<dyn Fn(&Rc<Ui>, &G733State)>;

struct Live {
    /// Everything that decides which controls exist. Same shape = only the values change.
    shape: String,
    update: Vec<Updater>,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    /// True while `render` puts values into controls: their signals must not write anything.
    static SYNCING: Cell<bool> = const { Cell::new(false) };
    /// The last state read while the headset was on (shown grey and disabled while it is off).
    static LAST: RefCell<Option<G733State>> = const { RefCell::new(None) };
    static BUILDS: Cell<u32> = const { Cell::new(0) };
    /// The lasting parts of the page that tests look at.
    static PARTS: RefCell<Option<Parts>> = const { RefCell::new(None) };
    /// Colour shown by each zone's colour circle (tests).
    static PICKERS: RefCell<Vec<(u8, view::CircleState)>> = const { RefCell::new(Vec::new()) };
}

#[cfg_attr(not(test), allow(dead_code))]
struct Parts {
    save: Option<gtk::Button>,
    battery: gtk::Box,
    grey: bool,
}

fn syncing() -> bool {
    SYNCING.with(|s| s.get())
}

/// The headset as last read, with the changes that are being written or wait to be written: new
/// changes are built on these, so none of them takes another one back.
fn current(ui: &Ui) -> Option<G733State> {
    let s = match &*ui.g733.borrow() {
        Some(Ok(s)) => s.clone(),
        _ => return None,
    };
    let s = SENDING.with(|c| s.with_changes(c.borrow().iter()));
    // In the order they go out: "Vrati" comes before what was changed after it.
    let s = RESTORE.with(|r| s.with_changes(r.borrow().iter().flat_map(|r| r.copy.iter())));
    Some(QUEUE.with(|c| s.with_changes(c.borrow().iter())))
}

fn remember_light(zone: u8, l: &Light) {
    SEEN_LIGHTS.with(|m| m.borrow_mut().insert((zone, l.effect), l.clone()));
    if l.uses_color() {
        SEEN_COLORS.with(|m| m.borrow_mut().insert(zone, l.color()));
    }
}

/// `l` with another effect: colour and brightness from `l` where it has them, the rest as this
/// effect last had it on this zone.
fn switch_effect(zone: u8, l: &Light, effect: u16) -> Light {
    remember_light(zone, l);
    let mut n = match SEEN_LIGHTS.with(|m| m.borrow().get(&(zone, effect)).cloned()) {
        Some(seen) => match l.brightness().filter(|b| *b > 0) {
            Some(b) => seen.with_brightness(b),
            None => seen,
        },
        None => l.with_effect(effect),
    };
    if let Some(c) = SEEN_COLORS.with(|m| m.borrow().get(&zone).copied()) {
        n = n.with_color(c);
    }
    n
}

fn current_light(ui: &Ui, zone: u8) -> Option<Light> {
    current(ui).and_then(|s| s.light(zone).cloned())
}

fn sorted_zones(s: &G733State) -> Vec<g733::Zone> {
    // The upper LEDs first, then the lower ones (as in the picture).
    let mut zones = s.zones.clone();
    zones.sort_by_key(g733::zone_place);
    zones
}

fn auto_off_choices(cur: u8) -> Vec<u8> {
    let mut choices: Vec<u8> = AUTO_OFF_CHOICES.to_vec();
    if !choices.contains(&cur) {
        choices.insert(0, cur);
    }
    choices
}

fn effect_options(z: &g733::Zone, cur: u16) -> Vec<u16> {
    let mut options: Vec<u16> = EFFECT_ORDER.iter().copied().filter(|e| z.supports(*e)).collect();
    if !options.contains(&cur) {
        options.insert(0, cur);
    }
    options
}

fn shape(ui: &Ui, s: &G733State) -> String {
    let zones: Vec<String> = sorted_zones(s)
        .iter()
        .map(|z| format!("{}:{:?}", z.index, s.light(z.index).map(|l| effect_options(z, l.effect))))
        .collect();
    format!(
        "{}|{:?}|{:?}|{}|{:?}|{}|{:?}|{:?}",
        ui.wide.get(),
        s.eq_info,
        s.eq.as_ref().map(|g| g.len()),
        s.sidetone.is_some(),
        s.auto_off.map(auto_off_choices),
        s.lights.is_empty(),
        zones,
        s.notes
    )
}

/// How many times the tab was built from scratch (tests check that a write does not).
#[cfg(test)]
pub fn builds() -> u32 {
    BUILDS.with(|b| b.get())
}

/// Shows the state. When the same controls fit (a write re-reads the headset and calls this),
/// only their values change, so the page does not jump. Otherwise the page is rebuilt, with
/// focus and scroll position kept.
pub fn render(ui: &Rc<Ui>) {
    update_busy(ui);
    if let Some(s) = current(ui) {
        let k = shape(ui, &s);
        if let Some(live) = LIVE.with(|l| l.borrow_mut().take()) {
            if live.shape == k {
                SYNCING.with(|x| x.set(true));
                for f in &live.update {
                    f(ui, &s);
                }
                SYNCING.with(|x| x.set(false));
                LIVE.with(|l| *l.borrow_mut() = Some(live));
                remember_read(ui);
                update_save(ui);
                return;
            }
        }
    }
    BUILDS.with(|b| b.set(b.get() + 1));
    let kept = view::keep(&ui.window, &ui.hs_page, &ui.hs_scroll);
    render_cards(ui);
    view::restore(&kept, &ui.hs_page, &ui.hs_scroll);
    let u = ui.clone();
    glib::idle_add_local_once(move || crate::check_layout(&u));
}

/// What the headset itself last said (shown grey when it goes off).
fn remember_read(ui: &Ui) {
    if let Some(Ok(s)) = &*ui.g733.borrow() {
        for (z, l) in &s.lights {
            remember_light(*z, l);
        }
        LAST.with(|l| *l.borrow_mut() = Some(s.clone()));
    }
}

/// Busy state without rebuilding anything (so focus is not lost while a write runs).
fn update_busy(ui: &Rc<Ui>) {
    let busy = ui.headset_busy.get();
    let first_copy = ui.backup_dir.as_ref().map(|d| g733::first_copy_path(d).exists()).unwrap_or(false);
    ui.hs_restore.set_sensitive(!busy && first_copy && matches!(*ui.g733.borrow(), Some(Ok(_))));
}

/// The disk button only when the lighting differs from what was last stored.
fn update_save(ui: &Rc<Ui>) {
    let on = current(ui).is_some() && LIGHT_UNSAVED.with(|l| l.get());
    PARTS.with(|p| {
        if let Some(s) = p.borrow().as_ref().and_then(|p| p.save.clone()) {
            s.set_visible(on);
        }
    });
}

/// Remembers a lighting write: temporary ones make the disk button appear, storing hides it.
pub fn lights_written(ui: &Rc<Ui>, changes: &[Change], outs: &[Outcome]) {
    // What was done last on each zone decides: true = there is something to store.
    let mut zones: HashMap<u8, bool> = HashMap::new();
    for (i, c) in changes.iter().enumerate() {
        if let Change::Light { zone, persist, .. } = c {
            match (outs.get(i).is_some_and(|o| o.ok()), *persist) {
                (true, stored) => drop(zones.insert(*zone, !stored)),
                // Storing that failed can be tried again.
                (false, true) => drop(zones.insert(*zone, true)),
                (false, false) => {}
            }
        }
    }
    if !zones.is_empty() {
        LIGHT_UNSAVED.with(|l| l.set(zones.values().any(|v| *v)));
    }
    update_save(ui);
}

fn render_cards(ui: &Rc<Ui>) {
    update_busy(ui);
    let body = &ui.hs_body;
    clear(body);
    // A slider held until now is gone and will not tell when it is let go.
    DRAGGING.with(|d| d.set(false));
    LIVE.with(|l| *l.borrow_mut() = None);
    PARTS.with(|p| *p.borrow_mut() = None);
    PICKERS.with(|p| p.borrow_mut().clear());
    ui.mic_light.show.borrow_mut().take();
    let state = ui.g733.borrow().clone();
    remember_read(ui);
    let wide = ui.wide.get();
    // What is shown: the headset now, or (grey, disabled) what it had before it went off.
    let (shown, on) = match &state {
        Some(Ok(_)) => (current(ui), true),
        _ => (LAST.with(|l| l.borrow().clone()), false),
    };
    let message = match &state {
        None => Some((String::from("Čitam slušalice…"), "dim")),
        Some(Err(ReadError::Offline(_))) => Some((OFF_TEXT.to_string(), "warn")),
        Some(Err(e)) => Some((e.text(), "warn")),
        Some(Ok(_)) => None,
    };
    if matches!(state, Some(Err(_))) {
        // Switched off: an old "Zapisano" line must not stay on screen.
        ui.hs_toast.hide();
    }
    let mut up: Vec<Updater> = Vec::new();

    // Battery (top right); never while the headset is off.
    let battery = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    battery.add_css_class("battery");
    battery.set_valign(gtk::Align::Start);
    battery.set_halign(gtk::Align::End);
    battery.append(&svg::icon("bat", 24));
    let bat_l = gtk::Label::new(None);
    bat_l.add_css_class("batnum");
    battery.append(&bat_l);
    let show_battery = {
        let (b, l) = (battery.clone(), bat_l.clone());
        move |ui: &Ui, on: bool| match (on, battery_text(ui)) {
            (true, Some((num, tip, class))) => {
                l.set_text(&num);
                for k in ["dim", "ok", "low", "bad"] {
                    b.remove_css_class(k);
                }
                b.add_css_class(class);
                set_tip(&b, &tip);
                b.set_visible(true);
            }
            _ => b.set_visible(false),
        }
    };
    show_battery(ui, on);
    up.push(Box::new(move |u, _| show_battery(u, true)));

    let msg = message.as_ref().map(|(t, c)| {
        let l = text_label(t, &[c]);
        l.set_widget_name("hs-message");
        l
    });

    // The drawing in the zones' colours (grey when off).
    let drawing = Rc::new(svg::Drawing::default());
    drawing.set(art::headset_svg(if on { shown.as_ref() } else { None }, None));

    let mut tiles_right: Vec<(gtk::Widget, Option<(f64, f64)>)> = Vec::new();
    let mut sidetone: Option<gtk::Widget> = None;
    if let Some(s) = &shown {
        for z in sorted_zones(s) {
            // The line ends on the zone's end of the light line on the right earcup.
            let anchor = match g733::zone_place(&z) {
                g733::ZonePlace::Upper => Some((905.0, 1125.0)),
                g733::ZonePlace::Lower => Some((797.0, 1388.0)),
                g733::ZonePlace::Other(_) => None,
            };
            if let Some(t) = light_tile(ui, s, &z, &mut up) {
                tiles_right.push((t.upcast(), anchor));
            }
        }
        if let Some(t) = timer_tile(ui, s, &mut up) {
            tiles_right.push((t.upcast(), None));
        }
        sidetone = mic_tile(ui, s, &mut up).map(|t| t.upcast());
    }
    // At the microphone: the sidetone and under it the clean microphone.
    let mic = gtk::Box::new(gtk::Orientation::Vertical, 12);
    if let Some(t) = &sidetone {
        mic.append(t);
    }
    mic.append(&clean_mic_tile(ui));

    let stage_area = gtk::DrawingArea::new();
    if wide {
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        top.set_vexpand(true);
        // The sign under the microphone: red and crossed out when muted, green when live.
        let sign = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sign.set_widget_name("hs-mic-sign");
        sign.add_css_class("micsign");
        let stage = build_stage(&stage_area, drawing.clone(), &tiles_right, (&mic, sidetone.as_ref()), &sign, !on);
        mic_light_on_stage(ui, &drawing, &stage_area, &sign);
        // The battery in the top right corner, over the stage (as in the picture).
        stage.add_overlay(&battery);
        top.append(&stage);
        if let Some(m) = &msg {
            m.set_halign(gtk::Align::Center);
            body.append(m);
        }
        body.append(&top);
    } else {
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let m = msg.clone().unwrap_or_else(|| text_label("", &[]));
        m.set_hexpand(true);
        head.append(&m);
        head.append(&battery);
        body.append(&head);
        // No drawing: the tiles one under the other.
        let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
        list.set_widget_name("hs-tiles");
        for (t, _) in &tiles_right {
            t.set_size_request(-1, -1);
            list.append(t);
        }
        list.append(&mic);
        body.append(&list);
    }
    {
        let (d, a) = (drawing.clone(), stage_area.clone());
        up.push(Box::new(move |ui, s| {
            if d.set(art::headset_svg(Some(s), ui.mic_light.muted.get())) {
                a.queue_draw();
            }
        }));
    }

    let mut save = None;
    if let Some(s) = &shown {
        let (row, sv) = presets_row(ui, s, &mut up);
        body.append(&row);
        save = sv;
        body.append(&eq_card(ui, s, &mut up));
        for n in &s.notes {
            body.append(&text_label(&format!("Nije pročitano — {n}"), &["warn", "small"]));
        }
    }
    if !on {
        // Off: the same controls, but none of them can be used.
        let mut c = body.first_child();
        while let Some(w) = c {
            if w.widget_name() != "hs-message" {
                set_insensitive_controls(&w);
            }
            c = w.next_sibling();
        }
    }
    PARTS.with(|p| *p.borrow_mut() = Some(Parts { save, battery: battery.clone(), grey: !on }));
    if let (true, Some(s)) = (on, &shown) {
        LIVE.with(|l| *l.borrow_mut() = Some(Live { shape: shape(ui, s), update: up }));
    }
    update_save(ui);
    update_mic_light(ui);
}

/// Every control under `w` is switched off (the page itself keeps scrolling).
fn set_insensitive_controls(w: &gtk::Widget) {
    // The clean microphone does not need the headset to be on.
    if w.widget_name() == CLEAN_MIC {
        return;
    }
    if w.is::<gtk::Button>() || w.is::<gtk::Scale>() {
        w.set_sensitive(false);
        return;
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        set_insensitive_controls(&x);
        c = x.next_sibling();
    }
}

/// Where the drawing goes in a stage `w`×`h`: scale, left and top.
fn hs_geom(w: f64, h: f64) -> (f64, f64, f64) {
    let (hw, hh) = art::HEADSET_SIZE;
    let sw = (w - RIGHT_W - MIC_W - 16.0) / (1.213 * hw);
    let sh = (h - 8.0) / hh;
    let s = sw.min(sh).clamp(MIN_SCALE, MAX_SCALE);
    let (dw, dh) = (s * hw, s * hh);
    let total = MIC_W + 0.093 * dw + dw + 0.12 * dw + RIGHT_W;
    let ox = ((w - total) / 2.0).max(0.0) + MIC_W + 0.093 * dw;
    (s, ox, ((h - dh) / 2.0).max(4.0))
}

const RIGHT_Y: [f64; 3] = [0.35, 0.59, 0.83];
const MIC_Y: f64 = 0.78;
const MIC_ANCHOR: (f64, f64) = (110.0, 1600.0);
/// The sign under the microphone: the centre and the top of it on the drawing, and its size.
const SIGN_AT: (f64, f64) = (136.0, 1680.0);
const SIGN_SIZE: (f64, f64) = (22.0, 35.0);

/// The headset drawing with the tiles right and the microphone's left, and lines to the parts.
/// `mic`: the left column and the sidetone tile in it that the line starts from.
/// `sign`: under the drawn microphone; on a low stage it moves up just enough to stay on it.
fn build_stage(
    area: &gtk::DrawingArea,
    drawing: Rc<svg::Drawing>,
    right: &[(gtk::Widget, Option<(f64, f64)>)],
    (column, sidetone): (&gtk::Box, Option<&gtk::Widget>),
    sign: &gtk::Box,
    grey: bool,
) -> gtk::Overlay {
    let (hw, hh) = art::HEADSET_SIZE;
    area.set_hexpand(true);
    area.set_vexpand(true);
    let min_w = MIC_W + RIGHT_W + 16.0 + 1.213 * MIN_SCALE * hw;
    let min_h = MIN_SCALE * hh + 8.0;
    area.set_size_request(min_w.ceil() as i32, min_h.ceil() as i32);
    let o = gtk::Overlay::new();
    o.set_child(Some(area));
    o.set_widget_name("hs-stage");
    o.set_hexpand(true);
    let mut placed: Vec<(gtk::Widget, bool, usize)> = Vec::new();
    let mut lines: Vec<(bool, usize, (f64, f64))> = Vec::new();
    for (i, (t, anchor)) in right.iter().enumerate().take(RIGHT_Y.len()) {
        t.set_size_request(RIGHT_W as i32, -1);
        o.add_overlay(t);
        placed.push((t.clone(), true, i));
        if let Some(a) = anchor {
            lines.push((true, i, *a));
        }
    }
    column.set_size_request(MIC_W as i32, -1);
    o.add_overlay(column);
    placed.push((column.clone().upcast(), false, 0));
    o.add_overlay(sign);
    let sign = sign.clone().upcast::<gtk::Widget>();
    let sidetone = sidetone.cloned();
    if sidetone.is_some() {
        lines.push((false, 0, MIC_ANCHOR));
    }
    // Centre of each right tile as placed (pushed apart when they would touch).
    let centres: Rc<RefCell<Vec<f64>>> = Rc::default();
    let c2 = centres.clone();
    // Where the line leaves the sidetone tile.
    let mic_y: Rc<Cell<f64>> = Rc::default();
    let m2 = mic_y.clone();
    o.connect_get_child_position(move |o, child| {
        let (s, ox, oy) = hs_geom(o.width() as f64, o.height() as f64);
        let (dw, dh) = (s * hw, s * hh);
        if *child == sign {
            let size = (96.0 * s).clamp(SIGN_SIZE.0, SIGN_SIZE.1).round();
            let x = ox + SIGN_AT.0 * s - size / 2.0;
            let y = (oy + SIGN_AT.1 * s).min(o.height() as f64 - size);
            return Some(gdk::Rectangle::new(x.round() as i32, y.round() as i32, size as i32, size as i32));
        }
        let (_, right, i) = placed.iter().find(|(c, _, _)| c == child)?;
        let (_, nat) = child.preferred_size();
        let h = nat.height();
        if *right {
            let mut prev = f64::NEG_INFINITY;
            let mut tops = Vec::new();
            let mut cs = Vec::new();
            for (w, r, j) in placed.iter() {
                if !*r {
                    continue;
                }
                let hj = w.preferred_size().1.height() as f64;
                let top = (oy + RIGHT_Y[*j] * dh - hj / 2.0).max(prev + 10.0);
                prev = top + hj;
                tops.push(top);
                cs.push(top + hj / 2.0);
            }
            *c2.borrow_mut() = cs;
            let x = ox + 1.12 * dw;
            let y = tops.get(*i).copied().unwrap_or(0.0);
            Some(gdk::Rectangle::new(x.round() as i32, y.round() as i32, RIGHT_W as i32, h))
        } else {
            let x = ox - 0.093 * dw - MIC_W;
            // The sidetone stays level with the microphone; the column stays on the stage.
            let first = sidetone.as_ref().map_or(h, |t| t.preferred_size().1.height()) as f64;
            let y = (oy + MIC_Y * dh - first / 2.0).min((o.height() - h) as f64).max(0.0);
            m2.set(y + first / 2.0);
            Some(gdk::Rectangle::new(x.round() as i32, y.round() as i32, MIC_W as i32, h))
        }
    });
    area.set_draw_func(move |_, cr, w, h| {
        let (s, ox, oy) = hs_geom(w as f64, h as f64);
        let (dw, dh) = (s * hw, s * hh);
        cr.push_group();
        drawing.render(cr, ox, oy, dw, dh);
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(if grey { 0.45 } else { 1.0 });
        if grey {
            return;
        }
        cr.set_source_rgba(0.945, 0.945, 0.925, 0.42);
        cr.set_line_width(1.2);
        let mut ends = Vec::new();
        for (right, i, a) in &lines {
            let (ax, ay) = (ox + a.0 * s, oy + a.1 * s);
            if *right {
                let y = centres.borrow().get(*i).copied().unwrap_or(oy + RIGHT_Y[*i] * dh);
                let x = ox + 1.12 * dw;
                cr.move_to(x, y);
                cr.line_to(x - 0.03 * dw, y);
            } else {
                let (x, y) = (ox - 0.093 * dw, mic_y.get());
                cr.move_to(x, y);
                cr.line_to(x + 0.03 * dw, y);
            }
            cr.line_to(ax, ay);
            let _ = cr.stroke();
            ends.push((ax, ay));
        }
        for (x, y) in ends {
            cr.arc(x, y, 4.0, 0.0, 2.0 * PI);
            cr.set_source_rgb(0.945, 0.945, 0.925);
            let _ = cr.fill();
        }
    });
    o
}

/// Calls `f(value)` once when the person lets go of the slider (mouse, touch or key).
fn on_release(scale: &gtk::Scale, f: impl Fn(f64) + 'static) {
    // The wheel scrolls the page. It has no moment of letting go, so it would show a value that is
    // never sent, and it changed settings by accident.
    let all = scale.observe_controllers();
    let wheel: Vec<gtk::EventControllerScroll> = (0..all.n_items()).filter_map(|i| all.item(i).and_downcast()).collect();
    for c in &wheel {
        scale.remove_controller(c);
    }
    let hold =
        Rc::new(Hold { touched: Cell::new(false), key: Cell::new(false), pointer: Cell::new(false), f: Box::new(f) });
    let h = hold.clone();
    scale.connect_value_changed(move |_| h.moved());
    let focus = gtk::EventControllerFocus::new();
    let h = hold.clone();
    let weak = scale.downgrade();
    focus.connect_leave(move |_| {
        if let Some(s) = weak.upgrade() {
            Hold::focus_left(&h, &s);
        }
    });
    scale.add_controller(focus);
    // Locked or taken off the page while held: no release will come.
    let h = hold.clone();
    scale.connect_sensitive_notify(move |s| {
        if !s.get_sensitive() {
            h.let_go();
        }
    });
    let h = hold.clone();
    scale.connect_unmap(move |_| h.let_go());
    let events = gtk::EventControllerLegacy::new();
    events.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = scale.downgrade();
    let h = hold.clone();
    events.connect_event(move |_, ev| {
        if let Some(s) = weak.upgrade() {
            Hold::event(&h, ev.event_type(), &s);
        }
        glib::Propagation::Proceed
    });
    scale.add_controller(events);
    #[cfg(test)]
    HOLDS.with(|m| m.borrow_mut().push((scale.downgrade(), hold)));
}

/// What `on_release` knows about one slider.
struct Hold {
    /// Moved by the person and not yet given on.
    touched: Cell<bool>,
    /// A key is down on this slider: it writes only when the key is let go.
    key: Cell<bool>,
    /// The mouse button or a finger holds it.
    pointer: Cell<bool>,
    f: Box<dyn Fn(f64)>,
}

impl Hold {
    fn moved(&self) {
        if !syncing() {
            self.touched.set(true);
            if self.key.get() {
                DRAGGING.with(|d| d.set(true));
            }
        }
    }

    fn focus_left(this: &Rc<Hold>, scale: &gtk::Scale) {
        // The key will be let go elsewhere (Tab), so what it moved goes out now.
        if this.key.replace(false) {
            DRAGGING.with(|d| d.set(false));
            if scale.is_sensitive() && scale.is_mapped() {
                Hold::send(this, scale);
            }
        }
    }

    fn let_go(&self) {
        // Both are cleared, so no `||`.
        if self.key.replace(false) | self.pointer.replace(false) {
            self.touched.set(false);
            DRAGGING.with(|d| d.set(false));
        }
    }

    fn event(this: &Rc<Hold>, kind: gdk::EventType, scale: &gtk::Scale) {
        use gdk::EventType as E;
        match kind {
            E::ButtonPress | E::TouchBegin => {
                this.pointer.set(true);
                DRAGGING.with(|d| d.set(true));
            }
            E::KeyPress => this.key.set(true),
            E::KeyRelease if this.key.replace(false) => DRAGGING.with(|d| d.set(false)),
            E::ButtonRelease | E::TouchEnd | E::TouchCancel | E::GrabBroken => {
                this.pointer.set(false);
                DRAGGING.with(|d| d.set(false));
            }
            _ => {}
        }
        if matches!(kind, E::ButtonRelease | E::TouchEnd | E::KeyRelease) {
            Hold::send(this, scale);
        }
    }

    fn send(this: &Rc<Hold>, scale: &gtk::Scale) {
        if this.touched.replace(false) {
            let (v, h) = (scale.value(), this.clone());
            glib::idle_add_local_once(move || (h.f)(v));
        }
    }
}

#[cfg(test)]
thread_local! {
    static HOLDS: RefCell<Vec<(glib::WeakRef<gtk::Scale>, Rc<Hold>)>> = const { RefCell::new(Vec::new()) };
}

/// A press or release on a slider, as the pointer or the keyboard would send it.
#[cfg(test)]
pub fn slider_event(scale: &gtk::Scale, kind: gdk::EventType) {
    let hold = HOLDS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|(w, _)| w.upgrade().is_some());
        m.iter().find(|(w, _)| w.upgrade().as_ref() == Some(scale)).map(|(_, h)| h.clone())
    });
    Hold::event(&hold.expect("slider with on_release"), kind, scale);
}

#[cfg(test)]
pub fn is_dragging() -> bool {
    DRAGGING.with(|d| d.get())
}

fn set_on(b: &impl IsA<gtk::Widget>, on: bool) {
    if on {
        b.add_css_class("on");
    } else {
        b.remove_css_class("on");
    }
}

fn set_value_quietly(sc: &gtk::Scale, v: f64) {
    // Nothing moves under the pointer; the write or the check after letting go shows the rest.
    if !DRAGGING.with(|d| d.get()) && (sc.value() - v).abs() > 0.01 {
        sc.set_value(v);
    }
}

fn db_text(v: i8) -> String {
    if v > 0 { format!("+{v}") } else { v.to_string() }
}

/// Sends `changes` unless the headset already has them.
fn run_if(ui: &Rc<Ui>, differs: bool, changes: Vec<Change>) {
    if differs {
        run(ui, changes);
    }
}

fn tile_box() -> gtk::Box {
    let t = gtk::Box::new(gtk::Orientation::Vertical, 6);
    t.add_css_class("card");
    t.add_css_class("hstile");
    t
}

/// Upper or lower LEDs: colour circle, the four effects, and brightness for breathing/cycling.
fn light_tile(ui: &Rc<Ui>, s: &G733State, z: &g733::Zone, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let light = s.light(z.index).cloned()?;
    let zi = z.index;
    let name = g733::zone_name(z);
    let t = tile_box();
    t.set_widget_name(&format!("hs-zone-{zi}"));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let u = ui.clone();
    let cb = view::ColorCircle::new(34, "Boja rasvjete slušalica", move |col| {
        let Some(l) = current_light(&u, zi) else { return };
        run_if(&u, l.color() != col, vec![Change::Light { zone: zi, light: l.with_color(col), persist: false }]);
    });
    view::key(&cb.button, &format!("hs-picker-{zi}"));
    PICKERS.with(|p| p.borrow_mut().push((zi, cb.rgb_handle())));
    row.append(&cb.button);
    let options = effect_options(z, light.effect);
    let mut buttons: Vec<(u16, gtk::Button)> = Vec::new();
    for e in &options {
        let e = *e;
        let tip = format!("{name}: {}", g733::effect_name(e));
        let b = match confirm::known_effect_icon(e) {
            Some(i) => svg::icon_button(i, 22, &tip),
            None => {
                let b = gtk::Button::with_label(&g733::effect_name(e));
                b.add_css_class("chip");
                set_tip(&b, &tip);
                b
            }
        };
        b.add_css_class("eff");
        view::key(&b, &format!("hs-effect-{zi}-{e}"));
        let u = ui.clone();
        b.connect_clicked(move |_| {
            let Some(l) = current_light(&u, zi) else { return };
            run_if(&u, l.effect != e, vec![Change::Light { zone: zi, light: switch_effect(zi, &l, e), persist: false }]);
        });
        row.append(&b);
        buttons.push((e, b));
    }
    t.append(&row);

    // Brightness: always built, shown only for effects that use it.
    let br = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    br.append(&svg::icon("sun", 16));
    let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    view::key(&sc, &format!("hs-bright-{zi}"));
    sc.set_draw_value(false);
    sc.set_hexpand(true);
    set_tip(&sc, &format!("{name}: svjetlina"));
    let val = gtk::Label::new(None);
    val.add_css_class("dim");
    val.set_width_chars(4);
    val.set_xalign(1.0);
    let v2 = val.clone();
    sc.connect_value_changed(move |s| v2.set_text(&format!("{}%", s.value().round() as u8)));
    let u = ui.clone();
    on_release(&sc, move |v| {
        let v = v.round() as u8;
        let Some(l) = current_light(&u, zi) else { return };
        run_if(&u, l.brightness() != Some(v), vec![Change::Light { zone: zi, light: l.with_brightness(v), persist: false }]);
    });
    br.append(&sc);
    br.append(&val);
    t.append(&br);

    let show = move |l: &Light| {
        let cur = l.color();
        cb.set(art::light_look(l), cur);
        cb.button.set_sensitive(l.uses_color());
        set_tip(
            &cb.button,
            &if l.uses_color() && cur == (0, 0, 0) {
                format!("{name}: crna (ugašeno)")
            } else {
                format!("{name}: boja {}", art::hex(cur))
            },
        );
        for (e, b) in &buttons {
            set_on(b, l.effect == *e);
        }
        br.set_visible(l.brightness().is_some());
        let b = l.brightness().unwrap_or(0) as f64;
        set_value_quietly(&sc, b);
        val.set_text(&format!("{}%", sc.value().round() as u8));
    };
    show(&light);
    up.push(Box::new(move |_, s| {
        if let Some(l) = s.light(zi) {
            show(l);
        }
    }));
    Some(t)
}

/// Auto power-off: 5, 15, 30, 60 min or ∞ (never).
fn timer_tile(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let cur = s.auto_off?;
    let t = tile_box();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let ic = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    ic.append(&svg::icon("timer", 22));
    set_tip(&ic, "Gašenje nakon mirovanja");
    ic.set_margin_end(4);
    row.append(&ic);
    let mut chips: Vec<(gtk::Button, u8)> = Vec::new();
    // Equal widths, each label centred (∞ too), so nothing touches the tile's edge.
    let cbox = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    cbox.set_homogeneous(true);
    cbox.set_hexpand(true);
    for m in auto_off_choices(cur) {
        let label = if m == 0 { "∞".to_string() } else { m.to_string() };
        let b = gtk::Button::with_label(&label);
        b.add_css_class("chip");
        b.add_css_class("tchip");
        b.set_hexpand(true);
        set_tip(&b, &if m == 0 { "Gašenje: nikad (∞)".to_string() } else { format!("Gašenje nakon {m} min") });
        set_on(&b, m == cur);
        view::key(&b, &format!("autooff-{m}"));
        let u = ui.clone();
        b.connect_clicked(move |_| {
            let now = current(&u).and_then(|s| s.auto_off);
            run_if(&u, now != Some(m), vec![Change::AutoOff(m)]);
        });
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.5);
            l.set_halign(gtk::Align::Center);
        }
        cbox.append(&b);
        chips.push((b, m));
    }
    row.append(&cbox);
    t.append(&row);
    up.push(Box::new(move |_, s| {
        for (b, m) in &chips {
            set_on(b, s.auto_off == Some(*m));
        }
    }));
    Some(t)
}

/// Sidetone 0–100 at the microphone.
fn mic_tile(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let v = s.sidetone?;
    let t = tile_box();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&svg::icon("ear", 22));
    let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, g733::SIDETONE_MAX as f64, 1.0);
    view::key(&sc, "sidetone");
    set_tip(&sc, "Vlastiti glas (0 je isključeno)");
    sc.set_value(v as f64);
    sc.set_draw_value(false);
    sc.set_hexpand(true);
    sc.set_increments(1.0, 10.0);
    let val = gtk::Label::new(Some(&v.to_string()));
    val.add_css_class("num");
    val.set_width_chars(3);
    val.set_xalign(1.0);
    let v2 = val.clone();
    sc.connect_value_changed(move |s| v2.set_text(&format!("{}", s.value().round() as u8)));
    let u = ui.clone();
    on_release(&sc, move |v| {
        let v = v.round().clamp(0.0, 100.0) as u8;
        let now = current(&u).and_then(|s| s.sidetone);
        run_if(&u, now != Some(v), vec![Change::Sidetone(v)]);
    });
    row.append(&sc);
    row.append(&val);
    t.append(&row);
    up.push(Box::new(move |_, s| {
        if let Some(v) = s.sidetone {
            set_value_quietly(&sc, v as f64);
        }
    }));
    Some(t)
}

// ---------------------------------------------------------------------------
// Čisti mikrofon
// ---------------------------------------------------------------------------

/// Widget name of the tile; it stays usable while the headset is off.
const CLEAN_MIC: &str = "k-mic-clean";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MicOp {
    Read,
    On(u8),
    Off,
    Level(u8),
}

/// Does one `MicOp` and tells the state afterwards; faked in tests and demo mode.
pub type MicIo = fn(MicOp) -> (Result<(), String>, MicStatus);

#[cfg_attr(test, allow(dead_code))]
fn system_mic(op: MicOp) -> (Result<(), String>, MicStatus) {
    let Some(paths) = MicPaths::system() else {
        let none = MicStatus {
            on: false,
            present: false,
            problem: None,
            threshold: mic::DEFAULT_THRESHOLD,
            available: false,
        };
        return (Err("HOME nije postavljen.".into()), none);
    };
    let runner = SystemRunner::default();
    let done = match op {
        MicOp::Read => Ok(()),
        MicOp::On(v) => mic::enable(&runner, &paths, v),
        MicOp::Off => mic::disable(&runner, &paths),
        MicOp::Level(v) => mic::set_threshold(&runner, &paths, v),
    };
    (done, mic::status(&runner, &paths))
}

/// Demo mode only looks: `LHUB_DEMO_CISTI=1` shows it switched on.
#[cfg_attr(test, allow(dead_code))]
fn demo_mic(_: MicOp) -> (Result<(), String>, MicStatus) {
    let on = std::env::var_os("LHUB_DEMO_CISTI").is_some();
    (Ok(()), MicStatus { on, present: on, problem: None, threshold: mic::DEFAULT_THRESHOLD, available: true })
}

/// Tests can never reach the real sound system.
fn mic_io() -> MicIo {
    #[cfg(test)]
    return crate::ui_tests::fake_mic;
    #[cfg(not(test))]
    if demo() {
        demo_mic
    } else {
        system_mic
    }
}

struct Mic {
    /// None until the first read.
    status: Option<MicStatus>,
    /// The slider; written to the filter only while it is on.
    level: u8,
    running: Option<MicOp>,
    /// The newest change asked for while another one (or a read) was running.
    pending: Option<MicOp>,
    /// The error line shown for the last change.
    error: Option<String>,
}

impl Mic {
    const fn new() -> Mic {
        Mic { status: None, level: mic::DEFAULT_THRESHOLD, running: None, pending: None, error: None }
    }

    /// The switch being turned, now or next (true = on).
    fn switching(&self) -> Option<bool> {
        [self.pending, self.running].into_iter().flatten().find_map(|op| match op {
            MicOp::On(_) => Some(true),
            MicOp::Off => Some(false),
            MicOp::Read | MicOp::Level(_) => None,
        })
    }
}

thread_local! {
    static MIC: RefCell<Mic> = const { RefCell::new(Mic::new()) };
    /// Puts `MIC` into the tile now on the page.
    static MIC_SHOW: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn forget_mic() {
    MIC.with(|m| *m.borrow_mut() = Mic::new());
}

fn show_mic() {
    if let Some(show) = MIC_SHOW.with(|s| s.borrow().clone()) {
        show();
    }
}

/// One change or read at a time, outside the window's thread. A change asked for while a read or
/// a new level is written goes right after it (only the newest one); while the filter is switched
/// on or off nothing else is taken (the controls are locked then).
pub fn mic_run(ui: &Rc<Ui>, op: MicOp) {
    if op != MicOp::Read && demo_refused(ui) {
        show_mic();
        return;
    }
    let free = MIC.with(|m| {
        let mut m = m.borrow_mut();
        match m.running {
            None => {
                m.running = Some(op);
                true
            }
            Some(MicOp::Read | MicOp::Level(_)) if op != MicOp::Read && m.switching().is_none() => {
                m.pending = Some(op);
                false
            }
            Some(_) => false,
        }
    });
    show_mic();
    if free {
        mic_start(ui, op);
    }
}

/// `running` is already `op`.
fn mic_start(ui: &Rc<Ui>, op: MicOp) {
    let io = mic_io();
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || io(op)).await;
        let (done, status) = match res {
            Ok((done, status)) => (done, Some(status)),
            Err(_) => (Err("Promjena mikrofona je neočekivano prekinuta.".to_string()), None),
        };
        let (old, next) = MIC.with(|m| {
            let mut m = m.borrow_mut();
            let next = m.pending.take();
            if let Some(s) = status {
                // Only a running filter says where the slider is; otherwise it stays where it was
                // put (what was stored is taken once). With a change waiting, this is old news.
                if next.is_none() && (s.on || (m.status.is_none() && s.present)) {
                    m.level = s.threshold;
                }
                m.status = Some(s);
            }
            // A new level is only for a filter that runs; it takes the newest one.
            m.running = match next {
                Some(MicOp::Level(_)) if !m.status.is_some_and(|s| s.on) => None,
                Some(MicOp::Level(_)) => Some(MicOp::Level(m.level)),
                Some(MicOp::On(_)) => Some(MicOp::On(m.level)),
                other => other,
            };
            let old = (op != MicOp::Read).then(|| std::mem::replace(&mut m.error, done.clone().err()));
            (old, m.running)
        });
        if let Some(old) = old {
            swap_error(&u, old, done.err());
        }
        show_mic();
        if let Some(next) = next {
            mic_start(&u, next);
        }
    });
}

/// Takes a previous error away and adds the new one; other messages stay.
fn swap_error(ui: &Rc<Ui>, old: Option<String>, new: Option<String>) {
    let mut lines = RESULT.with(|r| r.borrow().clone());
    let had = lines.len();
    lines.retain(|(t, _)| Some(t) != old.as_ref() && Some(t) != new.as_ref());
    if new.is_none() && lines.len() == had {
        return;
    }
    lines.extend(new.map(|t| (t, "bad")));
    set_result(ui, &lines);
}

/// The slider was let go at `v`.
pub fn mic_level(ui: &Rc<Ui>, v: u8) {
    let changed = MIC.with(|m| {
        let mut m = m.borrow_mut();
        std::mem::replace(&mut m.level, v) != v && m.status.is_some_and(|s| s.on)
    });
    if changed {
        mic_run(ui, MicOp::Level(v));
    }
}

/// Microphone + "Čisti mikrofon", under it the switch and how strongly it cleans (0–100).
fn clean_mic_tile(ui: &Rc<Ui>) -> gtk::Box {
    let t = tile_box();
    t.set_widget_name(CLEAN_MIC);
    // Holds the focus while the switch and the slider are locked: the arrows do nothing there.
    let keys = gtk::EventControllerKey::new();
    let weak = t.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        use gdk::Key;
        let moves = [Key::Left, Key::Right, Key::Up, Key::Down, Key::Page_Up, Key::Page_Down, Key::Home, Key::End];
        if weak.upgrade().is_some_and(|t| t.is_focus()) && moves.contains(&key) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    t.add_controller(keys);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = svg::icon("mic", 20);
    icon.add_css_class("accent");
    head.append(&icon);
    let name = gtk::Label::new(Some("Čisti mikrofon"));
    name.add_css_class("tiletext");
    head.append(&name);
    t.append(&head);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let sw = gtk::Switch::new();
    sw.set_valign(gtk::Align::Center);
    view::key(&sw, "mic-switch");
    set_tip(&sw, "Čisti šum iz mikrofona");
    row.append(&sw);
    let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    view::key(&sc, "mic-level");
    set_tip(&sc, "Jačina čišćenja: više reže i tiši govor");
    sc.set_draw_value(false);
    sc.set_hexpand(true);
    sc.set_increments(1.0, 10.0);
    row.append(&sc);
    let val = gtk::Label::new(None);
    val.add_css_class("num");
    val.set_width_chars(3);
    val.set_xalign(1.0);
    row.append(&val);
    t.append(&row);
    let note = text_label("", &["warn", "small"]);
    note.set_max_width_chars(20);
    t.append(&note);

    let v2 = val.clone();
    sc.connect_value_changed(move |s| v2.set_text(&format!("{}", s.value().round() as u8)));
    let u = ui.clone();
    on_release(&sc, move |v| mic_level(&u, v.round().clamp(0.0, 100.0) as u8));
    let u = ui.clone();
    sw.connect_active_notify(move |sw| {
        if syncing() {
            return;
        }
        let level = MIC.with(|m| m.borrow().level);
        mic_run(&u, if sw.is_active() { MicOp::On(level) } else { MicOp::Off });
    });

    let tile = t.downgrade();
    let show: Rc<dyn Fn()> = Rc::new(move || {
        let (status, level, switching) = MIC.with(|m| {
            let m = m.borrow();
            (m.status, m.level, m.switching())
        });
        let Some(tile) = tile.upgrade() else { return };
        let locked = switching.is_some();
        // While it is being switched, the switch shows what was asked for.
        let on = switching.unwrap_or_else(|| status.is_some_and(|s| s.on || s.present));
        // Switching off stays possible while our file is there, also without the package.
        let switch_usable = !locked && status.is_some_and(|s| s.available || s.present);
        // A locked control would hand the focus to the next slider: the tile takes it meanwhile.
        if locked {
            tile.set_focusable(true);
            if sw.is_focus() || sc.is_focus() {
                tile.grab_focus();
            }
        }
        let was = SYNCING.with(|x| x.replace(true));
        sw.set_active(on);
        sw.set_sensitive(switch_usable);
        sc.set_sensitive(!locked && status.is_some_and(|s| s.available));
        set_value_quietly(&sc, level as f64);
        val.set_text(&format!("{}", sc.value().round() as u8));
        SYNCING.with(|x| x.set(was));
        if !locked {
            if tile.is_focus() && switch_usable {
                sw.grab_focus();
            }
            tile.set_focusable(tile.is_focus());
        }
        let text = status.and_then(|s| if s.available { s.problem } else { Some(mic::MISSING_PACKAGE) });
        // While switching, the old trouble is not the news.
        let text = text.filter(|_| !locked);
        note.set_text(text.unwrap_or(""));
        note.set_visible(text.is_some());
    });
    show();
    MIC_SHOW.with(|s| *s.borrow_mut() = Some(show));
    t
}

/// Equalizer presets (Ravno, Bas, Koraci, Film, Moj) and the disk button.
fn presets_row(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> (gtk::Box, Option<gtk::Button>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_widget_name("hs-presets");
    let presets = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    presets.set_hexpand(true);
    if let Some(eqi) = s.eq_info.clone() {
        let dir = ui.backup_dir.clone();
        let mut chips: Vec<gtk::Button> = Vec::new();
        for (i, (name, curve)) in g733::PRESETS.iter().enumerate() {
            let b = svg::icon_button(PRESET_ICONS.get(i).copied().unwrap_or("flat"), 24, name);
            b.add_css_class("preset");
            view::key(&b, &format!("eq-preset-{i}"));
            let g = g733::preset_gains(curve, &eqi);
            let u = ui.clone();
            b.connect_clicked(move |_| {
                let now = current(&u).and_then(|s| s.eq);
                run_if(&u, now.as_ref() != Some(&g), vec![Change::Eq(g.clone())]);
            });
            presets.append(&b);
            chips.push(b);
        }
        let my = svg::icon_button("user", 24, "Moj");
        my.add_css_class("preset");
        view::key(&my, "eq-preset-moj");
        let (u, d) = (ui.clone(), dir.clone());
        my.connect_clicked(move |_| {
            // "Moj" is read when clicked: moving a slider saves a new one.
            let Some(g) = d.as_ref().and_then(|d| g733::load_my_eq(d)) else { return };
            let now = current(&u).and_then(|s| s.eq);
            if now.as_ref().map(|n| n.len()) == Some(g.len()) {
                run_if(&u, now.as_ref() != Some(&g), vec![Change::Eq(g)]);
            }
        });
        presets.append(&my);
        let show_presets = move |s: &G733State| {
            let Some(gains) = &s.eq else { return };
            let matched = g733::matching_preset(gains, &eqi);
            for (i, b) in chips.iter().enumerate() {
                set_on(b, matched == Some(i));
            }
            let mine = dir.as_ref().and_then(|d| g733::load_my_eq(d)).filter(|g| g.len() == gains.len());
            set_on(&my, matched.is_none() && mine.as_ref() == Some(gains));
            my.set_sensitive(mine.is_some());
            set_tip(&my, if mine.is_some() { "Moj" } else { "Moj: pomakni klizače pa se tvoja krivulja sprema ovdje" });
        };
        show_presets(s);
        up.push(Box::new(move |_, s| show_presets(s)));
    }
    row.append(&presets);
    if s.lights.is_empty() {
        return (row, None);
    }
    let save = svg::icon_button("save", 24, "Spremi rasvjetu u slušalice (trajno)");
    save.add_css_class("primaryi");
    save.add_css_class("big");
    view::key(&save, "hs-save");
    let u = ui.clone();
    save.connect_clicked(move |_| {
        let Some(s) = current(&u) else { return };
        let changes: Vec<Change> =
            s.lights.iter().map(|(z, l)| Change::Light { zone: *z, light: l.clone(), persist: true }).collect();
        run(&u, changes);
    });
    row.append(&save);
    (row, Some(save))
}

/// One band of the equalizer let go at `v` dB. The other bands are what the headset has or is about
/// to get, not where their sliders stand (they may be behind while a slider is held).
pub fn set_band(ui: &Rc<Ui>, dir: Option<&Path>, band: usize, v: f64) {
    let Some(old) = current(ui).and_then(|s| s.eq) else { return };
    let mut g = old.clone();
    let Some(b) = g.get_mut(band) else { return };
    *b = v.round() as i8;
    if g == old {
        return;
    }
    // Tests save only into a folder of their own.
    if let Some(d) = dir.filter(|d| !cfg!(test) || d.starts_with(std::env::temp_dir())) {
        // Remember the person's own curve as "Moj" (this file may be overwritten).
        let new = g733::save_my_eq(d, &g).err().map(|e| format!("Krivulja „Moj” nije spremljena: {e}"));
        let old = MY_EQ_ERROR.with(|m| m.replace(new.clone()));
        swap_error(ui, old, new);
    }
    run(ui, vec![Change::Eq(g)]);
}

fn eq_card(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 6);
    c.add_css_class("card");
    c.set_widget_name("hs-eq");
    // The drawing gets the extra height, not the equalizer.
    c.set_vexpand(false);
    let (Some(eqi), Some(gains)) = (s.eq_info.clone(), s.eq.clone()) else {
        c.append(&text_label("Ekvilizator nije pročitan", &["warn"]));
        return c;
    };
    let dir = ui.backup_dir.clone();
    let wide = ui.wide.get();
    let bands = gtk::Box::new(gtk::Orientation::Horizontal, if wide { 5 } else { 1 });
    bands.set_homogeneous(true);
    bands.set_size_request(-1, 200);
    let scales: Rc<Vec<gtk::Scale>> = Rc::new(
        gains
            .iter()
            .map(|g| {
                let sc = gtk::Scale::with_range(gtk::Orientation::Vertical, eqi.min_db as f64, eqi.max_db as f64, 1.0);
                sc.set_inverted(true);
                // GTK would fill from the bottom; the blue part is drawn from 0 instead.
                sc.set_has_origin(false);
                sc.add_css_class("eq");
                sc.set_draw_value(false);
                sc.set_digits(0);
                sc.set_vexpand(true);
                sc.set_halign(gtk::Align::Center);
                sc.set_increments(1.0, 3.0);
                sc.set_value(*g as f64);
                sc.set_margin_top(26);
                set_on_nz(&sc);
                sc
            })
            .collect(),
    );
    for (i, sc) in scales.iter().enumerate() {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        view::key(sc, &format!("eq-{i}"));
        let band = g733::band_label(eqi.bands_hz[i]);
        set_tip(sc, &format!("Ekvilizator {band} Hz"));
        col.append(&zero_bar(sc, eqi.min_db as f64, eqi.max_db as f64));
        let f = gtk::Label::new(Some(&band));
        f.add_css_class("dim");
        f.add_css_class("small");
        col.append(&f);
        bands.append(&col);
        sc.connect_value_changed(set_on_nz);
        let (u, d) = (ui.clone(), dir.clone());
        on_release(sc, move |v| set_band(&u, d.as_deref(), i, v));
    }
    c.append(&bands);
    up.push(Box::new(move |_, s| {
        if let Some(g) = &s.eq {
            for (sc, v) in scales.iter().zip(g) {
                set_value_quietly(sc, *v as f64);
            }
        }
    }));
    c
}

/// A knob away from 0 dB is blue (as in the picture).
fn set_on_nz(sc: &gtk::Scale) {
    if sc.value().round() != 0.0 {
        sc.add_css_class("nz");
    } else {
        sc.remove_css_class("nz");
    }
}

/// A vertical EQ slider whose blue part goes from 0 up or down to the knob, with its value in
/// dB above the knob while it is dragged or has the focus.
fn zero_bar(sc: &gtk::Scale, min: f64, max: f64) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_child(Some(sc));
    o.set_vexpand(true);
    let da = gtk::DrawingArea::new();
    da.set_can_target(false);
    o.add_overlay(&da);
    let held = Rc::new(Cell::new(false));
    let weak = sc.downgrade();
    let h2 = held.clone();
    da.set_draw_func(move |da, cr, _, _| {
        let Some(sc) = weak.upgrade() else { return };
        let Some(g) = zero_geometry(&sc, da.upcast_ref(), min, max) else { return };
        // A short mark at 0 dB.
        cr.set_source_rgba(0.95, 0.95, 0.93, 0.35);
        cr.rectangle(g.x - 7.0, g.y0 - 0.5, 14.0, 1.0);
        let _ = cr.fill();
        // From 0 to the edge of the knob, so the knob stays on top.
        let half = g.knob / 2.0;
        let (a, b) = if g.yv < g.y0 { (g.yv + half, g.y0) } else { (g.y0, g.yv - half) };
        if b - a >= 0.5 {
            // Off: as faint as the theme makes the other sliders' blue part (0.35 at half opacity).
            let alpha = if sc.is_sensitive() { 1.0 } else { 0.175 };
            cr.set_source_rgba(0x61 as f64 / 255.0, 0xD6 as f64 / 255.0, 1.0, alpha);
            cr.rectangle(g.x - 3.0, a, 6.0, b - a);
            let _ = cr.fill();
        }
        if h2.get() || sc.has_focus() {
            let t = format!("{} dB", db_text(sc.value().round() as i8));
            cr.select_font_face("MonaspiceNe Nerd Font", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
            cr.set_font_size(12.0);
            let w = cr.text_extents(&t).map(|e| e.x_advance()).unwrap_or(0.0);
            cr.move_to(g.x - w / 2.0, g.yv - half - 7.0);
            cr.set_source_rgb(0x61 as f64 / 255.0, 0xD6 as f64 / 255.0, 1.0);
            let _ = cr.show_text(&t);
        }
    });
    let d2 = da.clone();
    sc.connect_value_changed(move |_| d2.queue_draw());
    let d2 = da.clone();
    sc.connect_has_focus_notify(move |_| d2.queue_draw());
    let events = gtk::EventControllerLegacy::new();
    events.set_propagation_phase(gtk::PropagationPhase::Capture);
    let d2 = da.clone();
    events.connect_event(move |_, ev| {
        match ev.event_type() {
            gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => held.set(true),
            gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd | gdk::EventType::TouchCancel => held.set(false),
            _ => return glib::Propagation::Proceed,
        }
        d2.queue_draw();
        glib::Propagation::Proceed
    });
    sc.add_controller(events);
    o
}

fn find_css(w: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if w.css_name() == name {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = find_css(&x, name) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

/// Where 0 dB and the knob are, in `target` coordinates.
pub struct ZeroGeometry {
    pub y0: f64,
    pub yv: f64,
    pub x: f64,
    pub knob: f64,
}

pub fn zero_geometry(sc: &gtk::Scale, target: &gtk::Widget, min: f64, max: f64) -> Option<ZeroGeometry> {
    let trough = find_css(sc.upcast_ref(), "trough")?;
    let slider = find_css(&trough, "slider")?;
    let tb = trough.compute_bounds(target)?;
    let sb = slider.compute_bounds(target)?;
    let knob = sb.height() as f64;
    // The knob's centre moves over the trough minus one knob; the top is the maximum.
    let top = tb.y() as f64 + knob / 2.0;
    let bottom = (tb.y() + tb.height()) as f64 - knob / 2.0;
    let frac = if max > min { max / (max - min) } else { 0.5 };
    Some(ZeroGeometry {
        y0: top + frac * (bottom - top),
        yv: sb.y() as f64 + knob / 2.0,
        x: (tb.x() + tb.width() / 2.0) as f64,
        knob,
    })
}

// ---------------------------------------------------------------------------
// Test hooks
// ---------------------------------------------------------------------------

/// Is the disk button shown?
#[cfg(test)]
pub fn save_visible() -> bool {
    PARTS.with(|p| p.borrow().as_ref().and_then(|p| p.save.as_ref().map(|s| s.get_visible())).unwrap_or(false))
}

/// As after a successful lighting write (`persist` = stored with the disk button).
#[cfg(test)]
pub fn light_write_done(ui: &Rc<Ui>, persist: bool) {
    let Some(s) = current(ui) else { return };
    let Some((zone, light)) = s.lights.first().cloned() else { return };
    lights_written(ui, &[Change::Light { zone, light, persist }], &[Outcome::default()]);
}

/// The colour a zone's colour circle shows.
#[cfg(test)]
pub fn picker_color(zone: u8) -> Option<(u8, u8, u8)> {
    PICKERS.with(|p| p.borrow().iter().find(|(z, _)| *z == zone).map(|(_, s)| s.borrow().1))
}

/// (drawing grey, battery shown)
#[cfg(test)]
pub fn look() -> (bool, bool) {
    PARTS.with(|p| p.borrow().as_ref().map(|p| (p.grey, p.battery.get_visible())).unwrap_or((false, false)))
}

// ---------------------------------------------------------------------------
// Writing and restoring
// ---------------------------------------------------------------------------

fn set_result(ui: &Rc<Ui>, lines: &[(String, &'static str)]) {
    ONLY_OFF.with(|o| o.set(false));
    RESULT.with(|r| *r.borrow_mut() = lines.to_vec());
    clear(&ui.hs_result);
    if lines.is_empty() {
        ui.hs_result.set_visible(false);
        return;
    }
    ui.hs_result.add_css_class("card");
    for (t, c) in lines {
        // Not selectable: a message must never take the keyboard focus.
        ui.hs_result.append(&text_label(t, &[c, "small"]));
    }
    let close = svg::icon_button("x", 18, "Zatvori poruku");
    close.set_halign(gtk::Align::Start);
    let u = ui.clone();
    close.connect_clicked(move |_| {
        MY_EQ_ERROR.with(|m| m.take());
        set_result(&u, &[]);
    });
    ui.hs_result.append(&close);
    ui.hs_result.set_visible(true);
}

/// Success: one line that disappears after 4 s. Errors stay until "Zatvori poruku".
/// `waited`: these ran right behind another write, so an error shown now is that one's.
pub fn show_outcomes(ui: &Rc<Ui>, outs: &[Outcome], restoring: bool, waited: bool) {
    // What is on screen and stays: the errors of the write before this one, or the one of "Moj".
    let earlier: Vec<(String, &'static str)> = if waited {
        RESULT.with(|r| r.borrow().clone())
    } else {
        MY_EQ_ERROR.with(|m| m.borrow().clone()).into_iter().map(|t| (t, "bad")).collect()
    };
    if outs.iter().all(|o| o.ok()) {
        let what: Vec<String> = outs.iter().flat_map(|o| o.done.clone()).collect();
        let t = labels::headset_success(restoring, &what, outs.iter().any(|o| o.first_copy_created.is_some()));
        // An old red error from an earlier attempt must not stay next to the success line.
        if !waited {
            set_result(ui, &earlier);
        }
        ui.hs_toast.show(&t);
        return;
    }
    let only_off = earlier.is_empty() || ONLY_OFF.with(|o| o.get());
    let mut lines: Vec<(String, &'static str)> = earlier;
    for o in outs {
        if let Some(e) = &o.error {
            lines.push((e.clone(), "bad"));
        }
        for m in &o.mismatches {
            lines.push((format!("Ne podudara se: {m}"), "bad"));
        }
    }
    set_result(ui, &lines);
    ONLY_OFF.with(|o| o.set(only_off && outs.iter().all(|x| x.offline && x.done.is_empty())));
}

#[cfg(test)]
pub fn show_test_error(ui: &Rc<Ui>, text: &str) {
    show_outcomes(ui, &[Outcome { error: Some(text.into()), ..Default::default() }], false, false);
}

#[cfg(test)]
pub fn show_test_success(ui: &Rc<Ui>) {
    show_outcomes(ui, &[Outcome { done: vec!["vlastiti glas 60".into()], ..Default::default() }], false, false);
}

/// Writes changes one after another in the background, each with read-back and compare.
pub fn run(ui: &Rc<Ui>, changes: Vec<Change>) {
    if demo_refused(ui) {
        return;
    }
    let Some(dir) = ui.backup_dir.clone() else {
        set_result(ui, &[("Ne znam gdje spremiti kopiju (HOME nije postavljen), pa ništa ne zapisujem.".into(), "bad")]);
        return;
    };
    if ui.headset_busy.replace(true) {
        // Another request is running: send this right after it.
        QUEUE.with(|q| q.borrow_mut().extend(changes));
        return;
    }
    if noted(|| format!("{changes:?}")) {
        ui.headset_busy.set(false);
        return;
    }
    update_busy(ui);
    let u = ui.clone();
    let sent = changes.clone();
    let waited = WAITED.with(|w| w.get());
    SENDING.with(|s| *s.borrow_mut() = changes.clone());
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || {
            let mut outs = Vec::new();
            let mut h = match g733::open_real() {
                Ok(h) => h,
                Err(e) => {
                    return (outs, Some(e));
                }
            };
            for c in &changes {
                let o = g733::apply(&mut h, &dir, c);
                // One change that failed does not hold the others back, unless the headset is gone.
                let stop = o.offline;
                outs.push(o);
                if stop {
                    break;
                }
            }
            (outs, None)
        })
        .await;
        match res {
            Ok((outs, None)) => {
                update_state(&u, &outs);
                lights_written(&u, &sent, &outs);
                show_outcomes(&u, &outs, false, waited);
            }
            Ok((_, Some(e))) => {
                let out = Outcome {
                    error: Some(format!("{} Ništa nije zapisano.", e.text())),
                    offline: matches!(e, ReadError::Offline(_)),
                    ..Default::default()
                };
                show_outcomes(&u, &[out], false, waited);
                *u.g733.borrow_mut() = Some(Err(e));
            }
            Err(_) => set_result(&u, &[("Zapisivanje je neočekivano prekinuto.".into(), "bad")]),
        }
        finish(&u, true);
    });
}

fn update_state(ui: &Rc<Ui>, outs: &[Outcome]) {
    if let Some(s) = outs.iter().rev().find_map(|o| o.state.clone()) {
        *ui.g733.borrow_mut() = Some(Ok(s));
    } else if outs.iter().any(|o| o.offline) {
        *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    }
}

pub fn on_restore(ui: &Rc<Ui>) {
    if demo_refused(ui) {
        return;
    }
    let Some(dir) = ui.backup_dir.clone() else { return };
    let saved = match g733::load_first_copy(&dir) {
        Ok(Some(b)) => b.state,
        Ok(None) => {
            set_result(ui, &[("Još nema prve kopije".into(), "dim")]);
            return;
        }
        Err(e) => {
            set_result(ui, &[(e, "bad")]);
            return;
        }
    };
    let Some(Ok(cur)) = ui.g733.borrow().clone() else { return };
    let sheet = confirm::headset_restore_sheet(&cur, &saved);
    if sheet.rows().next().is_none() && sheet.notes.is_empty() {
        set_result(ui, &[("Slušalice već imaju postavke iz prve kopije.".into(), "dim")]);
        return;
    }
    let lights_back = saved.lights.iter().any(|(z, l)| cur.light(*z).is_none_or(|c| !c.same_as(l)));
    let copy = saved.as_changes();
    let u = ui.clone();
    confirm_view::show(&ui.window, &sheet, move || restore(&u, Restore { dir: dir.clone(), lights_back, copy: copy.clone() }));
}

/// Writes the first copy back (after "Vrati").
pub fn restore(ui: &Rc<Ui>, what: Restore) {
    if ui.headset_busy.replace(true) {
        // The first copy replaces everything, so changes that waited before it are not sent.
        QUEUE.with(|q| q.borrow_mut().clear());
        RESTORE.with(|r| *r.borrow_mut() = Some(what));
        return;
    }
    if noted(|| "vraćanje".into()) {
        ui.headset_busy.set(false);
        return;
    }
    let Restore { dir, lights_back, copy } = what;
    SENDING.with(|s| *s.borrow_mut() = copy);
    update_busy(ui);
    let u = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || match g733::open_real() {
            Ok(mut h) => g733::restore(&mut h, &dir),
            Err(e) => Outcome { error: Some(format!("{} Ništa nije vraćeno.", e.text())), ..Default::default() },
        })
        .await;
        match res {
            Ok(o) => {
                // Also when it stopped half-way: part of the lighting may be back.
                if lights_back && !o.done.is_empty() {
                    // Restored lighting is temporary until stored.
                    LIGHT_UNSAVED.with(|l| l.set(true));
                }
                let outs = vec![o];
                update_state(&u, &outs);
                show_outcomes(&u, &outs, true, false);
            }
            Err(_) => set_result(&u, &[("Vraćanje je neočekivano prekinuto.".into(), "bad")]),
        }
        finish(&u, true);
    });
}
