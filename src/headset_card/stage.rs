use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use lhub::art;

use crate::svg::{self, set_tip};
use crate::view::{self, set_class};
use crate::Ui;

use super::requests::page_seen;
use super::current;
#[cfg(not(test))]
use super::demo;

/// Tile widths around the drawing (px) and the drawing's smallest and largest scale.
const RIGHT_W: f64 = 240.0;
const MIC_W: f64 = 200.0;
const MIN_SCALE: f64 = 0.17;
const MAX_SCALE: f64 = 0.5;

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
    pub(super) muted: Cell<Option<bool>>,
    /// Puts `muted` on the drawing now on the page.
    pub(super) show: RefCell<Option<Rc<dyn Fn()>>>,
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

pub(super) fn update_mic_light(ui: &Ui) {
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
pub(super) fn mic_light_on_stage(ui: &Rc<Ui>, drawing: &Rc<svg::Drawing>, area: &gtk::DrawingArea, sign: &gtk::Box) {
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
        set_class(&sign, "muted", muted);
        set_class(&sign, "live", !muted);
        set_tip(&sign, if muted { "Mikrofon je ugašen" } else { "Mikrofon je uključen" });
    });
    show();
    *ui.mic_light.show.borrow_mut() = Some(show);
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
pub(super) fn build_stage(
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
        view::leader_style(cr);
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
        view::leader_dots(cr, &ends);
    });
    o
}
