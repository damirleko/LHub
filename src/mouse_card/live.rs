//! What the mouse says: reading it (ratbagd for the settings, HID++ for the profile and level in
//! use), taking a fresh read into the page, and switching the mouse at once.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use lhub::edit;
use lhub::labels;
use lhub::mouse::{self, MouseStatus, SystemBus};
use lhub::onboard::{self, Live, LiveMouse};

use crate::Ui;

use super::dpi::relock_all;
use super::write::{set_result, update_actions};
use super::{refresh, render_mouse};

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
    static POLL_TICKS: Cell<u32> = const { Cell::new(0) };
}

pub fn read_mouse_now() -> MouseStatus {
    match SystemBus::connect() {
        Ok(bus) => mouse::read_mouse(&bus),
        Err(e) => MouseStatus::unavailable(e),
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

pub(super) fn take_status(ui: &Rc<Ui>, status: MouseStatus, render: bool, error: Option<&str>) {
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
                    lines.push(("Promjene su odbačene, miš se promijenio.", "warn"));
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
pub(super) fn holds_unwritten(ui: &Ui) -> bool {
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
    if !tick.is_multiple_of(5) || ui.busy.get() || ui.polling.get() || editing(ui) {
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

/// Switches the mouse at once (fn 3 or fn 12, no Primijeni, no Commit), then shows what the mouse
/// reports. Never in demo mode.
pub(super) fn switch_job(ui: &Rc<Ui>, f: impl FnOnce(&mut dyn LiveMouse) -> Result<Live, String> + Send + 'static) {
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
