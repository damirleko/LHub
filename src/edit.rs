//! Step 2: changing the mouse.
//!
//! Changes are collected as an edited copy of the mouse. `diff` turns the difference into a list of
//! write operations; nothing reaches the mouse until `apply_changes` runs (the "Primijeni" button).
//! `apply_changes` saves the first backup before writing, writes, re-reads and compares.
//! `restore_first_copy` brings all profiles back from that first backup ("Vrati staro").
//!
//! Step 4e: the profile and DPI level the mouse uses are never a collected change. They come
//! from the mouse itself (`onboard`), switch at once (fn 3 / fn 12) and are protected around
//! every write: just before Commit ratbagd is told what the mouse really uses (SetActive), and
//! afterwards the mouse is read again and put back with fn 3, then fn 12, if it moved.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::backup;
use crate::labels;
use crate::mouse::{self, iface, Dpi, LedMode, MacroEvent, Mapping, Mouse, MouseStatus, PropValue, RatbagBus};
use crate::onboard::{self, Live, LiveMouse};

/// Marks the profile and level the mouse really uses (from `onboard`), replacing ratbagd's
/// `IsActive`. `None` (the mouse cannot be read directly) marks nothing as active.
pub fn with_live(m: &mut Mouse, live: Option<Live>) {
    for p in &mut m.profiles {
        p.active = live.map(|l| l.profile == p.index).unwrap_or(false);
        for r in &mut p.resolutions {
            r.active = live.map(|l| l.profile == p.index && l.level == r.index).unwrap_or(false);
        }
    }
}

/// Profiles a list of operations writes to (in order, without repeats).
pub fn written_profiles(ops: &[WriteOp]) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for op in ops {
        if !v.contains(&op.profile()) {
            v.push(op.profile());
        }
    }
    v
}

#[derive(Debug, Clone, PartialEq)]
pub enum WriteOp {
    ReportRate { profile: u32, hz: u32 },
    ResolutionEnabled { profile: u32, res: u32, enabled: bool },
    ResolutionDpi { profile: u32, res: u32, dpi: Dpi },
    ResolutionDefault { profile: u32, res: u32 },
    ResolutionActive { profile: u32, res: u32 },
    ButtonMapping { profile: u32, button: u32, mapping: Mapping },
    LedMode { profile: u32, led: u32, mode: LedMode },
    LedColor { profile: u32, led: u32, color: (u8, u8, u8) },
    LedBrightness { profile: u32, led: u32, brightness: u32 },
    LedDuration { profile: u32, led: u32, ms: u32 },
    ProfileActive { profile: u32 },
}

impl WriteOp {
    pub fn profile(&self) -> u32 {
        match self {
            WriteOp::ReportRate { profile, .. }
            | WriteOp::ResolutionEnabled { profile, .. }
            | WriteOp::ResolutionDpi { profile, .. }
            | WriteOp::ResolutionDefault { profile, .. }
            | WriteOp::ResolutionActive { profile, .. }
            | WriteOp::ButtonMapping { profile, .. }
            | WriteOp::LedMode { profile, .. }
            | WriteOp::LedColor { profile, .. }
            | WriteOp::LedBrightness { profile, .. }
            | WriteOp::LedDuration { profile, .. }
            | WriteOp::ProfileActive { profile } => *profile,
        }
    }
}

/// One line of the "staro → novo" list.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeLine {
    pub profile: u32,
    pub what: String,
    pub old: String,
    pub new: String,
}

impl ChangeLine {
    pub fn text(&self) -> String {
        format!("{} · {}: {} → {}", labels::profile_title(self.profile), self.what, self.old, self.new)
    }
}

/// evdev codes of modifier keys (Ctrl, Shift, Alt, Super, AltGr).
const MODIFIERS: [u32; 8] = [29, 42, 54, 56, 97, 100, 125, 126];

/// Mappings that do the same thing: a key, or a macro that only taps that key.
pub fn same_mapping(a: &Mapping, b: &Mapping) -> bool {
    a == b || tapped_key(a).is_some() && tapped_key(a) == tapped_key(b)
}

/// The key of a single-key mapping: a key, or a macro that only taps one key.
pub fn tapped_key(m: &Mapping) -> Option<u32> {
    match m {
        Mapping::Key(k) => Some(*k),
        Mapping::Macro(ev) => match ev.as_slice() {
            [MacroEvent::Press(a), MacroEvent::Release(b)] if a == b => Some(*a),
            _ => None,
        },
        _ => None,
    }
}

/// Piper issue 1076: a single key written to a G502 HERO comes back with extra modifiers.
/// Returns the modifiers that were added, if that happened.
pub fn added_modifiers(expected: &Mapping, actual: &Mapping) -> Option<Vec<u32>> {
    let key = tapped_key(expected)?;
    let Mapping::Macro(ev) = actual else { return None };
    let presses: Vec<u32> = ev
        .iter()
        .filter_map(|e| if let MacroEvent::Press(k) = e { Some(*k) } else { None })
        .collect();
    if !presses.contains(&key) {
        return None;
    }
    let mods: Vec<u32> = presses.into_iter().filter(|k| *k != key && MODIFIERS.contains(k)).collect();
    (!mods.is_empty()).then_some(mods)
}

fn led_uses_color(m: LedMode) -> bool {
    matches!(m, LedMode::On | LedMode::Breathing)
}

fn led_uses_duration(m: LedMode) -> bool {
    matches!(m, LedMode::Cycle | LedMode::Breathing)
}

/// Write operations that turn `from` into `to` (matched by profile/level/button/LED index).
pub fn diff(from: &Mouse, to: &Mouse) -> Vec<WriteOp> {
    let mut ops = Vec::new();
    for tp in &to.profiles {
        let Some(fp) = from.profiles.iter().find(|p| p.index == tp.index) else { continue };
        let profile = tp.index;
        if let (Some(a), Some(b)) = (fp.report_rate, tp.report_rate) {
            if a != b {
                ops.push(WriteOp::ReportRate { profile, hz: b });
            }
        }
        let pairs: Vec<_> = tp
            .resolutions
            .iter()
            .filter_map(|tr| fp.resolutions.iter().find(|r| r.index == tr.index).map(|fr| (fr, tr)))
            .collect();
        // Enable first, then values, then default/active, disable last so a level is never
        // active while disabled.
        for (fr, tr) in &pairs {
            if fr.disabled && !tr.disabled {
                ops.push(WriteOp::ResolutionEnabled { profile, res: tr.index, enabled: true });
            }
        }
        for (fr, tr) in &pairs {
            if !tr.disabled && fr.dpi != tr.dpi && fr.dpi.label() != tr.dpi.label() {
                ops.push(WriteOp::ResolutionDpi { profile, res: tr.index, dpi: tr.dpi.clone() });
            }
        }
        // The active level is not a collected change (step 4e): it switches at once on the mouse.
        let def = |rs: &[crate::mouse::Resolution]| rs.iter().find(|r| r.default).map(|r| r.index);
        if let Some(d) = def(&tp.resolutions) {
            if def(&fp.resolutions) != Some(d) {
                ops.push(WriteOp::ResolutionDefault { profile, res: d });
            }
        }
        for (fr, tr) in &pairs {
            if !fr.disabled && tr.disabled {
                ops.push(WriteOp::ResolutionEnabled { profile, res: tr.index, enabled: false });
            }
        }
        for tb in &tp.buttons {
            let Some(fb) = fp.buttons.iter().find(|b| b.index == tb.index) else { continue };
            if matches!(tb.mapping, Mapping::Unknown(_)) {
                continue; // cannot be written
            }
            if !same_mapping(&fb.mapping, &tb.mapping) {
                ops.push(WriteOp::ButtonMapping { profile, button: tb.index, mapping: tb.mapping.clone() });
            }
        }
        for tl in &tp.leds {
            let Some(fl) = fp.leds.iter().find(|l| l.index == tl.index) else { continue };
            let led = tl.index;
            if fl.mode != tl.mode {
                ops.push(WriteOp::LedMode { profile, led, mode: tl.mode });
            }
            if led_uses_color(tl.mode) && fl.color != tl.color {
                ops.push(WriteOp::LedColor { profile, led, color: tl.color });
            }
            // In "Stalno" the mouse reports 0 whatever it has, so a difference there means nothing.
            if led_shows_brightness(tl.mode) && fl.brightness != tl.brightness {
                ops.push(WriteOp::LedBrightness { profile, led, brightness: tl.brightness });
            }
            if led_uses_duration(tl.mode) && fl.duration_ms != tl.duration_ms {
                ops.push(WriteOp::LedDuration { profile, led, ms: tl.duration_ms });
            }
        }
    }
    // Neither is the active profile ("Prebaci miš na profil" switches it at once).
    ops
}

/// The state `m` should be in after `ops` were written.
pub fn simulate(m: &Mouse, ops: &[WriteOp]) -> Mouse {
    let mut m = m.clone();
    for op in ops {
        if let WriteOp::ProfileActive { profile } = op {
            for p in &mut m.profiles {
                p.active = p.index == *profile;
            }
            continue;
        }
        let Some(p) = m.profiles.iter_mut().find(|p| p.index == op.profile()) else { continue };
        match op {
            WriteOp::ReportRate { hz, .. } => p.report_rate = Some(*hz),
            WriteOp::ResolutionEnabled { res, enabled, .. } => {
                if let Some(r) = p.resolutions.iter_mut().find(|r| r.index == *res) {
                    r.disabled = !enabled;
                }
            }
            WriteOp::ResolutionDpi { res, dpi, .. } => {
                if let Some(r) = p.resolutions.iter_mut().find(|r| r.index == *res) {
                    r.dpi = dpi.clone();
                }
            }
            WriteOp::ResolutionDefault { res, .. } => {
                for r in &mut p.resolutions {
                    r.default = r.index == *res;
                }
            }
            WriteOp::ResolutionActive { res, .. } => {
                for r in &mut p.resolutions {
                    r.active = r.index == *res;
                }
            }
            WriteOp::ButtonMapping { button, mapping, .. } => {
                if let Some(b) = p.buttons.iter_mut().find(|b| b.index == *button) {
                    b.mapping = mapping.clone();
                }
            }
            WriteOp::LedMode { led, mode, .. } => {
                if let Some(l) = p.leds.iter_mut().find(|l| l.index == *led) {
                    l.mode = *mode;
                }
            }
            WriteOp::LedColor { led, color, .. } => {
                if let Some(l) = p.leds.iter_mut().find(|l| l.index == *led) {
                    l.color = *color;
                }
            }
            WriteOp::LedBrightness { led, brightness, .. } => {
                if let Some(l) = p.leds.iter_mut().find(|l| l.index == *led) {
                    l.brightness = *brightness;
                }
            }
            WriteOp::LedDuration { led, ms, .. } => {
                if let Some(l) = p.leds.iter_mut().find(|l| l.index == *led) {
                    l.duration_ms = *ms;
                }
            }
            WriteOp::ProfileActive { .. } => {}
        }
    }
    m
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// Human-readable "what: old → new" for an operation, with `from` as the old state.
pub fn describe(op: &WriteOp, from: &Mouse) -> ChangeLine {
    let profile = op.profile();
    let p = from.profiles.iter().find(|p| p.index == profile);
    let res = |i: u32| p.and_then(|p| p.resolutions.iter().find(|r| r.index == i));
    let led = |i: u32| p.and_then(|p| p.leds.iter().find(|l| l.index == i));
    let unknown = || "?".to_string();
    let (what, old, new) = match op {
        WriteOp::ReportRate { hz, .. } => (
            "Brzina javljanja".to_string(),
            p.and_then(|p| p.report_rate).map(|r| format!("{r} Hz")).unwrap_or_else(unknown),
            format!("{hz} Hz"),
        ),
        WriteOp::ResolutionEnabled { res: i, enabled, .. } => (
            format!("DPI razina {}", i + 1),
            if *enabled { "isključena" } else { "uključena" }.to_string(),
            if *enabled { "uključena" } else { "isključena" }.to_string(),
        ),
        WriteOp::ResolutionDpi { res: i, dpi, .. } => (
            format!("DPI razina {}", i + 1),
            res(*i).map(|r| r.dpi.label()).unwrap_or_else(unknown),
            dpi.label(),
        ),
        WriteOp::ResolutionDefault { res: i, .. } => {
            let old = p.and_then(|p| p.resolutions.iter().find(|r| r.default));
            (
                "Zadana DPI razina".to_string(),
                old.map(|r| format!("razina {} ({})", r.index + 1, r.dpi.label())).unwrap_or_else(unknown),
                format!("razina {}{}", i + 1, res(*i).map(|r| format!(" ({})", r.dpi.label())).unwrap_or_default()),
            )
        }
        WriteOp::ResolutionActive { res: i, .. } => {
            let old = p.and_then(|p| p.resolutions.iter().find(|r| r.active));
            (
                "Aktivna DPI razina".to_string(),
                old.map(|r| format!("razina {} ({})", r.index + 1, r.dpi.label())).unwrap_or_else(unknown),
                format!("razina {}{}", i + 1, res(*i).map(|r| format!(" ({})", r.dpi.label())).unwrap_or_default()),
            )
        }
        WriteOp::ButtonMapping { button, mapping, .. } => (
            labels::g502_button_name(*button),
            p.and_then(|p| p.buttons.iter().find(|b| b.index == *button))
                .map(|b| labels::mapping_text(&b.mapping))
                .unwrap_or_else(unknown),
            labels::mapping_text(mapping),
        ),
        WriteOp::LedMode { led: i, mode, .. } => (
            format!("{} · način", labels::g502_led_name(*i)),
            led(*i).map(|l| labels::led_mode_text(l.mode)).unwrap_or_else(unknown),
            labels::led_mode_text(*mode),
        ),
        WriteOp::LedColor { led: i, color, .. } => (
            format!("{} · boja", labels::g502_led_name(*i)),
            led(*i).map(|l| hex(l.color)).unwrap_or_else(unknown),
            hex(*color),
        ),
        WriteOp::LedBrightness { led: i, brightness, .. } => (
            format!("{} · svjetlina", labels::g502_led_name(*i)),
            led(*i).map(|l| l.brightness.to_string()).unwrap_or_else(unknown),
            brightness.to_string(),
        ),
        WriteOp::LedDuration { led: i, ms, .. } => (
            format!("{} · trajanje", labels::g502_led_name(*i)),
            led(*i).map(|l| format!("{} ms", l.duration_ms)).unwrap_or_else(unknown),
            format!("{ms} ms"),
        ),
        WriteOp::ProfileActive { profile: i } => (
            "Aktivni profil".to_string(),
            from.active_profile().map(|p| labels::profile_title(p.index)).unwrap_or_else(unknown),
            labels::profile_title(*i),
        ),
    };
    ChangeLine { profile, what, old, new }
}

/// The "staro → novo" list for the confirmation dialog.
pub fn change_list(from: &Mouse, to: &Mouse) -> Vec<ChangeLine> {
    change_lines(from, to, &diff(from, to))
}

/// The lines for `ops` (going from `from` to `to`). Changing or switching off a level whose
/// value is not on libratbag's list says that this value cannot come back.
pub fn change_lines(from: &Mouse, to: &Mouse, ops: &[WriteOp]) -> Vec<ChangeLine> {
    ops.iter()
        .map(|op| {
            let mut line = describe(op, from);
            if let WriteOp::ResolutionDpi { res, .. } | WriteOp::ResolutionEnabled { res, enabled: false, .. } = op {
                let old = from
                    .profiles
                    .iter()
                    .find(|p| p.index == op.profile())
                    .and_then(|p| p.resolutions.iter().find(|r| r.index == *res));
                if let Some(r) = old.filter(|r| !r.disabled && crate::levels::is_special(r)) {
                    line.new = format!("{}. {}", line.new, crate::levels::lost_note(&r.dpi.label()));
                }
            }
            // The new active/default level shows the value it will have, not the old one.
            if let WriteOp::ResolutionDefault { res, .. } | WriteOp::ResolutionActive { res, .. } = op {
                let r = to
                    .profiles
                    .iter()
                    .find(|p| p.index == op.profile())
                    .and_then(|p| p.resolutions.iter().find(|r| r.index == *res));
                if let Some(r) = r {
                    line.new = format!("razina {} ({})", res + 1, r.dpi.label());
                }
            }
            line
        })
        .collect()
}

/// LED modes where the mouse reports a usable brightness. In "Stalno" and "Isključeno" the
/// G502 reports 0 even while it lights, so brightness is not shown there.
pub fn led_shows_brightness(m: LedMode) -> bool {
    matches!(m, LedMode::Breathing | LedMode::Cycle)
}

/// LED modes with a colour of their own.
pub fn led_shows_color(m: LedMode) -> bool {
    led_uses_color(m)
}

/// Colour of a LED that had none when it gets an effect with a colour.
pub const START_COLOR: (u8, u8, u8) = (0x61, 0xD6, 0xFF);

/// Changes the mode of a collected LED. A mode that shows brightness never starts at 0
/// (the 0 read in "Stalno" would make the LED dark), so it gets full brightness then.
pub fn set_led_mode(l: &mut crate::mouse::Led, mode: LedMode) {
    // Colour cycling keeps no colour (it reads as black): with black the LED would go out.
    if led_uses_color(mode) && !led_uses_color(l.mode) && l.color == (0, 0, 0) {
        l.color = START_COLOR;
    }
    l.mode = mode;
    if led_shows_brightness(mode) && l.brightness == 0 {
        l.brightness = 255;
    }
}

/// Rules checked before anything is written. Only what changed between `base` and `edited` is
/// judged, so values the mouse already had (e.g. 1050 DPI from another tool) never block a write.
/// Returns problems in Croatian; empty = OK.
pub fn validate(base: &Mouse, edited: &Mouse) -> Vec<String> {
    let mut errs = Vec::new();
    for p in &edited.profiles {
        let t = labels::profile_title(p.index);
        let bp = base.profiles.iter().find(|b| b.index == p.index);
        let buttons_changed = bp.map(|b| b.buttons != p.buttons).unwrap_or(true);
        if buttons_changed && !p.buttons.iter().any(|b| b.mapping == Mapping::Button(1)) {
            errs.push(format!("{t}: nijedna tipka nema lijevi klik. Barem jedna tipka mora ostati lijevi klik."));
        }
        if let Some(rate) = p.report_rate {
            let changed = bp.map(|b| b.report_rate != p.report_rate).unwrap_or(true);
            if changed && !p.report_rates.is_empty() && !p.report_rates.contains(&rate) {
                errs.push(format!("{t}: miš ne podržava brzinu javljanja {rate} Hz."));
            }
        }
        let enabled: Vec<_> = p.resolutions.iter().filter(|r| !r.disabled).collect();
        if !p.disabled && enabled.is_empty() && !p.resolutions.is_empty() {
            errs.push(format!("{t}: barem jedna DPI razina mora biti uključena."));
        }
        for r in &enabled {
            let before = bp.and_then(|b| b.resolutions.iter().find(|x| x.index == r.index));
            let changed = before.map(|b| b.dpi.label() != r.dpi.label() || b.disabled).unwrap_or(true);
            if !changed || r.supported.is_empty() {
                continue;
            }
            let ok = match r.dpi {
                Dpi::Single(d) => r.supported.contains(&d),
                Dpi::Xy(x, y) => r.supported.contains(&x) && r.supported.contains(&y),
            };
            if !ok {
                errs.push(format!("{t}: miš ne podržava {} DPI (razina {}).", r.dpi.label(), r.index + 1));
            }
        }
        // A level the mouse uses that gets switched off is handled when writing: the mouse goes
        // to the default level (see `keep_usable`).
        if p.resolutions.iter().any(|r| r.default && r.disabled) {
            errs.push(format!("{t}: zadana DPI razina ne smije biti isključena."));
        }
        for l in &p.leds {
            let before = bp.and_then(|b| b.leds.iter().find(|x| x.index == l.index));
            if before == Some(l) {
                continue;
            }
            let code = led_mode_code(l.mode);
            if !l.modes.is_empty() && !l.modes.contains(&code) {
                errs.push(format!("{t}: {} ne podržava način „{}”.", labels::g502_led_name(l.index), labels::led_mode_text(l.mode)));
            }
            if l.brightness > 255 {
                errs.push(format!("{t}: svjetlina mora biti 0–255."));
            }
        }
        for b in &p.buttons {
            let before = bp.and_then(|x| x.buttons.iter().find(|y| y.index == b.index));
            if before.map(|x| x.mapping == b.mapping).unwrap_or(false) {
                continue;
            }
            if let Mapping::Macro(ev) = &b.mapping {
                // An unreleased key is one of the failure patterns in Piper issue 1076.
                let mut held: Vec<u32> = Vec::new();
                for e in ev {
                    match e {
                        MacroEvent::Press(k) => held.push(*k),
                        MacroEvent::Release(k) => held.retain(|h| h != k),
                        _ => {}
                    }
                }
                if !held.is_empty() {
                    errs.push(format!(
                        "{t}: makro na tipki „{}” pritišće tipku koju ne otpušta.",
                        labels::g502_button_name(b.index)
                    ));
                }
            }
        }
    }
    errs
}

/// What `expected` has and `actual` does not report at all (`diff` only compares what both have).
fn missing_parts(expected: &Mouse, actual: &Mouse) -> Vec<String> {
    let mut out = Vec::new();
    for p in &expected.profiles {
        let title = labels::profile_title(p.index);
        let Some(a) = actual.profiles.iter().find(|a| a.index == p.index) else {
            out.push(format!("{title}: miš ga više ne javlja."));
            continue;
        };
        let mut gone = Vec::new();
        if p.report_rate.is_some() && a.report_rate.is_none() {
            gone.push("brzinu javljanja");
        }
        if p.resolutions.iter().any(|r| !a.resolutions.iter().any(|x| x.index == r.index)) {
            gone.push("DPI razine");
        }
        if p.buttons.iter().any(|b| !a.buttons.iter().any(|x| x.index == b.index)) {
            gone.push("tipke");
        }
        if p.leds.iter().any(|l| !a.leds.iter().any(|x| x.index == l.index)) {
            gone.push("svjetla");
        }
        if !gone.is_empty() {
            out.push(format!("{title}: miš više ne javlja {}.", gone.join(", ")));
        }
    }
    out
}

/// Compares the expected state with what the mouse reports. Empty = everything matches.
pub fn verify(expected: &Mouse, actual: &Mouse) -> Vec<String> {
    let mut found = missing_parts(expected, actual);
    found.extend(diff(actual, expected)
        .iter()
        .map(|op| {
            if let WriteOp::ButtonMapping { profile, button, mapping } = op {
                let got = actual
                    .profiles
                    .iter()
                    .find(|p| p.index == *profile)
                    .and_then(|p| p.buttons.iter().find(|b| b.index == *button))
                    .map(|b| b.mapping.clone());
                if let Some(mods) = got.as_ref().and_then(|g| added_modifiers(mapping, g)) {
                    let names: Vec<_> = mods.iter().map(|m| labels::key_name(*m)).collect();
                    return format!(
                        "{} · {}: miš je tipki dodao modifikatore ({}) — poznata greška libratbaga na žičanom G502 HERO (Piper 1076).",
                        labels::profile_title(*profile),
                        labels::g502_button_name(*button),
                        names.join(", ")
                    );
                }
            }
            let line = describe(op, actual);
            format!(
                "{} · {}: trebalo je {}, miš javlja {}",
                labels::profile_title(line.profile),
                line.what,
                line.new,
                line.old
            )
        }));
    found
}

fn mapping_value(m: &Mapping) -> Option<PropValue> {
    let (t, payload) = match m {
        Mapping::None => (0, PropValue::U32(0)),
        Mapping::Button(b) => (1, PropValue::U32(*b)),
        Mapping::Special(s) => (2, PropValue::U32(*s)),
        // A single key is never sent as type 3: ratbagd 0.18 / the G502 HERO can turn it into the
        // key plus random modifiers. It is sent as a short macro: press, then release the key.
        Mapping::Key(k) => {
            return mapping_value(&Mapping::Macro(vec![MacroEvent::Press(*k), MacroEvent::Release(*k)]))
        }
        Mapping::Macro(ev) => (
            4,
            PropValue::Array(
                ev.iter()
                    .map(|e| {
                        let (a, b) = match e {
                            MacroEvent::Press(k) => (1, *k),
                            MacroEvent::Release(k) => (2, *k),
                            MacroEvent::Wait(ms) => (3, *ms),
                            MacroEvent::Other(t, v) => (*t, *v),
                        };
                        PropValue::Struct(vec![PropValue::U32(a), PropValue::U32(b)])
                    })
                    .collect(),
            ),
        ),
        Mapping::Unknown(_) => return None,
    };
    Some(PropValue::Struct(vec![PropValue::U32(t), PropValue::Variant(Box::new(payload))]))
}

fn led_mode_code(m: LedMode) -> u32 {
    match m {
        LedMode::Off => 0,
        LedMode::On => 1,
        LedMode::Cycle => 2,
        LedMode::Breathing => 3,
        LedMode::Unknown(n) => n,
    }
}

/// Waiting times around a write.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Pause before reading the mouse back.
    pub settle: Duration,
    /// Longest wait for every profile's IsDirty to become false after Commit.
    pub dirty_timeout: Duration,
    /// How often IsDirty is checked.
    pub dirty_poll: Duration,
}

impl Timing {
    /// For the real ratbagd: Commit returns before the mouse is written, so wait up to 10 s.
    pub const REAL: Timing = Timing {
        settle: Duration::from_millis(300),
        dirty_timeout: Duration::from_secs(10),
        dirty_poll: Duration::from_millis(200),
    };
    /// For tests with the fake ratbagd.
    pub const TEST: Timing = Timing {
        settle: Duration::ZERO,
        dirty_timeout: Duration::from_millis(300),
        dirty_poll: Duration::from_millis(1),
    };
}

/// After Commit: waits until ratbagd reports no profile with unwritten changes (IsDirty false).
/// ratbagd 0.18 returns 0 from Commit before the mouse is written, and after a failed write it
/// keeps the new values in memory, so only IsDirty tells whether the mouse really has them.
pub fn wait_until_written(bus: &dyn RatbagBus, target: &Mouse, timing: Timing) -> Result<(), String> {
    let start = std::time::Instant::now();
    loop {
        let mut dirty = Vec::new();
        for p in &target.profiles {
            let props = bus
                .get_all(&p.path, iface::PROFILE)
                .map_err(|e| format!("Nakon zapisivanja ratbagd ne odgovara: {e:?}"))?;
            if matches!(props.get("IsDirty"), Some(PropValue::Bool(true))) {
                dirty.push(labels::profile_title(p.index));
            }
        }
        if dirty.is_empty() {
            return Ok(());
        }
        if start.elapsed() >= timing.dirty_timeout {
            return Err(format!(
                "Zapisivanje na miš nije potvrđeno: nakon {} s ratbagd i dalje javlja nezapisane promjene (IsDirty) za: {}. \
                 Vrijednosti koje aplikacija prikazuje možda nisu na mišu.",
                timing.dirty_timeout.as_secs_f32().ceil() as u32,
                dirty.join(", ")
            ));
        }
        std::thread::sleep(timing.dirty_poll);
    }
}

/// Writes `ops` using the object paths of `target` (a fresh read), commits and waits until
/// ratbagd confirms the write (IsDirty false on every profile).
pub fn apply_ops(bus: &dyn RatbagBus, target: &Mouse, ops: &[WriteOp], timing: Timing) -> Result<(), String> {
    send_ops(bus, target, ops)?;
    commit(bus, target, timing)
}

/// Commit, then wait until ratbagd confirms the write.
pub fn commit(bus: &dyn RatbagBus, target: &Mouse, timing: Timing) -> Result<(), String> {
    match bus.call_u32(&target.path, iface::DEVICE, "Commit") {
        Ok(0) => wait_until_written(bus, target, timing),
        Ok(code) => Err(format!("Miš je odbio spremanje promjena (kod {code}).")),
        Err(e) => Err(format!("Spremanje na miš nije uspjelo: {e:?}")),
    }
}

/// Sends `ops` to ratbagd without Commit.
pub fn send_ops(bus: &dyn RatbagBus, target: &Mouse, ops: &[WriteOp]) -> Result<(), String> {
    for op in ops {
        let fail = |e: String| format!("Zapisivanje je stalo kod „{}”: {e}", describe(op, target).text());
        let p = target
            .profiles
            .iter()
            .find(|p| p.index == op.profile())
            .ok_or_else(|| fail("profil ne postoji".into()))?;
        let res_path = |i: u32| {
            p.resolutions.iter().find(|r| r.index == i).map(|r| r.path.clone()).ok_or_else(|| fail("DPI razina ne postoji".into()))
        };
        let led_path = |i: u32| {
            p.leds.iter().find(|l| l.index == i).map(|l| l.path.clone()).ok_or_else(|| fail("svjetlo ne postoji".into()))
        };
        let err = |e: mouse::BusError| fail(format!("{e:?}"));
        match op {
            WriteOp::ReportRate { hz, .. } => {
                bus.set_property(&p.path, iface::PROFILE, "ReportRate", PropValue::U32(*hz)).map_err(err)?
            }
            WriteOp::ResolutionEnabled { res, enabled, .. } => bus
                .set_property(&res_path(*res)?, iface::RESOLUTION, "IsDisabled", PropValue::Bool(!enabled))
                .map_err(err)?,
            WriteOp::ResolutionDpi { res, dpi, .. } => {
                let v = match dpi {
                    Dpi::Single(d) => PropValue::U32(*d),
                    Dpi::Xy(x, y) => PropValue::Struct(vec![PropValue::U32(*x), PropValue::U32(*y)]),
                };
                bus.set_property(&res_path(*res)?, iface::RESOLUTION, "Resolution", PropValue::Variant(Box::new(v)))
                    .map_err(err)?
            }
            WriteOp::ResolutionDefault { res, .. } => {
                bus.call_u32(&res_path(*res)?, iface::RESOLUTION, "SetDefault").map_err(err)?;
            }
            WriteOp::ResolutionActive { res, .. } => {
                bus.call_u32(&res_path(*res)?, iface::RESOLUTION, "SetActive").map_err(err)?;
            }
            WriteOp::ButtonMapping { button, mapping, .. } => {
                let path = p
                    .buttons
                    .iter()
                    .find(|b| b.index == *button)
                    .map(|b| b.path.clone())
                    .ok_or_else(|| fail("tipka ne postoji".into()))?;
                let v = mapping_value(mapping).ok_or_else(|| fail("nepoznata radnja".into()))?;
                bus.set_property(&path, iface::BUTTON, "Mapping", v).map_err(err)?
            }
            WriteOp::LedMode { led, mode, .. } => bus
                .set_property(&led_path(*led)?, iface::LED, "Mode", PropValue::U32(led_mode_code(*mode)))
                .map_err(err)?,
            WriteOp::LedColor { led, color, .. } => bus
                .set_property(
                    &led_path(*led)?,
                    iface::LED,
                    "Color",
                    PropValue::Struct(vec![
                        PropValue::U32(color.0 as u32),
                        PropValue::U32(color.1 as u32),
                        PropValue::U32(color.2 as u32),
                    ]),
                )
                .map_err(err)?,
            WriteOp::LedBrightness { led, brightness, .. } => bus
                .set_property(&led_path(*led)?, iface::LED, "Brightness", PropValue::U32(*brightness))
                .map_err(err)?,
            WriteOp::LedDuration { led, ms, .. } => bus
                .set_property(&led_path(*led)?, iface::LED, "EffectDuration", PropValue::U32(*ms))
                .map_err(err)?,
            WriteOp::ProfileActive { .. } => {
                bus.call_u32(&p.path, iface::PROFILE, "SetActive").map_err(err)?;
            }
        }
    }
    Ok(())
}

/// The level the mouse should use after the write: the one it uses now, unless that level is
/// being switched off; then the profile's default level (and a note says so).
pub fn keep_usable(expected: &Mouse, now: Live, notes: &mut Vec<String>) -> Live {
    let Some(p) = expected.profiles.iter().find(|p| p.index == now.profile) else { return now };
    let off = p.resolutions.iter().any(|r| r.index == now.level && r.disabled);
    if !off {
        return now;
    }
    match p.resolutions.iter().find(|r| r.default && !r.disabled) {
        Some(d) => {
            notes.push(format!(
                "Razina {} koju miš koristi je isključena, pa je miš prebačen na zadanu razinu {} ({} DPI).",
                now.level + 1,
                d.index + 1,
                d.dpi.label()
            ));
            Live { profile: now.profile, level: d.index }
        }
        None => now,
    }
}

/// Profile and level the mouse uses, before anything is sent. Without them nothing may be
/// written: Commit would switch the mouse to what ratbagd remembers. A single lost answer is
/// asked for once more.
fn read_live(live: &mut Option<&mut dyn LiveMouse>) -> Result<Live, String> {
    let why = match live.as_deref_mut() {
        Some(l) => match l.read().or_else(|_| l.read()) {
            Ok(now) => return Ok(now),
            Err(e) => format!(" ({})", e.text()),
        },
        None => String::new(),
    };
    Err(format!("Miš se ne može izravno pročitati{why}, pa ne znam koji profil i razinu koristi. Ako se ponavlja, odspoji ga i ponovno spoji."))
}

/// Writes `ops` and keeps the mouse on the profile and level it really uses:
/// just before Commit the mouse is read and ratbagd is set to the same (SetActive), after the
/// confirmed write the mouse is read again and, if it moved, put back (fn 3, then fn 12). When
/// the profile the mouse uses was written, it is selected again the same way so the mouse loads
/// the new colour and DPI at once.
fn write_keeping_live(
    bus: &dyn RatbagBus,
    fresh: &Mouse,
    ops: &[WriteOp],
    expected: &Mouse,
    mut live: Option<&mut dyn LiveMouse>,
    used: Live,
    timing: Timing,
    out: &mut Outcome,
) {
    out.wrote = true;
    if let Err(e) = send_ops(bus, fresh, &release_active_levels(fresh, expected, ops)) {
        out.error = Some(e);
    }
    // Right before Commit: what does the mouse use now? If it does not answer, what it used just
    // before the write.
    let now = live.as_deref_mut().and_then(|l| l.read().ok()).unwrap_or(used);
    let mut moved = Vec::new();
    let want = keep_usable(expected, now, &mut moved);
    if out.error.is_none() {
        // Commit selects what ratbagd remembers: make that what the mouse really uses.
        let sync = [WriteOp::ProfileActive { profile: want.profile }, WriteOp::ResolutionActive { profile: want.profile, res: want.level }];
        if let Err(e) = send_ops(bus, fresh, &sync) {
            out.error = Some(e);
        }
    }
    if out.error.is_none() {
        if let Err(e) = commit(bus, fresh, timing) {
            out.error = Some(e);
        }
    }
    read_back_and_verify(bus, expected, timing.settle, out);
    let want = if out.error.is_none() {
        out.notes.extend(moved);
        want
    } else {
        // A failed write may have changed nothing: judge by what the mouse has now, not by what
        // was meant. A profile ratbagd still holds unwritten is taken as unchanged.
        match out.readback.as_ref().filter(|m| !m.unwritten.contains(&now.profile)) {
            Some(back) => keep_usable(back, now, &mut out.notes),
            None => now,
        }
    };
    let (Some(l), w) = (live, want) else { return };
    let touched = ops.iter().any(|o| o.profile() == w.profile);
    match l.read() {
        Ok(now) if now == w && !touched => out.live_after = Some(now),
        Ok(_) => match onboard::put_back(l, w) {
            Ok(now) => out.live_after = Some(now),
            Err(e) => out.mismatches.push(e),
        },
        Err(e) => out.mismatches.push(format!("Nakon zapisivanja miš se ne može izravno pročitati: {}.", e.text())),
    }
}

/// What happened when changes were written or restored.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The changes that were attempted ("staro → novo").
    pub changes: Vec<ChangeLine>,
    /// A problem that stopped the run (nothing or only part was written).
    pub error: Option<String>,
    /// Differences between what should be on the mouse and what it reports after writing.
    pub mismatches: Vec<String>,
    /// True when any write was sent to the mouse.
    pub wrote: bool,
    pub first_copy: Option<PathBuf>,
    pub first_copy_created: bool,
    /// The mouse as read back after writing.
    pub readback: Option<Mouse>,
    /// Notes (e.g. settings that could not be restored).
    pub notes: Vec<String>,
    /// Profile and level the mouse uses after the write (read straight from the mouse).
    pub live_after: Option<Live>,
    /// "Vrati prvu kopiju": values from the copy the mouse no longer accepts (each says which and
    /// what stays). Everything else was restored.
    pub not_restored: Vec<String>,
}

impl Outcome {
    pub fn ok(&self) -> bool {
        self.error.is_none() && self.mismatches.is_empty()
    }
}

fn read_ready(bus: &dyn RatbagBus) -> Result<Mouse, String> {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => Ok(m),
        MouseStatus::NotConnected => Err("Miš G502 HERO nije spojen.".into()),
        MouseStatus::ServiceUnavailable(e) | MouseStatus::Error(e) => Err(e),
    }
}

/// The mouse as it is before a write. Refused while ratbagd holds values that did not reach the
/// mouse: the next Commit would store them too, without anyone having seen them, and a first
/// copy would save them as the mouse's own.
fn read_clean(bus: &dyn RatbagBus) -> Result<Mouse, String> {
    let m = read_ready(bus)?;
    if m.unwritten.is_empty() {
        Ok(m)
    } else {
        Err(labels::UNWRITTEN.into())
    }
}

/// libratbag refuses to switch off the level it remembers as active, in every profile (also in
/// those the mouse does not use). Before the first such change in a profile, the profile's
/// default level is made the remembered one. The level the mouse really uses is set later, right
/// before Commit.
fn release_active_levels(fresh: &Mouse, expected: &Mouse, ops: &[WriteOp]) -> Vec<WriteOp> {
    let mut all = Vec::with_capacity(ops.len());
    for op in ops {
        if let WriteOp::ResolutionEnabled { profile, res, enabled: false } = op {
            let remembered = fresh
                .profiles
                .iter()
                .find(|p| p.index == *profile)
                .is_some_and(|p| p.resolutions.iter().any(|r| r.index == *res && r.active));
            let default = expected
                .profiles
                .iter()
                .find(|p| p.index == *profile)
                .and_then(|p| p.resolutions.iter().find(|r| r.default && !r.disabled));
            if let (true, Some(d)) = (remembered, default) {
                all.push(WriteOp::ResolutionActive { profile: *profile, res: d.index });
            }
        }
        all.push(op.clone());
    }
    all
}

/// Re-reads after writing, waiting `settle` for the mouse/ratbagd to catch up, and compares.
fn read_back_and_verify(bus: &dyn RatbagBus, expected: &Mouse, settle: Duration, out: &mut Outcome) {
    for attempt in 0..2 {
        if !settle.is_zero() {
            std::thread::sleep(settle);
        }
        match read_ready(bus) {
            Ok(back) => {
                out.mismatches = verify(expected, &back);
                out.readback = Some(back);
                if out.mismatches.is_empty() || settle.is_zero() || attempt == 1 {
                    return;
                }
            }
            Err(e) => {
                out.mismatches = vec![format!("Nakon zapisivanja miš se ne može pročitati: {e}")];
                out.readback = None;
                if settle.is_zero() || attempt == 1 {
                    return;
                }
            }
        }
    }
}

/// "Primijeni": `base` is the mouse as it was shown, `edited` the collected changes.
pub fn apply_changes(
    bus: &dyn RatbagBus,
    live: Option<&mut dyn LiveMouse>,
    backup_dir: &Path,
    base: &Mouse,
    edited: &Mouse,
    timing: Timing,
) -> Outcome {
    let mut out = Outcome::default();
    let ops = diff(base, edited);
    out.changes = ops.iter().map(|op| describe(op, base)).collect();
    if ops.is_empty() {
        out.error = Some("Nema promjena za zapisivanje.".into());
        return out;
    }
    let problems = validate(base, edited);
    if !problems.is_empty() {
        out.error = Some(format!("Ništa nije zapisano:\n{}", problems.join("\n")));
        return out;
    }
    let fresh = match read_clean(bus) {
        Ok(m) => m,
        Err(e) => {
            out.error = Some(format!("Ništa nije zapisano: {e}"));
            return out;
        }
    };
    let expected = simulate(&fresh, &ops);
    // Checked again on the mouse as it is now: another program may have changed it meanwhile.
    let problems = validate(&fresh, &expected);
    if !problems.is_empty() {
        out.error = Some(format!("Miš se u međuvremenu promijenio, pa ništa nije zapisano:\n{}", problems.join("\n")));
        return out;
    }
    let mut live = live;
    let used = match read_live(&mut live) {
        Ok(l) => l,
        Err(e) => {
            out.error = Some(format!("Ništa nije zapisano. {e}"));
            return out;
        }
    };
    // The first backup must exist and be readable before the first write.
    match backup::ensure_first_copy(backup_dir, &fresh) {
        Ok((path, created)) => {
            out.first_copy = Some(path);
            out.first_copy_created = created;
        }
        Err(e) => {
            out.error = Some(format!("Kopija postojećih postavki nije spremljena, pa ništa nije zapisano na miš.\n{e}"));
            return out;
        }
    }
    write_keeping_live(bus, &fresh, &ops, &expected, live, used, timing, &mut out);
    out
}

/// "Vrati staro": brings every profile back from the first backup, except the active profile
/// and level (the copy recorded them from ratbagd's wrong data). The copy file is not changed.
pub fn restore_first_copy(bus: &dyn RatbagBus, live: Option<&mut dyn LiveMouse>, backup_dir: &Path, timing: Timing) -> Outcome {
    let mut out = Outcome::default();
    let saved = match backup::load_first_copy(backup_dir) {
        Ok(Some(b)) => b,
        Ok(None) => {
            out.error = Some("Prva kopija ne postoji — na miš još ništa nije zapisano.".into());
            return out;
        }
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    out.first_copy = Some(backup::first_copy_path(backup_dir));
    let fresh = match read_clean(bus) {
        Ok(m) => m,
        Err(e) => {
            out.error = Some(format!("Ništa nije vraćeno: {e}"));
            return out;
        }
    };
    if !fresh.model.starts_with(mouse::G502_MODEL_PREFIX) || !saved.mouse.model.starts_with(mouse::G502_MODEL_PREFIX) {
        out.error = Some("Kopija ne pripada ovom mišu. Ništa nije vraćeno.".into());
        return out;
    }
    if fresh.profiles.len() != saved.mouse.profiles.len() {
        out.error = Some(format!(
            "Miš ima {} profila, a kopija {}. Ništa nije vraćeno.",
            fresh.profiles.len(),
            saved.mouse.profiles.len()
        ));
        return out;
    }
    for p in &saved.mouse.profiles {
        for b in &p.buttons {
            if matches!(b.mapping, Mapping::Unknown(_)) {
                out.notes.push(format!(
                    "{} · {}: radnja u kopiji je nepoznata i ne može se vratiti.",
                    labels::profile_title(p.index),
                    labels::g502_button_name(b.index)
                ));
            }
        }
    }
    let (ops, not_restored) = restore_plan(&fresh, &saved.mouse);
    out.not_restored = not_restored;
    out.changes = ops.iter().map(|op| describe(op, &fresh)).collect();
    if ops.is_empty() {
        out.readback = Some(fresh);
        return out;
    }
    let expected = simulate(&fresh, &ops);
    let mut live = live;
    let used = match read_live(&mut live) {
        Ok(l) => l,
        Err(e) => {
            out.error = Some(format!("Ništa nije vraćeno. {e}"));
            return out;
        }
    };
    write_keeping_live(bus, &fresh, &ops, &expected, live, used, timing, &mut out);
    out
}

/// What "Vrati prvu kopiju" can write: every difference to the copy, except DPI values the mouse
/// no longer accepts (not on libratbag's list). For those, one line says which value it is and
/// what stays instead; no closest value is set in their place.
pub fn restore_plan(now: &Mouse, copy: &Mouse) -> (Vec<WriteOp>, Vec<String>) {
    let mut ops = Vec::new();
    let mut lost = Vec::new();
    let mut stays_off = Vec::new();
    for op in diff(now, copy) {
        if let WriteOp::ResolutionDpi { profile, res, dpi } = &op {
            let r = now.profiles.iter().find(|p| p.index == *profile).and_then(|p| p.resolutions.iter().find(|r| r.index == *res));
            if let Some(r) = r {
                let accepted = r.supported.is_empty()
                    || match dpi {
                        Dpi::Single(d) => r.supported.contains(d),
                        Dpi::Xy(x, y) => r.supported.contains(x) && r.supported.contains(y),
                    };
                if !accepted {
                    let stays = if r.disabled { "Razina ostaje isključena.".to_string() } else { format!("Ostaje {}.", r.dpi.label()) };
                    if r.disabled {
                        stays_off.push((*profile, *res));
                    }
                    lost.push(format!(
                        "{} · DPI razina {}: {} se ne može vratiti (miš tu vrijednost više ne prima). {stays}",
                        labels::profile_title(*profile),
                        res + 1,
                        dpi.label(),
                    ));
                    continue;
                }
            }
        }
        ops.push(op);
    }
    // A level that is off and cannot get its value back stays off (it would work at 100 DPI), so
    // it cannot be the default either.
    let off = |profile: u32, res: u32| stays_off.contains(&(profile, res));
    ops.retain(|op| match op {
        WriteOp::ResolutionEnabled { profile, res, enabled: true } | WriteOp::ResolutionDefault { profile, res } => !off(*profile, *res),
        _ => true,
    });
    // The default level the profile keeps because of that must stay on.
    let end = simulate(now, &ops);
    for p in &copy.profiles {
        let Some(d) = p.resolutions.iter().find(|r| r.default && off(p.index, r.index)) else { continue };
        let kept = end.profiles.iter().find(|e| e.index == p.index).and_then(|e| e.resolutions.iter().find(|r| r.default));
        if let Some(k) = kept.filter(|k| k.index != d.index) {
            lost.push(format!(
                "{} · Zadana DPI razina: ostaje razina {}, jer razina {} ostaje isključena.",
                labels::profile_title(p.index),
                k.index + 1,
                d.index + 1
            ));
        }
    }
    ops.retain(|op| match op {
        WriteOp::ResolutionEnabled { profile, res, enabled: false } => {
            let kept = end
                .profiles
                .iter()
                .find(|p| p.index == *profile)
                .is_some_and(|p| p.resolutions.iter().any(|r| r.index == *res && r.default));
            if kept {
                lost.push(format!(
                    "{} · DPI razina {}: ostaje uključena jer je zadana.",
                    labels::profile_title(*profile),
                    res + 1
                ));
            }
            !kept
        }
        _ => true,
    });
    (ops, lost)
}
