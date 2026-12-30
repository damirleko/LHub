use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;

use lhub::art;
use lhub::confirm;
use lhub::g733::{self, Change, G733State, Light, EFFECT_BREATHE, EFFECT_CYCLE, EFFECT_OFF, EFFECT_STATIC};

use crate::svg::{self, set_tip};
use crate::view::{self, set_class};
use crate::Ui;

use super::requests::run;
use super::slider::{on_release, set_value_quietly};
use super::{current, Updater};

const AUTO_OFF_CHOICES: [u8; 5] = [5, 15, 30, 60, 0];
const EFFECT_ORDER: [u16; 4] = [EFFECT_OFF, EFFECT_STATIC, EFFECT_BREATHE, EFFECT_CYCLE];

thread_local! {
    /// Last light seen for (zone, effect) and last colour of a zone, so that switching an effect
    /// off and on brings back what it had.
    static SEEN_LIGHTS: RefCell<HashMap<(u8, u16), Light>> = RefCell::new(HashMap::new());
    static SEEN_COLORS: RefCell<HashMap<u8, (u8, u8, u8)>> = RefCell::new(HashMap::new());
    /// Colour shown by each zone's colour circle (tests).
    pub(super) static PICKERS: RefCell<Vec<(u8, view::CircleState)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn remember_light(zone: u8, l: &Light) {
    SEEN_LIGHTS.with(|m| m.borrow_mut().insert((zone, l.effect), l.clone()));
    if l.uses_color() {
        SEEN_COLORS.with(|m| m.borrow_mut().insert(zone, l.color()));
    }
}

/// `l` with another effect: colour and brightness from `l` where it has them, the rest as this
/// effect last had it on this zone.
fn switch_effect(zone: u8, l: &Light, effect: u16) -> Light {
    remember_light(zone, l);
    let mut n = match SEEN_LIGHTS.with(|m| m.borrow().get(&(zone, effect)).cloned()) {
        Some(seen) => match l.brightness().filter(|b| *b > 0) {
            Some(b) => seen.with_brightness(b),
            None => seen,
        },
        None => l.with_effect(effect),
    };
    if let Some(c) = SEEN_COLORS.with(|m| m.borrow().get(&zone).copied()) {
        n = n.with_color(c);
    }
    n
}

fn current_light(ui: &Ui, zone: u8) -> Option<Light> {
    current(ui).and_then(|s| s.light(zone).cloned())
}

pub(super) fn sorted_zones(s: &G733State) -> Vec<g733::Zone> {
    // The upper LEDs first, then the lower ones (as in the picture).
    let mut zones = s.zones.clone();
    zones.sort_by_key(g733::zone_place);
    zones
}

pub(super) fn auto_off_choices(cur: u8) -> Vec<u8> {
    let mut choices: Vec<u8> = AUTO_OFF_CHOICES.to_vec();
    if !choices.contains(&cur) {
        choices.insert(0, cur);
    }
    choices
}

pub(super) fn effect_options(z: &g733::Zone, cur: u16) -> Vec<u16> {
    let mut options: Vec<u16> = EFFECT_ORDER.iter().copied().filter(|e| z.supports(*e)).collect();
    if !options.contains(&cur) {
        options.insert(0, cur);
    }
    options
}

/// Sends `changes` unless the headset already has them.
pub(super) fn run_if(ui: &Rc<Ui>, differs: bool, changes: Vec<Change>) {
    if differs {
        run(ui, changes);
    }
}

pub(super) fn tile_box() -> gtk::Box {
    let t = gtk::Box::new(gtk::Orientation::Vertical, 6);
    t.add_css_class("card");
    t.add_css_class("hstile");
    t
}

/// Upper or lower LEDs: colour circle, the four effects, and brightness for breathing/cycling.
pub(super) fn light_tile(ui: &Rc<Ui>, s: &G733State, z: &g733::Zone, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let light = s.light(z.index).cloned()?;
    let zi = z.index;
    let name = g733::zone_name(z);
    let t = tile_box();
    t.set_widget_name(&format!("hs-zone-{zi}"));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let u = ui.clone();
    let cb = view::ColorCircle::new(34, "Boja rasvjete slušalica", move |col| {
        let Some(l) = current_light(&u, zi) else { return };
        run_if(&u, l.color() != col, vec![Change::Light { zone: zi, light: l.with_color(col), persist: false }]);
    });
    view::key(&cb.button, &format!("hs-picker-{zi}"));
    PICKERS.with(|p| p.borrow_mut().push((zi, cb.rgb_handle())));
    row.append(&cb.button);
    let options = effect_options(z, light.effect);
    let mut buttons: Vec<(u16, gtk::Button)> = Vec::new();
    for e in &options {
        let e = *e;
        let tip = format!("{name}: {}", g733::effect_name(e));
        let b = match confirm::known_effect_icon(e) {
            Some(i) => svg::icon_button(i, 22, &tip),
            None => {
                let b = gtk::Button::with_label(&g733::effect_name(e));
                b.add_css_class("chip");
                set_tip(&b, &tip);
                b
            }
        };
        view::key(&b, &format!("hs-effect-{zi}-{e}"));
        let u = ui.clone();
        b.connect_clicked(move |_| {
            let Some(l) = current_light(&u, zi) else { return };
            run_if(&u, l.effect != e, vec![Change::Light { zone: zi, light: switch_effect(zi, &l, e), persist: false }]);
        });
        row.append(&b);
        buttons.push((e, b));
    }
    t.append(&row);

    // Brightness: always built, shown only for effects that use it.
    let br = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    br.append(&svg::icon("sun", 16));
    let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
    view::key(&sc, &format!("hs-bright-{zi}"));
    sc.set_draw_value(false);
    sc.set_hexpand(true);
    set_tip(&sc, &format!("{name}: svjetlina"));
    let val = gtk::Label::new(None);
    val.add_css_class("dim");
    val.set_width_chars(4);
    val.set_xalign(1.0);
    let v2 = val.clone();
    sc.connect_value_changed(move |s| v2.set_text(&format!("{}%", s.value().round() as u8)));
    let u = ui.clone();
    on_release(&sc, move |v| {
        let v = v.round() as u8;
        let Some(l) = current_light(&u, zi) else { return };
        run_if(&u, l.brightness() != Some(v), vec![Change::Light { zone: zi, light: l.with_brightness(v), persist: false }]);
    });
    br.append(&sc);
    br.append(&val);
    t.append(&br);

    let show = move |l: &Light| {
        let cur = l.color();
        cb.set(art::light_look(l), cur);
        cb.button.set_sensitive(l.uses_color());
        set_tip(
            &cb.button,
            &if l.uses_color() && cur == (0, 0, 0) {
                format!("{name}: crna (ugašeno)")
            } else {
                format!("{name}: boja {}", art::hex(cur))
            },
        );
        for (e, b) in &buttons {
            set_class(b, "on", l.effect == *e);
        }
        br.set_visible(l.brightness().is_some());
        let b = l.brightness().unwrap_or(0) as f64;
        set_value_quietly(&sc, b);
        val.set_text(&format!("{}%", sc.value().round() as u8));
    };
    show(&light);
    up.push(Box::new(move |_, s| {
        if let Some(l) = s.light(zi) {
            show(l);
        }
    }));
    Some(t)
}

/// Auto power-off: 5, 15, 30, 60 min or ∞ (never).
pub(super) fn timer_tile(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let cur = s.auto_off?;
    let t = tile_box();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let ic = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    ic.append(&svg::icon("timer", 22));
    set_tip(&ic, "Gašenje nakon mirovanja");
    ic.set_margin_end(4);
    row.append(&ic);
    let mut chips: Vec<(gtk::Button, u8)> = Vec::new();
    // Equal widths, each label centred (∞ too), so nothing touches the tile's edge.
    let cbox = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    cbox.set_homogeneous(true);
    cbox.set_hexpand(true);
    for m in auto_off_choices(cur) {
        let label = if m == 0 { "∞".to_string() } else { m.to_string() };
        let b = gtk::Button::with_label(&label);
        b.add_css_class("chip");
        b.add_css_class("tchip");
        b.set_hexpand(true);
        set_tip(&b, &if m == 0 { "Gašenje: nikad (∞)".to_string() } else { format!("Gašenje nakon {m} min") });
        set_class(&b, "on", m == cur);
        view::key(&b, &format!("autooff-{m}"));
        let u = ui.clone();
        b.connect_clicked(move |_| {
            let now = current(&u).and_then(|s| s.auto_off);
            run_if(&u, now != Some(m), vec![Change::AutoOff(m)]);
        });
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.5);
            l.set_halign(gtk::Align::Center);
        }
        cbox.append(&b);
        chips.push((b, m));
    }
    row.append(&cbox);
    t.append(&row);
    up.push(Box::new(move |_, s| {
        for (b, m) in &chips {
            set_class(b, "on", s.auto_off == Some(*m));
        }
    }));
    Some(t)
}

/// Sidetone 0–100 at the microphone.
pub(super) fn mic_tile(ui: &Rc<Ui>, s: &G733State, up: &mut Vec<Updater>) -> Option<gtk::Box> {
    let v = s.sidetone?;
    let t = tile_box();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&svg::icon("ear", 22));
    let sc = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, g733::SIDETONE_MAX as f64, 1.0);
    view::key(&sc, "sidetone");
    set_tip(&sc, "Vlastiti glas (0 je isključeno)");
    sc.set_value(v as f64);
    sc.set_draw_value(false);
    sc.set_hexpand(true);
    sc.set_increments(1.0, 10.0);
    let val = gtk::Label::new(Some(&v.to_string()));
    val.add_css_class("num");
    val.set_width_chars(3);
    val.set_xalign(1.0);
    let v2 = val.clone();
    sc.connect_value_changed(move |s| v2.set_text(&format!("{}", s.value().round() as u8)));
    let u = ui.clone();
    on_release(&sc, move |v| {
        let v = v.round().clamp(0.0, 100.0) as u8;
        let now = current(&u).and_then(|s| s.sidetone);
        run_if(&u, now != Some(v), vec![Change::Sidetone(v)]);
    });
    row.append(&sc);
    row.append(&val);
    t.append(&row);
    up.push(Box::new(move |_, s| {
        if let Some(v) = s.sidetone {
            set_value_quietly(&sc, v as f64);
        }
    }));
    Some(t)
}

/// The colour a zone's colour circle shows.
#[cfg(test)]
pub fn picker_color(zone: u8) -> Option<(u8, u8, u8)> {
    PICKERS.with(|p| p.borrow().iter().find(|(z, _)| *z == zone).map(|(_, s)| s.borrow().1))
}
