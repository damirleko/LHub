use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use lhub::g733::Outcome;
use lhub::labels;

use crate::view;
use crate::Ui;

thread_local! {
    /// The lines of the message shown.
    static RESULT: RefCell<Vec<(String, &'static str)>> = const { RefCell::new(Vec::new()) };
    /// The error of the last save of "Moj": a write that succeeds does not take it away.
    pub(super) static MY_EQ_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The message shown says only that the headset was off and nothing was written: it goes by
    /// itself when the headset is back.
    pub(super) static ONLY_OFF: Cell<bool> = const { Cell::new(false) };
}

/// Takes a previous error away and adds the new one; other messages stay.
pub(super) fn swap_error(ui: &Rc<Ui>, old: Option<String>, new: Option<String>) {
    let mut lines = RESULT.with(|r| r.borrow().clone());
    let had = lines.len();
    lines.retain(|(t, _)| Some(t) != old.as_ref() && Some(t) != new.as_ref());
    if new.is_none() && lines.len() == had {
        return;
    }
    lines.extend(new.map(|t| (t, "bad")));
    set_result(ui, &lines);
}

pub(super) fn set_result(ui: &Rc<Ui>, lines: &[(String, &'static str)]) {
    ONLY_OFF.with(|o| o.set(false));
    RESULT.with(|r| *r.borrow_mut() = lines.to_vec());
    let Some(close) = view::message_lines(&ui.hs_result, lines) else { return };
    close.set_halign(gtk::Align::Start);
    let u = ui.clone();
    close.connect_clicked(move |_| {
        MY_EQ_ERROR.with(|m| m.take());
        set_result(&u, &[]);
    });
    ui.hs_result.append(&close);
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
