//! The lighting row: the two zones, their effects, colour and brightness.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use gtk::prelude::*;

use lhub::art::{self, Look};
use lhub::confirm;
use lhub::edit;
use lhub::labels;
use lhub::mouse::{LedMode, Profile};

use crate::svg::{self, set_tip};
use crate::view::{self, fill_looks, set_class, text_label, WHITE};
use crate::Ui;

use super::{profile_mut, refresh, shown, syncing, with_edit};

thread_local! {
    /// The lighting zone picked with its circle, and whether its colour/brightness are open.
    pub(super) static LED: Cell<u32> = const { Cell::new(0) };
    static LED_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct LightCtl {
    zones: Vec<(u32, gtk::Button, gtk::DrawingArea)>,
    looks: Rc<RefCell<Vec<(u32, Look, bool)>>>,
    effects: Vec<(LedMode, gtk::Button)>,
    detail: gtk::Box,
    bright: gtk::Scale,
    bright_row: gtk::Box,
}

/// The two zone circles, the four effects of the picked zone, and its colour and brightness.
pub(super) fn build_light(ui: &Rc<Ui>, p: &Profile, wide: bool) -> (gtk::Box, Option<LightCtl>) {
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
    for mode in [LedMode::Off, LedMode::On, LedMode::Breathing, LedMode::Cycle] {
        let icon = confirm::mode_icon(mode);
        let b = svg::icon_button(icon, 22, &labels::led_mode_text(mode));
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

pub(super) fn fill_light(c: &LightCtl, p: &Profile, busy: bool) {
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
    for (mode, b) in &c.effects {
        set_class(b, "on", led.mode == *mode);
        let usable = led.modes.is_empty() || led.modes.contains(&mode.code());
        b.set_sensitive(usable && !busy);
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
