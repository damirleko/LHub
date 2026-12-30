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
fn lost_short(value: &str) -> String {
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
fn percent(b: u32) -> String {
    format!("{}%", (b.min(255) * 100 + 127) / 255)
}

fn seconds(ms: u32) -> String {
    let s = format!("{:.1}", ms as f64 / 1000.0).replace('.', ",");
    format!("{s} s")
}

fn on_off(on: bool) -> Side {
    let (icon, tip) = if on { ("check", "uključeno") } else { ("off", "isključeno") };
    (Val::Icon(icon), tip.into())
}

/// How an action is named in the confirmation: a keyboard shortcut as "Ctrl+Shift+T" (not as
/// the macro it is sent as); real macros and everything else as in the rest of the app.
pub fn action_text(m: &crate::mouse::Mapping) -> String {
    match m {
        crate::mouse::Mapping::Macro(ev) if crate::keys::combo_of(ev).is_some() => art::action_short(m),
        _ => labels::mapping_text(m),
    }
}

fn action(m: &crate::mouse::Mapping) -> Side {
    let tip = action_text(m);
    match art::action_icon(m) {
        Some(i) => (Val::Icon(i), tip),
        None => (Val::Text(art::action_short(m)), tip),
    }
}

fn sentence(name: &str, old: &str, new: &str) -> String {
    format!("{name}: iz {old} u {new}")
}

/// One side of a change with its tooltip.
type Side = (Val, String);

fn text(t: String) -> Side {
    (Val::Text(t.clone()), t)
}

/// A number, with its unit only in the tooltip.
fn number(n: String, unit: &str) -> Side {
    let tip = format!("{n}{unit}");
    (Val::Num(n), tip)
}

fn led_effect(m: LedMode) -> Side {
    (Val::Icon(mode_icon(m)), labels::led_mode_text(m))
}

impl Row {
    /// "Logo · efekt" is read out as "Logo, efekt".
    fn new(icon: &'static str, tag: impl Into<String>, name: impl Into<String>, old: Side, new: Side) -> Row {
        let name = name.into();
        let sentence = sentence(&name.replace(" · ", ", "), &old.1, &new.1);
        Row { icon, kind: None, tag: tag.into(), name, old: old.0, new: new.0, old_tip: old.1, new_tip: new.1, sentence, warn: None }
    }

    fn kind(self, kind: &'static str) -> Row {
        Row { kind: Some(kind), ..self }
    }

    fn warn(mut self, warn: Option<String>) -> Row {
        if let Some(w) = &warn {
            self.sentence = format!("{}. {w}", self.sentence);
        }
        Row { warn, ..self }
    }
}

/// The row of one write operation (`from` = the mouse now, `to` = after the write).
fn mouse_row(op: &WriteOp, from: &Mouse, to: &Mouse) -> Row {
    let p = from.profile(op.profile());
    let level = |i: u32| p.and_then(|p| p.level(i));
    let led = |i: u32| p.and_then(|p| p.led(i));
    let q = || "?".to_string();
    let lost = |i: u32| level(i).filter(|r| !r.disabled && levels::is_special(r)).map(|r| lost_short(&r.dpi.label()));
    match op {
        WriteOp::ReportRate { hz, .. } => {
            let old = p.and_then(|p| p.report_rate).map(|v| v.to_string()).unwrap_or_else(q);
            let (old, new) = (number(old, " Hz"), number(hz.to_string(), " Hz"));
            let sentence = sentence("Brzina javljanja", &old.1, &new.1);
            Row { sentence, ..Row::new("bolt", "", "Brzina", old, new) }
        }
        WriteOp::ResolutionDpi { res, dpi, .. } => {
            let old = level(*res).map(|r| r.dpi.label()).unwrap_or_else(q);
            Row::new("gauge", format!("R{}", res + 1), format!("Razina {}", res + 1), number(old, " DPI"), number(dpi.label(), " DPI"))
                .warn(lost(*res))
        }
        WriteOp::ResolutionEnabled { res, enabled, .. } => {
            let warn = if *enabled { None } else { lost(*res) };
            Row::new("gauge", format!("R{}", res + 1), format!("Razina {}", res + 1), on_off(!enabled), on_off(*enabled)).warn(warn)
        }
        WriteOp::ResolutionDefault { res, .. } | WriteOp::ResolutionActive { res, .. } => {
            let default = matches!(op, WriteOp::ResolutionDefault { .. });
            let old = p.and_then(|p| p.resolutions.iter().find(|r| if default { r.default } else { r.active }));
            let new_dpi = to.profile(op.profile()).and_then(|p| p.level(*res)).map(|r| r.dpi.label()).unwrap_or_else(q);
            let side = |i: u32, dpi: String| (Val::Num(format!("R{}", i + 1)), format!("razina {} ({dpi} DPI)", i + 1));
            let old = old.map(|r| side(r.index, r.dpi.label())).unwrap_or_else(|| number(q(), ""));
            let (icon, name) = if default { ("star", "Zadana razina") } else { ("gauge", "Aktivna razina") };
            Row::new(icon, "", name, old, side(*res, new_dpi))
        }
        WriteOp::ButtonMapping { button, mapping, .. } => {
            let old = p.and_then(|p| p.button(*button)).map(|b| action(&b.mapping)).unwrap_or_else(|| text(q()));
            let name = art::mouse_button_short(*button);
            Row::new("", name.clone(), name, old, action(mapping))
        }
        WriteOp::LedMode { led: i, mode, .. } => {
            let old = led(*i).map(|l| led_effect(l.mode)).unwrap_or_else(|| (Val::Icon("off"), q()));
            Row::new(led_icon(*i), "", format!("{} · efekt", labels::g502_led_name(*i)), old, led_effect(*mode))
        }
        WriteOp::LedColor { led: i, color, .. } => {
            let side = |c| (Val::Look(Look::Color(c)), art::hex(c));
            let old = led(*i).map(|l| side(l.color)).unwrap_or_else(|| text(q()));
            Row::new(led_icon(*i), "", labels::g502_led_name(*i), old, side(*color))
        }
        WriteOp::LedBrightness { led: i, brightness, .. } => {
            let old = led(*i).map(|l| percent(l.brightness)).unwrap_or_else(q);
            Row::new(led_icon(*i), "", format!("{} · svjetlina", labels::g502_led_name(*i)), text(old), text(percent(*brightness)))
                .kind("sun")
        }
        WriteOp::LedDuration { led: i, ms, .. } => {
            let old = led(*i).map(|l| seconds(l.duration_ms)).unwrap_or_else(q);
            Row::new(led_icon(*i), "", format!("{} · trajanje", labels::g502_led_name(*i)), text(old), text(seconds(*ms))).kind("timer")
        }
        WriteOp::ProfileActive { profile } => {
            let old = from.active_profile().map(|p| (p.index + 1).to_string()).unwrap_or_else(q);
            Row::new("user", "", "Aktivni profil", number(old, ""), number((profile + 1).to_string(), ""))
        }
    }
}

/// The sheet for writing `ops` (going from `from` to `to`): one group per profile, in the order
/// written, every operation one row. `used` = the profile the mouse uses (for the warning).
fn mouse_sheet(from: &Mouse, to: &Mouse, ops: &[WriteOp], used: Option<u32>, restoring: bool, notes: Vec<String>) -> Sheet {
    let written = edit::written_profiles(ops);
    let groups = written
        .iter()
        .map(|pi| Group {
            profile: Some(*pi),
            looks: from.profile(*pi).map(art::profile_looks).unwrap_or_else(|| vec![Look::Off]),
            rows: ops.iter().filter(|o| o.profile() == *pi).map(|o| mouse_row(o, from, to)).collect(),
        })
        .collect();
    Sheet {
        device: Device::Mouse,
        restoring,
        warning: if restoring { None } else { labels::write_target_note(&written, used) },
        used: Some(Used {
            profile: used.map(|u| (u, from.profile(u).map(art::profile_looks).unwrap_or_else(|| vec![Look::Off]))),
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
fn light_rows(name: &str, now: &Light, copy: &Light) -> Vec<Row> {
    let mut rows = Vec::new();
    // No logo icon: the headset has no light in its logo.
    let row = |part: &str, old: Side, new: Side| Row::new("sun", name, format!("{name}{part}"), old, new);
    let effect = |l: &Light, tip: String| (Val::Icon(effect_icon(l.effect)), tip);
    if now.effect != copy.effect {
        rows.push(row(" · efekt", effect(now, g733::effect_name(now.effect)), effect(copy, g733::effect_name(copy.effect))));
    }
    if copy.uses_color() && (!now.uses_color() || now.color() != copy.color()) {
        let colour = |l: &Light| (Val::Look(Look::Color(l.color())), art::hex(l.color()));
        let old = if now.uses_color() {
            colour(now)
        } else {
            let val = match art::light_look(now) {
                Look::Off => Val::Icon("off"),
                look => Val::Look(look),
            };
            (val, g733::effect_name(now.effect))
        };
        rows.push(row("", old, colour(copy)));
    }
    if let Some(b) = copy.brightness() {
        if now.brightness() != Some(b) {
            let old = now.brightness().map(|v| format!("{v}%")).unwrap_or_else(|| "—".into());
            rows.push(row(" · svjetlina", text(old), text(format!("{b}%"))));
        }
    }
    if copy.uses_brightness() && now.period_ms() != copy.period_ms() {
        let period = |l: &Light| text(seconds(l.period_ms() as u32));
        rows.push(row(" · brzina", period(now), period(copy)).kind("timer"));
    }
    if rows.is_empty() {
        // Something else in the effect's bytes differs: name the effect so nothing sent is missing.
        rows.push(row("", effect(now, g733::light_text(now)), effect(copy, g733::light_text(copy))));
    }
    rows
}

/// The headset's "Vrati prvu kopiju": every part that differs from the copy.
pub fn headset_restore_sheet(now: &G733State, copy: &G733State) -> Sheet {
    let mut rows = Vec::new();
    if let (Some(a), Some(b)) = (&now.eq, &copy.eq) {
        if a != b {
            let side = |eq: &Vec<i8>| (Val::Eq(eq.clone()), g733::eq_text(eq));
            rows.push(Row::new("flat", "", "Ekvilizator", side(a), side(b)));
        }
    }
    if let (Some(a), Some(b)) = (now.sidetone, copy.sidetone) {
        if a != b {
            rows.push(Row::new("ear", "", "Vlastiti glas", number(a.to_string(), ""), number(b.to_string(), "")));
        }
    }
    if let (Some(a), Some(b)) = (now.auto_off, copy.auto_off) {
        if a != b {
            rows.push(Row::new("timer", "", "Gašenje", text(g733::auto_off_text(a)), text(g733::auto_off_text(b))));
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
