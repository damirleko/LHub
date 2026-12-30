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
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use lhub::art;
use lhub::g733::{self, G733State, ReadError};
use lhub::headset::{Battery, HeadsetStatus};

use crate::svg::{self, set_tip};
use crate::view::{self, clear, text_label};
use crate::Ui;

mod clean_mic;
mod eq;
mod messages;
mod requests;
mod slider;
mod stage;
mod tiles;

use clean_mic::{clean_mic_tile, CLEAN_MIC};
use eq::{eq_card, presets_row};
use requests::{LIGHT_UNSAVED, QUEUE, RESTORE, SENDING};
use slider::DRAGGING;
use stage::{build_stage, mic_light_on_stage, update_mic_light};
use tiles::{auto_off_choices, effect_options, light_tile, mic_tile, remember_light, sorted_zones, timer_tile, PICKERS};

#[cfg(test)]
pub use clean_mic::{forget_mic, mic_level, mic_run, MicOp};
#[cfg(test)]
pub use eq::set_band;
#[cfg(test)]
pub use messages::{show_outcomes, show_test_error, show_test_success};
#[cfg(test)]
pub use requests::{
    finish, hold_sending, light_write_done, lights_written, poll_allowed, poll_with, polls, restore, run, take_sent, Restore,
};
pub use requests::{on_restore, poll, reload, waiting, POLL_EVERY};
#[cfg(test)]
pub use slider::{is_dragging, set_dragging, slider_event};
#[cfg(test)]
pub use stage::Feed;
pub use stage::{watch_mic, MicLight};
#[cfg(test)]
pub use tiles::picker_color;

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

/// Battery number and colour class; `None` = nothing to show.
fn battery_text(ui: &Ui) -> Option<(String, String, &'static str)> {
    match ui.headset.borrow().as_ref() {
        Some(HeadsetStatus::Ready(h)) => match &h.battery {
            Battery::Level { percent, charging } => Some((
                percent.to_string(),
                format!("Baterija {percent}%{}", if *charging { ", puni se" } else { "" }),
                if *percent >= 40 {
                    "ok"
                } else if *percent >= 15 {
                    "low"
                } else {
                    "bad"
                },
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

fn shape(ui: &Ui, s: &G733State) -> String {
    let zones: Vec<String> =
        sorted_zones(s).iter().map(|z| format!("{}:{:?}", z.index, s.light(z.index).map(|l| effect_options(z, l.effect)))).collect();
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
    let first_copy = ui.backup_dir.as_ref().is_some_and(|d| g733::first_copy_path(d).exists());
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

fn render_cards(ui: &Rc<Ui>) {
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

// ---------------------------------------------------------------------------
// Test hooks
// ---------------------------------------------------------------------------

/// Is the disk button shown?
#[cfg(test)]
pub fn save_visible() -> bool {
    PARTS.with(|p| p.borrow().as_ref().and_then(|p| p.save.as_ref().map(|s| s.get_visible())).unwrap_or(false))
}

/// (drawing grey, battery shown)
#[cfg(test)]
pub fn look() -> (bool, bool) {
    PARTS.with(|p| p.borrow().as_ref().map(|p| (p.grey, p.battery.get_visible())).unwrap_or((false, false)))
}
