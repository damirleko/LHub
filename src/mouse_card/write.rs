//! Writing: the check mark, the cross and "Vrati prvu kopiju", running the job in a worker thread
//! and showing how it ended.

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use lhub::backup;
use lhub::confirm::{self, Device};
use lhub::edit::{self, Outcome};
use lhub::labels;
use lhub::mouse::{MouseStatus, SystemBus};
use lhub::onboard::{self, LiveMouse};

use crate::confirm_view;
use crate::svg::{self, set_tip};
use crate::view;
use crate::Ui;

use super::dpi::relock_all;
use super::live::{holds_unwritten, read_live_now, read_mouse_now, switch_job, take_status, LiveState};
use super::refresh;

/// Connects the lasting buttons (once, when the window is built): "Prebaci miš na profil N",
/// the check mark and the cross.
pub fn wire(ui: &Rc<Ui>) {
    let u = Rc::downgrade(ui);
    ui.mouse.switch.connect_clicked(move |_| {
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
pub(super) fn set_result(ui: &Rc<Ui>, lines: &[(&str, &str)], offer_restore: bool) {
    let Some(close) = view::message_lines(&ui.result, lines) else { return };
    let btns = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if offer_restore && ui.first_copy_exists() {
        let b = gtk::Button::new();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.append(&svg::icon("hist", 18));
        inner.append(&gtk::Label::new(Some("Vrati")));
        b.set_child(Some(&inner));
        set_tip(&b, "Vrati prvu kopiju");
        view::key(&b, "result-restore");
        b.add_css_class("chip");
        b.add_css_class("on");
        let u = ui.clone();
        b.connect_clicked(move |_| on_restore(&u));
        btns.append(&b);
    }
    let u = ui.clone();
    close.connect_clicked(move |_| set_result(&u, &[], false));
    btns.append(&close);
    ui.result.append(&btns);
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

pub fn on_apply(ui: &Rc<Ui>) {
    let (Some(base), Some(edited)) = (ui.base.borrow().clone(), ui.edited.borrow().clone()) else { return };
    if holds_unwritten(ui) {
        info_dialog(ui, "warn", labels::UNWRITTEN, &[]);
        return;
    }
    let problems = edit::validate(&base, &edited);
    if !problems.is_empty() {
        info_dialog(ui, "warn", "Prvo ispravi:", &problems);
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
            info_dialog(ui, "dim", "Još nema prve kopije", &[]);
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
    let sheet = confirm::mouse_restore_sheet(&base, &saved.mouse, ui.live.borrow().live().map(|l| l.profile));
    if sheet.rows().next().is_none() {
        if sheet.notes.is_empty() {
            info_dialog(ui, "dim", "Već je kao u prvoj kopiji", &[]);
        } else {
            info_dialog(ui, "warn", "Ovo se ne može vratiti:", &sheet.notes);
        }
        return;
    }
    let u = ui.clone();
    confirm_view::show(&ui.window, &sheet, move || {
        let dir = dir.clone();
        run_job(&u, true, move |bus, live| edit::restore_first_copy(bus, live, &dir, edit::Timing::REAL));
    });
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
            "Bez promjena".into()
        };
        if out.first_copy_created {
            t = labels::sentence(&t);
            t.push_str(" Prva kopija spremljena.");
        }
        ui.mouse_toast.show(&t);
    }
    let mut lines: Vec<(String, &str)> = Vec::new();
    if let Some(e) = &out.error {
        lines.push((e.clone(), "bad"));
    }
    if !out.mismatches.is_empty() {
        lines.push(("Miš javlja drukčije:".into(), "bad"));
        for m in &out.mismatches {
            lines.push((format!("• {m}"), "bad"));
        }
    }
    // Each line says itself what did not come back.
    lines.extend(out.not_restored.iter().map(|n| (format!("• {n}"), "warn")));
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
        let mut all: Vec<(String, &str)> = vec![("Nije sve zapisano".into(), "bad")];
        all.extend(out.error.iter().map(|e| (e.clone(), "bad")));
        all.extend(out.mismatches.iter().map(|m| (format!("• {m}"), "bad")));
        let restore: Option<Rc<dyn Fn()>> = if unwritten {
            // Nothing can be brought back until ratbagd reads the mouse again.
            all.push((labels::UNWRITTEN.into(), "warn"));
            None
        } else if ui.first_copy_exists() {
            let u = ui.clone();
            Some(Rc::new(move || on_restore(&u)))
        } else {
            None
        };
        confirm_view::message(&ui.window, Device::Mouse, &all, restore);
    }
}
