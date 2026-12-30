//! What the confirmation window shows, as plain data (so it can be tested without GTK).
//!
//! One `Row` (a tile) per change that is written: icons and a short tag, the old and the new value
//! (a number, a colour circle, an icon or short text), the full sentence for screen readers and,
//! under a change that cannot be undone, an orange warning. Rows are grouped by profile; every
//! group has the profile's circle in its current lighting.

use crate::art::{self, Look};
use crate::edit::{self, WriteOp};
use crate::g733::{self, G733State, Light};
use crate::labels;
use crate::levels;
use crate::mouse::{LedMode, Mouse};

/// One side of a change.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    /// DPI, report rate, sidetone… (shown as a number).
    Num(String),
    /// A colour circle (its code in the tooltip).
    Look(Look),
    /// An icon from izgled/ikone (an action, an effect, on/off).
    Icon(&'static str),
    /// Short text (a key, a percentage, a time).
    Text(String),
    /// A small equalizer: one column per band (dB), numbers in the tooltip.
    Eq(Vec<i8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Icon in the tile's corner (empty = none, the tag says it all).
    pub icon: &'static str,
    /// What else the change is about, next to the first icon (effect, brightness, speed).
    pub kind: Option<&'static str>,
    /// Short text next to the icons: "R4", "G6", a headset zone.
    pub tag: String,
    /// Full name (tooltip of the tile).
    pub name: String,
    pub old: Val,
    pub new: Val,
    /// Tooltips of the two values (e.g. the colour code).
    pub old_tip: String,
    pub new_tip: String,
    /// Accessible name: "Logo: iz #FFDC00 u #E01B24".
    pub sentence: String,
    /// "Nema povratka na 2950"
    pub warn: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The profile (mouse) or `None` (headset).
    pub profile: Option<u32>,
    /// The profile circle in its current lighting.
    pub looks: Vec<Look>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Device {
    Mouse,
    Headset,
}

impl Device {
    pub fn icon(self) -> &'static str {
        match self {
            Device::Mouse => "mouse",
            Device::Headset => "head",
        }
    }
}

/// The profile the mouse uses, as shown in the window's top corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    /// Its number (counted from 0) and lighting; `None` = the mouse could not be read.
    pub profile: Option<(u32, Vec<Look>)>,
    /// Something is written to a profile the mouse does not use (or that is not known).
    pub other: bool,
}

/// The whole confirmation.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub device: Device,
    /// "Vrati prvu kopiju" (button "Vrati" with the hist icon) instead of "Zapiši".
    pub restoring: bool,
    /// "Miš koristi profil 4, a ovo se zapisuje u profil 1." (tooltip of the mark below).
    pub warning: Option<String>,
    /// The profile the mouse uses (mouse only).
    pub used: Option<Used>,
    pub groups: Vec<Group>,
    /// Restore: values that cannot come back (which, and what stays).
    pub notes: Vec<String>,
}

impl Sheet {
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.groups.iter().flat_map(|g| g.rows.iter())
    }
    pub fn sentences(&self) -> Vec<String> {
        self.rows().map(|r| r.sentence.clone()).collect()
    }
}

/// Under a change that cannot be undone.
pub fn lost_short(value: &str) -> String {
    format!("Nema povratka na {value}")
}

fn led_icon(i: u32) -> &'static str {
    match i {
        art::MOUSE_LOGO_LED => "logo",
        art::MOUSE_DASHES_LED => "crtice",
        _ => "sun",
    }
}

pub fn mode_icon(m: LedMode) -> &'static str {
    match m {
        LedMode::Off => "off",
        LedMode::On => "sun",
        LedMode::Breathing => "wave",
        LedMode::Cycle => "cyc",
        LedMode::Unknown(_) => "sun",
    }
}

/// Brightness 0…255 as a percentage.
pub fn percent(b: u32) -> String {
    format!("{}%", (b.min(255) * 100 + 127) / 255)
}

fn seconds(ms: u32) -> String {
    let s = format!("{:.1}", ms as f64 / 1000.0).replace('.', ",");
    format!("{s} s")
}

fn on_off(on: bool) -> (&'static str, &'static str) {
    if on {
        ("check", "uključeno")
    } else {
        ("off", "isključeno")
    }
}

/// How an action is named in the confirmation: a keyboard shortcut as "Ctrl+Shift+T" (not as
/// the macro it is sent as); real macros and everything else as in the rest of the app.
pub fn action_text(m: &crate::mouse::Mapping) -> String {
    match m {
        crate::mouse::Mapping::Macro(ev) if crate::keys::combo_of(ev).is_some() => art::action_short(m),
        _ => labels::mapping_text(m),
    }
}

fn action(m: &crate::mouse::Mapping) -> (Val, String) {
    let tip = action_text(m);
    match art::action_icon(m) {
        Some(i) => (Val::Icon(i), tip),
        None => (Val::Text(art::action_short(m)), tip),
    }
}

fn sentence(name: &str, old: &str, new: &str) -> String {
    format!("{name}: iz {old} u {new}")
}

/// The row of one write operation (`from` = the mouse now, `to` = after the write).
pub fn mouse_row(op: &WriteOp, from: &Mouse, to: &Mouse) -> Row {
    let pi = op.profile();
    let p = from.profiles.iter().find(|p| p.index == pi);
    let tp = to.profiles.iter().find(|p| p.index == pi);
    let res = |i: u32| p.and_then(|p| p.resolutions.iter().find(|r| r.index == i));
    let led = |i: u32| p.and_then(|p| p.leds.iter().find(|l| l.index == i));
    let q = || "?".to_string();
    let lost = |i: u32| res(i).filter(|r| !r.disabled && levels::is_special(r)).map(|r| lost_short(&r.dpi.label()));
    let num = |old: String, new: String, unit: &str, icon: &'static str, tag: String, name: String| Row {
        icon,
        kind: None,
        tag,
        sentence: sentence(&name, &format!("{old}{unit}"), &format!("{new}{unit}")),
        name,
        old_tip: format!("{old}{unit}"),
        new_tip: format!("{new}{unit}"),
        old: Val::Num(old),
        new: Val::Num(new),
        warn: None,
    };
    match op {
        WriteOp::ReportRate { hz, .. } => {
            let mut r = num(p.and_then(|p| p.report_rate).map(|v| v.to_string()).unwrap_or_else(q), hz.to_string(), " Hz", "bolt", String::new(), "Brzina".into());
            r.sentence = r.sentence.replacen("Brzina", "Brzina javljanja", 1);
            r
        }
        WriteOp::ResolutionDpi { res: i, dpi, .. } => {
            let mut r = num(res(*i).map(|r| r.dpi.label()).unwrap_or_else(q), dpi.label(), " DPI", "gauge", format!("R{}", i + 1), format!("Razina {}", i + 1));
            r.warn = lost(*i);
            if let Some(w) = &r.warn {
                r.sentence = format!("{}. {w}", r.sentence);
            }
            r
        }
        WriteOp::ResolutionEnabled { res: i, enabled, .. } => {
            let (oi, ot) = on_off(!enabled);
            let (ni, nt) = on_off(*enabled);
            let name = format!("Razina {}", i + 1);
            let warn = if *enabled { None } else { lost(*i) };
            let mut s = sentence(&name, ot, nt);
            if let Some(w) = &warn {
                s = format!("{s}. {w}");
            }
            Row { icon: "gauge", kind: None, tag: format!("R{}", i + 1), name, old: Val::Icon(oi), new: Val::Icon(ni), old_tip: ot.into(), new_tip: nt.into(), sentence: s, warn }
        }
        WriteOp::ResolutionDefault { res: i, .. } | WriteOp::ResolutionActive { res: i, .. } => {
            let default = matches!(op, WriteOp::ResolutionDefault { .. });
            let old = p.and_then(|p| p.resolutions.iter().find(|r| if default { r.default } else { r.active }));
            let new_dpi = tp.and_then(|p| p.resolutions.iter().find(|r| r.index == *i)).map(|r| r.dpi.label()).unwrap_or_else(q);
            let old_t = old.map(|r| format!("razina {} ({} DPI)", r.index + 1, r.dpi.label())).unwrap_or_else(q);
            let new_t = format!("razina {} ({new_dpi} DPI)", i + 1);
            let name = if default { "Zadana razina" } else { "Aktivna razina" };
            Row {
                icon: if default { "star" } else { "gauge" },
                kind: None,
                tag: String::new(),
                name: name.into(),
                old: Val::Num(old.map(|r| format!("R{}", r.index + 1)).unwrap_or_else(q)),
                new: Val::Num(format!("R{}", i + 1)),
                sentence: sentence(name, &old_t, &new_t),
                old_tip: old_t,
                new_tip: new_t,
                warn: None,
            }
        }
        WriteOp::ButtonMapping { button, mapping, .. } => {
            let old_m = p.and_then(|p| p.buttons.iter().find(|b| b.index == *button)).map(|b| b.mapping.clone());
            let (old, old_tip) = old_m.as_ref().map(action).unwrap_or((Val::Text(q()), q()));
            let (new, new_tip) = action(mapping);
            let name = art::mouse_button_short(*button);
            Row { icon: "", kind: None, tag: name.clone(), sentence: sentence(&name, &old_tip, &new_tip), name, old, new, old_tip, new_tip, warn: None }
        }
        WriteOp::LedMode { led: i, mode, .. } => {
            let name = format!("{} · efekt", labels::g502_led_name(*i));
            let old = led(*i).map(|l| l.mode);
            let old_tip = old.map(labels::led_mode_text).unwrap_or_else(q);
            let new_tip = labels::led_mode_text(*mode);
            Row {
                icon: led_icon(*i),
                kind: None,
                tag: String::new(),
                sentence: sentence(&format!("{}, efekt", labels::g502_led_name(*i)), &old_tip, &new_tip),
                name,
                old: Val::Icon(old.map(mode_icon).unwrap_or("off")),
                new: Val::Icon(mode_icon(*mode)),
                old_tip,
                new_tip,
                warn: None,
            }
        }
        WriteOp::LedColor { led: i, color, .. } => {
            let name = labels::g502_led_name(*i);
            let old = led(*i).map(|l| l.color);
            let old_tip = old.map(art::hex).unwrap_or_else(q);
            let new_tip = art::hex(*color);
            Row {
                icon: led_icon(*i),
                kind: None,
                tag: String::new(),
                sentence: sentence(&name, &old_tip, &new_tip),
                name,
                old: old.map(|c| Val::Look(Look::Color(c))).unwrap_or(Val::Text(q())),
                new: Val::Look(Look::Color(*color)),
                old_tip,
                new_tip,
                warn: None,
            }
        }
        WriteOp::LedBrightness { led: i, brightness, .. } => {
            let old = led(*i).map(|l| percent(l.brightness)).unwrap_or_else(q);
            let new = percent(*brightness);
            Row {
                icon: led_icon(*i),
                kind: Some("sun"),
                tag: String::new(),
                name: format!("{} · svjetlina", labels::g502_led_name(*i)),
                sentence: sentence(&format!("{}, svjetlina", labels::g502_led_name(*i)), &old, &new),
                old_tip: old.clone(),
                new_tip: new.clone(),
                old: Val::Text(old),
                new: Val::Text(new),
                warn: None,
            }
        }
        WriteOp::LedDuration { led: i, ms, .. } => {
            let old = led(*i).map(|l| seconds(l.duration_ms)).unwrap_or_else(q);
            let new = seconds(*ms);
            Row {
                icon: led_icon(*i),
                kind: Some("timer"),
                tag: String::new(),
                name: format!("{} · trajanje", labels::g502_led_name(*i)),
                sentence: sentence(&format!("{}, trajanje", labels::g502_led_name(*i)), &old, &new),
                old_tip: old.clone(),
                new_tip: new.clone(),
                old: Val::Text(old),
                new: Val::Text(new),
                warn: None,
            }
        }
        WriteOp::ProfileActive { profile } => {
            let old = from.active_profile().map(|p| (p.index + 1).to_string()).unwrap_or_else(q);
            let new = (profile + 1).to_string();
            num(old, new, "", "user", String::new(), "Aktivni profil".into())
        }
    }
}

/// The sheet for writing `ops` (going from `from` to `to`): one group per profile, in the order
/// written, every operation one row. `used` = the profile the mouse uses (for the warning).
pub fn mouse_sheet(from: &Mouse, to: &Mouse, ops: &[WriteOp], used: Option<u32>, restoring: bool, notes: Vec<String>) -> Sheet {
    let written = edit::written_profiles(ops);
    let groups = written
        .iter()
        .map(|pi| Group {
            profile: Some(*pi),
            looks: from.profiles.iter().find(|p| p.index == *pi).map(art::profile_looks).unwrap_or_else(|| vec![Look::Off]),
            rows: ops.iter().filter(|o| o.profile() == *pi).map(|o| mouse_row(o, from, to)).collect(),
        })
        .collect();
    Sheet {
        device: Device::Mouse,
        restoring,
        warning: if restoring { None } else { labels::write_target_note(&written, used) },
        used: Some(Used {
            profile: used.map(|u| (u, from.profiles.iter().find(|p| p.index == u).map(art::profile_looks).unwrap_or_else(|| vec![Look::Off]))),
            other: written.iter().any(|p| Some(*p) != used),
        }),
        groups,
        notes,
    }
}

/// The confirmation for "Primijeni".
pub fn write_sheet(base: &Mouse, edited: &Mouse, used: Option<u32>) -> Sheet {
    mouse_sheet(base, edited, &edit::diff(base, edited), used, false, Vec::new())
}

/// The confirmation for the mouse's "Vrati prvu kopiju" (what can come back, and what cannot).
pub fn mouse_restore_sheet(now: &Mouse, copy: &Mouse, used: Option<u32>) -> Sheet {
    let (ops, lost) = edit::restore_plan(now, copy);
    mouse_sheet(now, copy, &ops, used, true, lost)
}

/// Icon of a headset lighting effect (the same icons as the mouse's effects).
pub fn effect_icon(effect: u16) -> &'static str {
    known_effect_icon(effect).unwrap_or("sun")
}

/// The same, `None` for an effect without an icon.
pub fn known_effect_icon(effect: u16) -> Option<&'static str> {
    Some(match effect {
        g733::EFFECT_OFF => "off",
        g733::EFFECT_STATIC => "sun",
        g733::EFFECT_BREATHE => "wave",
        g733::EFFECT_CYCLE => "cyc",
        _ => return None,
    })
}

/// Rows for one headset zone whose lighting differs: the effect (icons), the colour (circles),
/// the brightness and the speed, each only when it differs and is sent.
pub fn light_rows(name: &str, now: &Light, copy: &Light) -> Vec<Row> {
    let mut rows = Vec::new();
    // No logo icon: the headset has no light in its logo.
    let icon = "sun";
    let tag = name.to_string();
    if now.effect != copy.effect {
        let (o, n) = (g733::effect_name(now.effect), g733::effect_name(copy.effect));
        rows.push(Row {
            icon,
            kind: None,
            tag: tag.clone(),
            name: format!("{name} · efekt"),
            sentence: sentence(&format!("{name}, efekt"), &o, &n),
            old: Val::Icon(effect_icon(now.effect)),
            new: Val::Icon(effect_icon(copy.effect)),
            old_tip: o,
            new_tip: n,
            warn: None,
        });
    }
    if copy.uses_color() && (!now.uses_color() || now.color() != copy.color()) {
        let old = if now.uses_color() { Look::Color(now.color()) } else { art::light_look(now) };
        let o = if now.uses_color() { art::hex(now.color()) } else { g733::effect_name(now.effect) };
        let n = art::hex(copy.color());
        rows.push(Row {
            icon,
            kind: None,
            tag: tag.clone(),
            name: name.to_string(),
            sentence: sentence(name, &o, &n),
            old: match old {
                Look::Off => Val::Icon("off"),
                look => Val::Look(look),
            },
            new: Val::Look(Look::Color(copy.color())),
            old_tip: o,
            new_tip: n,
            warn: None,
        });
    }
    if let Some(b) = copy.brightness() {
        if now.brightness() != Some(b) {
            let o = now.brightness().map(|v| format!("{v}%")).unwrap_or_else(|| "—".into());
            let n = format!("{b}%");
            rows.push(Row {
                icon,
                kind: None,
                tag: tag.clone(),
                name: format!("{name} · svjetlina"),
                sentence: sentence(&format!("{name}, svjetlina"), &o, &n),
                old: Val::Text(o.clone()),
                new: Val::Text(n.clone()),
                old_tip: o,
                new_tip: n,
                warn: None,
            });
        }
    }
    if copy.uses_brightness() && now.period_ms() != copy.period_ms() {
        let (o, n) = (seconds(now.period_ms() as u32), seconds(copy.period_ms() as u32));
        rows.push(Row {
            icon,
            kind: Some("timer"),
            tag: tag.clone(),
            name: format!("{name} · brzina"),
            sentence: sentence(&format!("{name}, brzina"), &o, &n),
            old: Val::Text(o.clone()),
            new: Val::Text(n.clone()),
            old_tip: o,
            new_tip: n,
            warn: None,
        });
    }
    if rows.is_empty() {
        // Something else in the effect's bytes differs: name the effect so nothing sent is missing.
        let (o, n) = (g733::light_text(now), g733::light_text(copy));
        rows.push(Row {
            icon,
            kind: None,
            tag,
            name: name.to_string(),
            sentence: sentence(name, &o, &n),
            old: Val::Icon(effect_icon(now.effect)),
            new: Val::Icon(effect_icon(copy.effect)),
            old_tip: o,
            new_tip: n,
            warn: None,
        });
    }
    rows
}

/// The headset's "Vrati prvu kopiju": every part that differs from the copy.
pub fn headset_restore_sheet(now: &G733State, copy: &G733State) -> Sheet {
    let mut rows = Vec::new();
    if let (Some(a), Some(b)) = (&now.eq, &copy.eq) {
        if a != b {
            let (o, n) = (g733::eq_text(a), g733::eq_text(b));
            rows.push(Row {
                icon: "flat",
                kind: None,
                tag: String::new(),
                name: "Ekvilizator".into(),
                sentence: sentence("Ekvilizator", &o, &n),
                old: Val::Eq(a.clone()),
                new: Val::Eq(b.clone()),
                old_tip: o,
                new_tip: n,
                warn: None,
            });
        }
    }
    if let (Some(a), Some(b)) = (now.sidetone, copy.sidetone) {
        if a != b {
            rows.push(Row {
                icon: "ear",
                kind: None,
                tag: String::new(),
                name: "Vlastiti glas".into(),
                sentence: sentence("Vlastiti glas", &a.to_string(), &b.to_string()),
                old: Val::Num(a.to_string()),
                new: Val::Num(b.to_string()),
                old_tip: a.to_string(),
                new_tip: b.to_string(),
                warn: None,
            });
        }
    }
    if let (Some(a), Some(b)) = (now.auto_off, copy.auto_off) {
        if a != b {
            let (o, n) = (g733::auto_off_text(a), g733::auto_off_text(b));
            rows.push(Row {
                icon: "timer",
                kind: None,
                tag: String::new(),
                name: "Gašenje".into(),
                sentence: sentence("Gašenje", &o, &n),
                old: Val::Text(o.clone()),
                new: Val::Text(n.clone()),
                old_tip: o,
                new_tip: n,
                warn: None,
            });
        }
    }
    for (z, l) in &copy.lights {
        let Some(c) = now.light(*z) else { continue };
        if c.same_as(l) {
            continue;
        }
        let name = now.zone(*z).map(g733::zone_name).unwrap_or_else(|| format!("Zona {}", z + 1));
        rows.extend(light_rows(&name, c, l));
    }
    // Sent too, although what they are now is not known.
    let mut unread: Vec<&str> = Vec::new();
    if now.eq.is_none() && copy.eq.is_some() {
        unread.push("Ekvilizator");
    }
    if now.sidetone.is_none() && copy.sidetone.is_some() {
        unread.push("Vlastiti glas");
    }
    if now.auto_off.is_none() && copy.auto_off.is_some() {
        unread.push("Gašenje");
    }
    if copy.lights.iter().any(|(z, _)| now.light(*z).is_none()) {
        unread.push("Rasvjeta");
    }
    let notes = unread.iter().map(|n| format!("{n}: možda se neće vratiti")).collect();
    Sheet {
        device: Device::Headset,
        restoring: true,
        warning: None,
        used: None,
        groups: vec![Group { profile: None, looks: Vec::new(), rows }],
        notes,
    }
}
