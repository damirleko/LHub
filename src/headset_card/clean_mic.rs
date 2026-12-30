use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use lhub::headset::SystemRunner;
use lhub::mic::{self, MicPaths, MicStatus};

use crate::svg::{self, set_tip};
use crate::view::{self, text_label};
use crate::Ui;

use super::messages::swap_error;
use super::slider::{on_release, set_value_quietly};
use super::tiles::tile_box;
#[cfg(not(test))]
use super::demo;
use super::{demo_refused, syncing, SYNCING};

// ---------------------------------------------------------------------------
// Čisti mikrofon
// ---------------------------------------------------------------------------

/// Widget name of the tile; it stays usable while the headset is off.
pub(super) const CLEAN_MIC: &str = "k-mic-clean";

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
        return (Err("HOME nije postavljen.".into()), MicStatus::off(false));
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

pub(super) struct Mic {
    /// None until the first read.
    status: Option<MicStatus>,
    /// The slider; written to the filter only while it is on.
    level: u8,
    pub(super) running: Option<MicOp>,
    /// The newest change asked for while another one (or a read) was running.
    pub(super) pending: Option<MicOp>,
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
    pub(super) static MIC: RefCell<Mic> = const { RefCell::new(Mic::new()) };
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
pub(super) fn clean_mic_tile(ui: &Rc<Ui>) -> gtk::Box {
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
