use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, gdk, glib};

use lhub::g733::{self, Change, G733State};

use crate::svg::{self, set_tip};
use crate::view::{self, set_class, text_label, BLUE, FONT};
use crate::Ui;

use super::messages::{swap_error, MY_EQ_ERROR};
use super::requests::run;
use super::slider::{on_release, set_value_quietly};
use super::tiles::run_if;
use super::{current, Updater};

const PRESET_ICONS: [&str; 4] = ["flat", "bass", "steps", "film"];

/// Equalizer presets (Ravno, Bas, Koraci, Film, Moj) and the disk button.
pub(super) fn presets_row(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> (gtk::Box, Option<gtk::Button>) {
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
                set_class(b, "on", matched == Some(i));
            }
            let mine = dir.as_ref().and_then(|d| g733::load_my_eq(d)).filter(|g| g.len() == gains.len());
            set_class(&my, "on", matched.is_none() && mine.as_ref() == Some(gains));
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

pub(super) fn eq_card(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> gtk::Box {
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
    set_class(sc, "nz", sc.value().round() != 0.0);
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
            cr.set_source_rgba(BLUE.0, BLUE.1, BLUE.2, alpha);
            cr.rectangle(g.x - 3.0, a, 6.0, b - a);
            let _ = cr.fill();
        }
        if h2.get() || sc.has_focus() {
            let t = format!("{} dB", g733::db_text(sc.value().round() as i8));
            cr.select_font_face(FONT, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
            cr.set_font_size(12.0);
            let w = cr.text_extents(&t).map(|e| e.x_advance()).unwrap_or(0.0);
            cr.move_to(g.x - w / 2.0, g.yv - half - 7.0);
            cr.set_source_rgb(BLUE.0, BLUE.1, BLUE.2);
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

/// Where 0 dB and the knob are, in `target` coordinates.
struct ZeroGeometry {
    pub y0: f64,
    pub yv: f64,
    pub x: f64,
    pub knob: f64,
}

fn zero_geometry(sc: &gtk::Scale, target: &gtk::Widget, min: f64, max: f64) -> Option<ZeroGeometry> {
    let trough = view::find(sc.upcast_ref(), &|w| w.css_name() == "trough")?;
    let slider = view::find(&trough, &|w| w.css_name() == "slider")?;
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
