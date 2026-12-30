//! Logitech G733 over HID++ 2.0: equalizer (0x8310), sidetone (0x8300), auto power-off (0x1F20)
//! and lighting (0x8070). The battery percentage is read with headsetcontrol (see `headset.rs`),
//! the charge state from 0x1F20 (`read_charge`).
//!
//! Byte layouts of the lighting effect block, the equalizer replies and the equalizer preset
//! curves follow felipearomani/g733-control (internal/g733/lights.go and eq.go),
//! https://github.com/felipearomani/g733-control, MIT License. No code was copied; the layouts and
//! the preset numbers were re-implemented here.
//!
//! Every write is: read the full state, save the first backup (once, never overwritten), write,
//! read again and compare.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hidpp::{
    HidTransport, Hidpp, HidppError, FEATURE_EQUALIZER, FEATURE_LEDS, FEATURE_POWER, FEATURE_SIDETONE,
};

pub const VENDOR_ID: u16 = 0x046D;
pub const PRODUCT_ID: u16 = 0x0AB5;
pub const SIDETONE_MAX: u8 = 100;
pub const HEADSET_FIRST_COPY: &str = "prva-kopija-slusalice.json";
const COPY_FORMAT: u32 = 1;
pub const MY_EQ_FILE: &str = "moj-ekvilizator.json";

pub const EFFECT_OFF: u16 = 0x0000;
pub const EFFECT_STATIC: u16 = 0x0001;
pub const EFFECT_CYCLE: u16 = 0x0003;
pub const EFFECT_BREATHE: u16 = 0x000A;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqInfo {
    pub bands_hz: Vec<u32>,
    pub min_db: i8,
    pub max_db: i8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoneEffect {
    /// Position of the effect in the zone's list (sent in fn3).
    pub slot: u8,
    pub id: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub index: u8,
    pub location: u16,
    pub effects: Vec<ZoneEffect>,
}

impl Zone {
    pub fn slot_of(&self, effect: u16) -> Option<u8> {
        self.effects.iter().find(|e| e.id == effect).map(|e| e.slot)
    }
    pub fn supports(&self, effect: u16) -> bool {
        self.slot_of(effect).is_some()
    }
}

/// Where a lighting zone's LEDs are on the headset, upper before lower. The G733 has no light in
/// the logo: location 2 (named "Logo" by the firmware) is the lower LEDs of both earcups and
/// location 1 the upper ones (tried on a G733: github.com/vb2007/rgbgui/issues/38).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ZonePlace {
    Upper,
    Lower,
    /// An unknown zone, by its index.
    Other(u8),
}

/// By the location the headset reports, else zone 0 = lower, 1 = upper.
pub fn zone_place(z: &Zone) -> ZonePlace {
    match z.location & 0xFF {
        0x01 => ZonePlace::Upper,
        0x02 => ZonePlace::Lower,
        _ => match z.index {
            0 => ZonePlace::Lower,
            1 => ZonePlace::Upper,
            n => ZonePlace::Other(n),
        },
    }
}

/// Croatian zone name.
pub fn zone_name(z: &Zone) -> String {
    match zone_place(z) {
        ZonePlace::Upper => "Gornje ledice".into(),
        ZonePlace::Lower => "Donje ledice".into(),
        ZonePlace::Other(n) => format!("Zona {}", n + 1),
    }
}

/// One zone's effect with its raw 10-byte parameter block, as read from the headset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Light {
    pub effect: u16,
    pub params: [u8; 10],
}

impl Light {
    pub fn uses_color(&self) -> bool {
        matches!(self.effect, EFFECT_STATIC | EFFECT_BREATHE)
    }
    pub fn uses_brightness(&self) -> bool {
        matches!(self.effect, EFFECT_BREATHE | EFFECT_CYCLE)
    }
    pub fn color(&self) -> (u8, u8, u8) {
        (self.params[0], self.params[1], self.params[2])
    }
    /// 0–100 for breathing and colour cycle; `None` for other effects.
    pub fn brightness(&self) -> Option<u8> {
        match self.effect {
            EFFECT_BREATHE => Some(self.params[6]),
            EFFECT_CYCLE => Some(self.params[7]),
            _ => None,
        }
    }
    pub fn period_ms(&self) -> u16 {
        match self.effect {
            EFFECT_BREATHE => u16::from_be_bytes([self.params[3], self.params[4]]),
            EFFECT_CYCLE => u16::from_be_bytes([self.params[5], self.params[6]]),
            _ => 0,
        }
    }

    /// A new light for `effect`, keeping colour/brightness/period from `self` where they apply.
    pub fn with_effect(&self, effect: u16) -> Light {
        if effect == self.effect {
            return self.clone();
        }
        let color = if self.uses_color() { self.color() } else { (0x61, 0xD6, 0xFF) };
        let bright = self.brightness().filter(|b| *b > 0).unwrap_or(100);
        build_light(effect, color, bright, 0)
    }

    /// Same effect with another colour. Other bytes (period, waveform...) are kept as read.
    pub fn with_color(&self, c: (u8, u8, u8)) -> Light {
        let mut l = self.clone();
        if l.uses_color() {
            l.params[0] = c.0;
            l.params[1] = c.1;
            l.params[2] = c.2;
        }
        l
    }

    /// Same effect with another brightness (0–100). Other bytes are kept as read.
    pub fn with_brightness(&self, b: u8) -> Light {
        let mut l = self.clone();
        match l.effect {
            EFFECT_BREATHE => l.params[6] = b.min(100),
            EFFECT_CYCLE => l.params[7] = b.min(100),
            _ => {}
        }
        l
    }

    /// The bytes that matter for this effect (used to compare written vs read back).
    pub fn significant(&self) -> Vec<u8> {
        let p = &self.params;
        match self.effect {
            EFFECT_STATIC => p[0..3].to_vec(),
            EFFECT_BREATHE => [&p[0..5], &p[6..7]].concat(),
            EFFECT_CYCLE => p[5..8].to_vec(),
            _ => vec![],
        }
    }

    pub fn same_as(&self, other: &Light) -> bool {
        self.effect == other.effect && self.significant() == other.significant()
    }
}

/// Encodes the 10-byte effect block (layout per g733-control lights.go, MIT).
pub fn build_light(effect: u16, color: (u8, u8, u8), brightness: u8, period_ms: u16) -> Light {
    let mut p = [0u8; 10];
    let bright = brightness.min(100);
    let period = if period_ms == 0 {
        if effect == EFFECT_CYCLE { 10000 } else { 4000 }
    } else {
        period_ms
    };
    match effect {
        EFFECT_STATIC => {
            p[0] = color.0;
            p[1] = color.1;
            p[2] = color.2;
        }
        EFFECT_BREATHE => {
            p[0] = color.0;
            p[1] = color.1;
            p[2] = color.2;
            p[3..5].copy_from_slice(&period.to_be_bytes());
            p[5] = 0;
            p[6] = bright;
        }
        EFFECT_CYCLE => {
            p[5..7].copy_from_slice(&period.to_be_bytes());
            p[7] = bright;
        }
        _ => {}
    }
    Light { effect, params: p }
}

pub fn effect_name(id: u16) -> String {
    match id {
        EFFECT_OFF => "Isključeno".into(),
        EFFECT_STATIC => "Stalno".into(),
        EFFECT_BREATHE => "Disanje".into(),
        EFFECT_CYCLE => "Izmjena boja".into(),
        n => format!("Efekt 0x{n:04X}"),
    }
}

/// Everything read from the headset. `None` = this part could not be read (see `notes`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct G733State {
    pub eq_info: Option<EqInfo>,
    pub eq: Option<Vec<i8>>,
    pub sidetone: Option<u8>,
    /// Minutes of idle before power-off; 0 = never.
    pub auto_off: Option<u8>,
    pub zones: Vec<Zone>,
    /// (zone index, light)
    pub lights: Vec<(u8, Light)>,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl G733State {
    pub fn light(&self, zone: u8) -> Option<&Light> {
        self.lights.iter().find(|(z, _)| *z == zone).map(|(_, l)| l)
    }
    pub fn zone(&self, zone: u8) -> Option<&Zone> {
        self.zones.iter().find(|z| z.index == zone)
    }
    /// The state once `changes` (sent or waiting) are on the headset.
    pub fn with_changes<'a>(mut self, changes: impl IntoIterator<Item = &'a Change>) -> Self {
        for c in changes {
            match c {
                Change::Eq(g) if self.eq.is_some() => self.eq = Some(g.clone()),
                Change::Sidetone(v) if self.sidetone.is_some() => self.sidetone = Some(*v),
                Change::AutoOff(m) if self.auto_off.is_some() => self.auto_off = Some(*m),
                Change::Light { zone, light, .. } => {
                    if let Some((_, l)) = self.lights.iter_mut().find(|(z, _)| z == zone) {
                        *l = light.clone();
                    }
                }
                _ => {}
            }
        }
        self
    }

    /// The changes that bring a headset to this state (lighting not stored permanently).
    pub fn as_changes(&self) -> Vec<Change> {
        let mut changes = Vec::new();
        if let Some(g) = &self.eq {
            changes.push(Change::Eq(g.clone()));
        }
        if let Some(v) = self.sidetone {
            changes.push(Change::Sidetone(v));
        }
        if let Some(m) = self.auto_off {
            changes.push(Change::AutoOff(m));
        }
        for (z, l) in &self.lights {
            changes.push(Change::Light { zone: *z, light: l.clone(), persist: false });
        }
        changes
    }

    /// All parts present, with effects that can be written back: required for the first backup.
    pub fn complete(&self) -> bool {
        // The G733 always has light zones: none means that they could not be read.
        self.eq.is_some()
            && self.sidetone.is_some()
            && self.auto_off.is_some()
            && !self.zones.is_empty()
            && self.zones.iter().all(|z| self.light(z.index).is_some_and(|l| z.supports(l.effect)))
    }

    /// This state (a first copy) has the part that `c` replaces, so it can be brought back.
    pub fn covers(&self, c: &Change) -> bool {
        match c {
            Change::Eq(_) => self.eq.is_some(),
            Change::Sidetone(_) => self.sidetone.is_some(),
            Change::AutoOff(_) => self.auto_off.is_some(),
            Change::Light { zone, .. } => self.light(*zone).is_some(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    /// The receiver is not plugged in (no hidraw node for 046d:0ab5).
    NotConnected,
    /// The receiver is there but the headset does not answer (switched off / out of range).
    Offline(String),
    /// The other LHub process keeps the headset.
    Busy,
    Other(String),
}

impl ReadError {
    pub fn text(&self) -> String {
        match self {
            ReadError::NotConnected => "USB prijemnik slušalica G733 (046d:0ab5) nije pronađen.".into(),
            ReadError::Offline(d) => format!("Slušalice su ugašene ili izvan dometa ({d})."),
            ReadError::Busy => crate::headset::BUSY.into(),
            ReadError::Other(e) => format!("Slušalice ne odgovaraju ispravno: {e}"),
        }
    }
}

fn read_err(e: HidppError) -> ReadError {
    if e.means_offline() {
        ReadError::Offline(e.text())
    } else {
        ReadError::Other(e.text())
    }
}

/// Opens the G733 receiver's hidraw node.
pub fn open_real() -> Result<Hidpp<crate::hidpp::Hidraw>, ReadError> {
    open_nodes(crate::hidpp::find_hidraw(VENDOR_ID, PRODUCT_ID))
}

/// Opens the first of `nodes` that opens, holding the headset lock.
pub fn open_nodes(nodes: Vec<PathBuf>) -> Result<Hidpp<crate::hidpp::Hidraw>, ReadError> {
    let mut last = ReadError::NotConnected;
    if nodes.is_empty() {
        return Err(last);
    }
    // Held by the session, so the window and `lhub --pozadina` never talk at the same time.
    let lock = crate::headset::lock_headset().map_err(|_| ReadError::Busy)?;
    for n in nodes {
        match crate::hidpp::Hidraw::open(&n) {
            Ok(mut h) => {
                h.lock = lock;
                return Ok(Hidpp::new(h));
            }
            Err(e) => last = ReadError::Other(format!("{}: {e}", n.display())),
        }
    }
    Err(last)
}

// ---------------------------------------------------------------------------
// Reading (read-only functions only)
// ---------------------------------------------------------------------------

pub fn read_eq_info<T: HidTransport>(h: &mut Hidpp<T>) -> Result<EqInfo, HidppError> {
    let r = h.call(FEATURE_EQUALIZER, 0x0, &[])?;
    let count = r[0] as usize;
    let range = r[1] as i8;
    let mut lo = r[3] as i8;
    let mut hi = r[4] as i8;
    if lo == 0 {
        lo = range.saturating_neg();
    }
    if hi == 0 {
        hi = range;
    }
    let mut bands = Vec::new();
    let mut start = 0;
    while start < count {
        let f = h.call(FEATURE_EQUALIZER, 0x1, &[start as u8])?;
        for b in 0..7.min(count - start) {
            let i = 1 + 2 * b;
            if i + 1 >= f.len() {
                break;
            }
            bands.push(u16::from_be_bytes([f[i], f[i + 1]]) as u32);
        }
        start += 7;
    }
    Ok(EqInfo { bands_hz: bands, min_db: lo, max_db: hi })
}

pub fn read_eq<T: HidTransport>(h: &mut Hidpp<T>, bands: usize) -> Result<Vec<i8>, HidppError> {
    let r = h.call(FEATURE_EQUALIZER, 0x2, &[0x00])?;
    Ok(r.iter().take(bands).map(|b| *b as i8).collect())
}

pub fn read_sidetone<T: HidTransport>(h: &mut Hidpp<T>) -> Result<u8, HidppError> {
    Ok(h.call(FEATURE_SIDETONE, 0x0, &[])?[0])
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Charge {
    Discharging,
    Charging,
    Full,
}

/// The charge state, from the measurement function (0) of 0x1F20; `None` for an unknown flag.
///
/// The reply is the voltage (two bytes, big-endian) and a flag byte: 0x01 discharging, 0x03
/// charging, 0x07 full. Source: Linux `drivers/hid/hid-logitech-hidpp.c`,
/// `hidpp20_map_adc_measurement_1f20`. HeadsetControl (`protocols/hidpp_protocol.hpp`) reads the
/// same bytes but only tells charging apart, so it reports a full headset as discharging.
pub fn read_charge<T: HidTransport>(h: &mut Hidpp<T>) -> Result<Option<Charge>, HidppError> {
    Ok(match h.call(FEATURE_POWER, 0x0, &[])?[2] {
        0x01 => Some(Charge::Discharging),
        0x03 => Some(Charge::Charging),
        0x07 => Some(Charge::Full),
        _ => None,
    })
}

pub fn read_auto_off<T: HidTransport>(h: &mut Hidpp<T>) -> Result<u8, HidppError> {
    Ok(h.call(FEATURE_POWER, 0x1, &[])?[0])
}

pub fn read_zones<T: HidTransport>(h: &mut Hidpp<T>) -> Result<Vec<Zone>, HidppError> {
    let r = h.call(FEATURE_LEDS, 0x0, &[])?;
    let mut zones = Vec::new();
    for z in 0..r[0].min(8) {
        let zi = h.call(FEATURE_LEDS, 0x1, &[z, 0xFF, 0x00])?;
        let mut effects = Vec::new();
        for e in 0..zi[3].min(16) {
            let ei = h.call(FEATURE_LEDS, 0x2, &[z, e, 0x00])?;
            effects.push(ZoneEffect { slot: e, id: u16::from_be_bytes([ei[2], ei[3]]) });
        }
        zones.push(Zone { index: z, location: u16::from_be_bytes([zi[1], zi[2]]), effects });
    }
    Ok(zones)
}

pub fn read_light<T: HidTransport>(h: &mut Hidpp<T>, zone: &Zone) -> Result<Light, HidppError> {
    let r = h.call(FEATURE_LEDS, 0xE, &[zone.index])?;
    let slot = r[1];
    let effect = zone
        .effects
        .iter()
        .find(|e| e.slot == slot)
        .map(|e| e.id)
        .unwrap_or(0xFFFF);
    let mut params = [0u8; 10];
    params.copy_from_slice(&r[2..12]);
    Ok(Light { effect, params })
}

/// Reads everything. A headset that does not answer at all gives `Offline`; a single feature
/// that is missing only leaves that part empty with a note.
pub fn read_state<T: HidTransport>(h: &mut Hidpp<T>) -> Result<G733State, ReadError> {
    let mut s = G733State {
        eq_info: None,
        eq: None,
        sidetone: None,
        auto_off: None,
        zones: vec![],
        lights: vec![],
        notes: vec![],
    };
    // Sidetone first: if the headset is off this fails fast and nothing else is tried.
    match read_sidetone(h) {
        Ok(v) => s.sidetone = Some(v),
        Err(e) if e.means_offline() => return Err(read_err(e)),
        Err(e) => s.notes.push(format!("Vlastiti glas: {}", e.text())),
    }
    let part = |name: &str, e: HidppError, notes: &mut Vec<String>| -> Result<(), ReadError> {
        if e.means_offline() {
            return Err(read_err(e));
        }
        notes.push(format!("{name}: {}", e.text()));
        Ok(())
    };
    match read_eq_info(h) {
        Ok(info) => {
            match read_eq(h, info.bands_hz.len()) {
                Ok(g) => s.eq = Some(g),
                Err(e) => part("Ekvilizator", e, &mut s.notes)?,
            }
            s.eq_info = Some(info);
        }
        Err(e) => part("Ekvilizator", e, &mut s.notes)?,
    }
    match read_auto_off(h) {
        Ok(v) => s.auto_off = Some(v),
        Err(e) => part("Gašenje nakon mirovanja", e, &mut s.notes)?,
    }
    match read_zones(h) {
        Ok(zones) => {
            for z in &zones {
                match read_light(h, z) {
                    Ok(l) => s.lights.push((z.index, l)),
                    Err(e) => part(&format!("Rasvjeta ({})", zone_name(z)), e, &mut s.notes)?,
                }
            }
            s.zones = zones;
        }
        Err(e) => part("Rasvjeta", e, &mut s.notes)?,
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Eq(Vec<i8>),
    Sidetone(u8),
    AutoOff(u8),
    /// `persist` = store in the headset's memory (only the "Spremi u slušalice" button).
    Light { zone: u8, light: Light, persist: bool },
}

impl Change {
    pub fn describe(&self, s: &G733State) -> String {
        match self {
            Change::Eq(g) => format!("Ekvilizator: {}", eq_text(g)),
            Change::Sidetone(v) => format!("Vlastiti glas: {v}"),
            Change::AutoOff(m) => format!("Gašenje nakon mirovanja: {}", auto_off_text(*m)),
            Change::Light { zone, light, persist } => format!(
                "Rasvjeta ({}): {}{}",
                s.zone(*zone).map(zone_name).unwrap_or_else(|| format!("zona {zone}")),
                light_text(light),
                if *persist { " — spremljeno u slušalice" } else { "" }
            ),
        }
    }
}

pub fn eq_text(g: &[i8]) -> String {
    g.iter().map(|v| if *v > 0 { format!("+{v}") } else { v.to_string() }).collect::<Vec<_>>().join(" ")
}

pub fn auto_off_text(m: u8) -> String {
    match m {
        0 => "nikad".into(),
        60 => "1 h".into(),
        m => format!("{m} min"),
    }
}

pub fn light_text(l: &Light) -> String {
    let mut t = effect_name(l.effect);
    if l.uses_color() {
        let c = l.color();
        t.push_str(&format!(" #{:02X}{:02X}{:02X}", c.0, c.1, c.2));
    }
    if let Some(b) = l.brightness() {
        t.push_str(&format!(" {b}%"));
    }
    t
}

/// Sends one change without any checks (used by `apply` and `restore`).
pub fn write_change<T: HidTransport>(h: &mut Hidpp<T>, s: &G733State, c: &Change) -> Result<(), String> {
    match c {
        Change::Eq(g) => {
            let info = s.eq_info.as_ref().ok_or("ekvilizator nije pročitan")?;
            if g.len() != info.bands_hz.len() {
                return Err(format!("ekvilizator ima {} pojaseva, a zadano je {}", info.bands_hz.len(), g.len()));
            }
            let mut p = vec![0x02];
            p.extend(g.iter().map(|v| (*v).clamp(info.min_db, info.max_db) as u8));
            h.call(FEATURE_EQUALIZER, 0x3, &p).map_err(|e| e.text())?;
        }
        Change::Sidetone(v) => {
            if *v > SIDETONE_MAX {
                return Err(format!("vlastiti glas mora biti 0–{SIDETONE_MAX}"));
            }
            h.call(FEATURE_SIDETONE, 0x1, &[*v]).map_err(|e| e.text())?;
        }
        Change::AutoOff(m) => {
            h.call(FEATURE_POWER, 0x2, &[*m]).map_err(|e| e.text())?;
        }
        Change::Light { zone, light, persist } => {
            let z = s.zone(*zone).ok_or("zona ne postoji")?;
            let slot = z
                .slot_of(light.effect)
                .ok_or_else(|| format!("zona {} ne podržava {}", zone_name(z), effect_name(light.effect)))?;
            let mut p = vec![*zone, slot];
            p.extend_from_slice(&light.params);
            p.push(if *persist { 1 } else { 0 });
            h.call(FEATURE_LEDS, 0x3, &p).map_err(|e| e.text())?;
        }
    }
    Ok(())
}

/// Differences between what should be on the headset and what it reports.
pub fn compare(c: &Change, after: &G733State) -> Option<String> {
    match c {
        Change::Eq(g) => {
            let Some(info) = after.eq_info.as_ref() else {
                return Some("Ekvilizator se nakon zapisivanja ne može pročitati.".into());
            };
            let want: Vec<i8> = g.iter().map(|v| (*v).clamp(info.min_db, info.max_db)).collect();
            match &after.eq {
                Some(got) if *got == want => None,
                Some(got) => Some(format!("Ekvilizator: trebalo je {}, slušalice javljaju {}", eq_text(&want), eq_text(got))),
                None => Some("Ekvilizator se nakon zapisivanja ne može pročitati.".into()),
            }
        }
        Change::Sidetone(v) => match after.sidetone {
            Some(got) if got == *v => None,
            Some(got) => Some(format!("Vlastiti glas: trebalo je {v}, slušalice javljaju {got}")),
            None => Some("Vlastiti glas se nakon zapisivanja ne može pročitati.".into()),
        },
        Change::AutoOff(m) => match after.auto_off {
            Some(got) if got == *m => None,
            Some(got) => Some(format!(
                "Gašenje: trebalo je {}, slušalice javljaju {}",
                auto_off_text(*m),
                auto_off_text(got)
            )),
            None => Some("Gašenje nakon mirovanja se ne može pročitati.".into()),
        },
        Change::Light { zone, light, .. } => match after.light(*zone) {
            Some(got) if got.same_as(light) => None,
            Some(got) => Some(format!(
                "Rasvjeta ({}): trebalo je {}, slušalice javljaju {}",
                after.zone(*zone).map(zone_name).unwrap_or_default(),
                light_text(light),
                light_text(got)
            )),
            None => Some("Rasvjeta se nakon zapisivanja ne može pročitati.".into()),
        },
    }
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub done: Vec<String>,
    pub error: Option<String>,
    pub mismatches: Vec<String>,
    pub first_copy_created: Option<PathBuf>,
    /// State read back after writing (or the last good read).
    pub state: Option<G733State>,
    pub offline: bool,
}

impl Outcome {
    pub fn ok(&self) -> bool {
        self.error.is_none() && self.mismatches.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadsetBackup {
    pub format: u32,
    pub saved_at_unix: u64,
    pub note: String,
    pub state: G733State,
}

pub fn first_copy_path(dir: &Path) -> PathBuf {
    dir.join(HEADSET_FIRST_COPY)
}

pub fn load_first_copy(dir: &Path) -> Result<Option<HeadsetBackup>, String> {
    let path = first_copy_path(dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Prva kopija slušalica se ne može pročitati: {e}")),
    };
    let b: HeadsetBackup = serde_json::from_str(&text)
        .map_err(|e| format!("Prva kopija slušalica je oštećena ({}): {e}", path.display()))?;
    if b.format != COPY_FORMAT {
        return Err(format!("Prva kopija slušalica ima nepoznat oblik ({}).", b.format));
    }
    Ok(Some(b))
}

/// Saves the first headset backup once. An existing copy is never replaced.
pub fn ensure_first_copy(dir: &Path, s: &G733State) -> Result<Option<PathBuf>, String> {
    if load_first_copy(dir)?.is_some() {
        return Ok(None);
    }
    if !s.complete() {
        return Err("Stanje slušalica nije pročitano u cijelosti, pa se kopija ne može spremiti.".into());
    }
    let b = HeadsetBackup {
        format: COPY_FORMAT,
        saved_at_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        note: "Postavke slušalica G733 prije prvog zapisivanja (LHub). Ne mijenjaj ručno.".into(),
        state: s.clone(),
    };
    let text = serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?;
    crate::backup::write_once(dir, HEADSET_FIRST_COPY, &text)?;
    match load_first_copy(dir)? {
        Some(back) if back.state == *s => Ok(Some(first_copy_path(dir))),
        _ => Err("Spremljena kopija slušalica se ne podudara.".into()),
    }
}

fn read_or_outcome<T: HidTransport>(h: &mut Hidpp<T>, out: &mut Outcome, what: &str) -> Option<G733State> {
    match read_state(h) {
        Ok(s) => Some(s),
        Err(e) => {
            out.offline = matches!(e, ReadError::Offline(_));
            out.error = Some(format!("{} {what}", e.text()));
            None
        }
    }
}

/// Writes one change: read, first backup, write, read again, compare.
pub fn apply<T: HidTransport>(h: &mut Hidpp<T>, backup_dir: &Path, change: &Change) -> Outcome {
    let mut out = Outcome::default();
    let Some(before) = read_or_outcome(h, &mut out, "Ništa nije zapisano.") else { return out };
    let copy = ensure_first_copy(backup_dir, &before).and_then(|created| match load_first_copy(backup_dir)? {
        Some(b) if b.state.covers(change) => Ok(created),
        Some(_) => Err(format!(
            "Prva kopija slušalica ({}) nema ovu postavku, pa se poslije ne bi mogla vratiti.",
            first_copy_path(backup_dir).display()
        )),
        None => Err("Prva kopija slušalica je nestala.".into()),
    });
    match copy {
        Ok(created) => out.first_copy_created = created,
        Err(e) => {
            out.error = Some(format!("{e} Ništa nije zapisano."));
            out.state = Some(before);
            return out;
        }
    }
    out.done.push(change.describe(&before));
    if let Err(e) = write_change(h, &before, change) {
        out.error = Some(format!("Zapisivanje nije uspjelo: {e}"));
    }
    match read_state(h) {
        Ok(after) => {
            if let Some(m) = compare(change, &after) {
                out.mismatches.push(m);
            }
            out.state = Some(after);
        }
        Err(e) => {
            out.offline = matches!(e, ReadError::Offline(_));
            out.mismatches.push(format!("Nakon zapisivanja: {}", e.text()));
        }
    }
    out
}

/// "Vrati prvu kopiju" for the headset: writes everything from the first headset backup
/// (lighting not stored permanently), then reads back and compares.
pub fn restore<T: HidTransport>(h: &mut Hidpp<T>, backup_dir: &Path) -> Outcome {
    let mut out = Outcome::default();
    let saved = match load_first_copy(backup_dir) {
        Ok(Some(b)) => b.state,
        Ok(None) => {
            out.error = Some("Prva kopija slušalica ne postoji — na slušalice još ništa nije zapisano.".into());
            return out;
        }
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    let Some(before) = read_or_outcome(h, &mut out, "Ništa nije vraćeno.") else { return out };
    let changes = saved.as_changes();
    let mut errors = Vec::new();
    for c in &changes {
        match write_change(h, &before, c) {
            Ok(()) => out.done.push(c.describe(&before)),
            Err(e) => {
                errors.push(format!("Nije vraćeno „{}”: {e}.", c.describe(&before)));
                // One part must not hold the others back, unless the headset is gone.
                if matches!(read_sidetone(h), Err(e) if e.means_offline()) {
                    errors.push("Vraćanje je stalo jer se slušalice više ne javljaju.".into());
                    break;
                }
            }
        }
    }
    if !errors.is_empty() {
        out.error = Some(errors.join("\n"));
    }
    match read_state(h) {
        Ok(after) => {
            out.mismatches = changes.iter().filter_map(|c| compare(c, &after)).collect();
            out.state = Some(after);
        }
        Err(e) => {
            out.offline = matches!(e, ReadError::Offline(_));
            out.mismatches.push(format!("Nakon vraćanja: {}", e.text()));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Equalizer presets
// ---------------------------------------------------------------------------

/// 10-band curves from g733-control eq.go (MIT): Flat, Bass Boost, FPS/Footsteps, Cinema.
pub const PRESETS: [(&str, [i8; 10]); 4] = [
    ("Ravno", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Bas", [7, 6, 4, 2, 0, 0, 0, 0, 0, 0]),
    ("Koraci", [-4, -3, -2, -1, 0, 2, 4, 5, 4, 2]),
    ("Film", [5, 4, 2, 0, -1, 0, 1, 2, 3, 3]),
];

/// A 10-point curve adapted to `info` (band count and dB range).
pub fn preset_gains(curve: &[i8], info: &EqInfo) -> Vec<i8> {
    let n = info.bands_hz.len();
    (0..n)
        .map(|i| curve.get(i * curve.len() / n.max(1)).copied().unwrap_or(0).clamp(info.min_db, info.max_db))
        .collect()
}

/// Index in `PRESETS` that equals `gains`, if any.
pub fn matching_preset(gains: &[i8], info: &EqInfo) -> Option<usize> {
    PRESETS.iter().position(|(_, c)| preset_gains(c, info) == gains)
}

/// The person's own curve ("Moj"), kept next to the backups. Overwritten when they change it.
pub fn load_my_eq(dir: &Path) -> Option<Vec<i8>> {
    let t = std::fs::read_to_string(dir.join(MY_EQ_FILE)).ok()?;
    serde_json::from_str(&t).ok()
}

pub fn save_my_eq(dir: &Path, g: &[i8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{MY_EQ_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_string(g).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(MY_EQ_FILE)).map_err(|e| e.to_string())
}

pub fn band_label(hz: u32) -> String {
    if hz >= 1000 {
        if hz.is_multiple_of(1000) {
            format!("{}k", hz / 1000)
        } else {
            format!("{:.1}k", hz as f32 / 1000.0)
        }
    } else {
        hz.to_string()
    }
}
