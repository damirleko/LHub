use std::cell::Cell;
#[cfg(test)]
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use super::syncing;

thread_local! {
    /// A slider of the headset page is held (no check may change values under the pointer).
    pub(super) static DRAGGING: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
pub fn set_dragging(on: bool) {
    DRAGGING.with(|d| d.set(on));
}

/// Calls `f(value)` once when the person lets go of the slider (mouse, touch or key).
pub(super) fn on_release(scale: &gtk::Scale, f: impl Fn(f64) + 'static) {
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

pub(super) fn set_value_quietly(sc: &gtk::Scale, v: f64) {
    // Nothing moves under the pointer; the write or the check after letting go shows the rest.
    if !DRAGGING.with(|d| d.get()) && (sc.value() - v).abs() > 0.01 {
        sc.set_value(v);
    }
}
