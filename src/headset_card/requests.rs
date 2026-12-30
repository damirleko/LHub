use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use lhub::confirm;
use lhub::g733::{self, Change, G733State, Outcome, ReadError};
use lhub::headset::{self as hc, Battery, HeadsetStatus, SystemRunner};

use crate::confirm_view;
use crate::Ui;

use super::clean_mic::{mic_run, MicOp, MIC};
use super::messages::{set_result, show_outcomes, ONLY_OFF};
use super::slider::DRAGGING;
#[cfg(test)]
use super::current;
use super::{demo, demo_refused, render, update_busy, update_save};

thread_local! {
    /// Changes made while another headset request was running; sent right after it.
    pub(super) static QUEUE: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    /// "Vrati" confirmed while another request was running; done right after it.
    pub(super) static RESTORE: RefCell<Option<Restore>> = const { RefCell::new(None) };
    /// Changes being written right now.
    pub(super) static SENDING: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    /// The run just started waited behind another one: its success must not take away the error
    /// of that one.
    static WAITED: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    static SENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The lighting was changed since it was last stored in the headset. The headset cannot
    /// tell what it has stored, so this follows the writes made from this window.
    pub(super) static LIGHT_UNSAVED: Cell<bool> = const { Cell::new(false) };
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
    /// Quiet checks started (tests count them).
    static POLLS: Cell<u32> = const { Cell::new(0) };
}

#[cfg(test)]
pub fn polls() -> u32 {
    POLLS.with(|p| p.get())
}

/// A quiet check may run: the headset page is open, the window can be seen, nothing is being
/// written or read, and no slider is held.
pub fn poll_allowed(ui: &Ui) -> bool {
    page_seen(ui) && !ui.headset_busy.get() && !DRAGGING.with(|d| d.get())
}

/// The headset page is open and the window can be seen.
pub(super) fn page_seen(ui: &Ui) -> bool {
    let page = ui.stack.visible_child_name().as_deref() == Some("slusalice");
    let seen = ui.window.is_visible()
        && ui.window.is_mapped()
        && ui
            .window
            .surface()
            .and_downcast::<gdk::Toplevel>()
            .is_none_or(|t| !t.state().intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED));
    page && seen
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

/// Reads the microphone and the headset (`read_now`) in the background, then shows them.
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

/// As after a successful lighting write (`persist` = stored with the disk button).
#[cfg(test)]
pub fn light_write_done(ui: &Rc<Ui>, persist: bool) {
    let Some(s) = current(ui) else { return };
    let Some((zone, light)) = s.lights.first().cloned() else { return };
    lights_written(ui, &[Change::Light { zone, light, persist }], &[Outcome::default()]);
}

// ---------------------------------------------------------------------------
// Writing and restoring
// ---------------------------------------------------------------------------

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
