//! Mouse backend: reads the G502 HERO state from ratbagd over D-Bus.
//!
//! Reading only calls `org.freedesktop.DBus.Properties.GetAll`. `Commit`, `SetActive` and
//! `Properties.Set` are behind a separate trait (`RatbagBus`), so the read path stays simple.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const RATBAG_DEST: &str = "org.freedesktop.ratbag1";
pub const RATBAG_ROOT: &str = "/org/freedesktop/ratbag1";
const IFACE_MANAGER: &str = "org.freedesktop.ratbag1.Manager";
const IFACE_DEVICE: &str = "org.freedesktop.ratbag1.Device";
const IFACE_PROFILE: &str = "org.freedesktop.ratbag1.Profile";
const IFACE_RESOLUTION: &str = "org.freedesktop.ratbag1.Resolution";
const IFACE_BUTTON: &str = "org.freedesktop.ratbag1.Button";
const IFACE_LED: &str = "org.freedesktop.ratbag1.Led";

/// ratbag special actions are encoded as this plus a number.
pub const SPECIAL_BASE: u32 = 1 << 30;
/// ratbagd model string prefix of the G502 HERO (USB 046d:c08b).
pub const G502_MODEL_PREFIX: &str = "usb:046d:c08b";

/// A D-Bus property value, decoupled from zbus so fake buses are easy to build in tests.
#[derive(Debug, Clone, PartialEq)]
pub enum PropValue {
    /// Only used when writing: a value that must be wrapped in an extra variant.
    Variant(Box<PropValue>),
    U32(u32),
    I32(i32),
    Bool(bool),
    Str(String),
    Path(String),
    Array(Vec<PropValue>),
    Struct(Vec<PropValue>),
    Other(String),
}

pub type Props = HashMap<String, PropValue>;

#[derive(Debug, Clone, PartialEq)]
pub enum BusError {
    /// The system bus works but ratbagd is not running / not installed.
    ServiceMissing,
    /// The system bus itself could not be reached.
    NoBus(String),
    /// A call failed or returned something unexpected.
    Call(String),
}

/// Minimal read-only view of ratbagd. Implemented by the real system bus and by test fakes.
pub trait PropertyBus {
    fn get_all(&self, path: &str, iface: &str) -> Result<Props, BusError>;
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum MouseStatus {
    Ready(Mouse),
    /// ratbagd runs but does not list a G502 HERO.
    NotConnected,
    /// ratbagd (or the system bus) is not available.
    ServiceUnavailable(String),
    /// The device is listed but did not answer properly.
    Error(String),
}

impl MouseStatus {
    /// ratbagd could not be asked for its devices.
    pub fn unavailable(e: BusError) -> MouseStatus {
        MouseStatus::ServiceUnavailable(match e {
            BusError::ServiceMissing => "Usluga ratbagd ne radi.".into(),
            BusError::NoBus(e) => format!("Sistemska sabirnica nije dostupna: {e}"),
            BusError::Call(e) => format!("ratbagd ne odgovara: {e}"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mouse {
    /// ratbagd object path (changes between plug-ins; never trusted from a backup).
    #[serde(default)]
    pub path: String,
    pub name: String,
    pub model: String,
    pub firmware: String,
    pub profiles: Vec<Profile>,
    /// Profiles whose values ratbagd holds but did not (surely) write to the mouse (`IsDirty`):
    /// a write that stopped or failed, or another program. What is read for them may not be what
    /// the mouse has. Never saved to a backup.
    #[serde(skip)]
    pub unwritten: Vec<u32>,
}

impl Mouse {
    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.active)
    }

    /// The profile with this index (its number, not its place in the list).
    pub fn profile(&self, index: u32) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.index == index)
    }

    pub fn profile_mut(&mut self, index: u32) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.index == index)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub path: String,
    pub index: u32,
    pub name: String,
    pub active: bool,
    pub disabled: bool,
    /// Report rate in Hz; `None` when the device reports 0 (unknown).
    pub report_rate: Option<u32>,
    pub report_rates: Vec<u32>,
    pub resolutions: Vec<Resolution>,
    pub buttons: Vec<Button>,
    pub leds: Vec<Led>,
}

/// A DPI level, a button or a light by its index.
impl Profile {
    pub fn level(&self, index: u32) -> Option<&Resolution> {
        self.resolutions.iter().find(|x| x.index == index)
    }

    pub fn level_mut(&mut self, index: u32) -> Option<&mut Resolution> {
        self.resolutions.iter_mut().find(|x| x.index == index)
    }

    pub fn button(&self, index: u32) -> Option<&Button> {
        self.buttons.iter().find(|x| x.index == index)
    }

    pub fn button_mut(&mut self, index: u32) -> Option<&mut Button> {
        self.buttons.iter_mut().find(|x| x.index == index)
    }

    pub fn led(&self, index: u32) -> Option<&Led> {
        self.leds.iter().find(|x| x.index == index)
    }

    pub fn led_mut(&mut self, index: u32) -> Option<&mut Led> {
        self.leds.iter_mut().find(|x| x.index == index)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Dpi {
    Single(u32),
    Xy(u32, u32),
}

impl Dpi {
    pub fn label(&self) -> String {
        match self {
            Dpi::Single(d) => d.to_string(),
            Dpi::Xy(x, y) if x == y => x.to_string(),
            Dpi::Xy(x, y) => format!("{x}×{y}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    #[serde(default)]
    pub path: String,
    pub index: u32,
    pub dpi: Dpi,
    /// DPI values the mouse accepts for this level.
    #[serde(default)]
    pub supported: Vec<u32>,
    pub active: bool,
    pub default: bool,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MacroEvent {
    Press(u32),
    Release(u32),
    Wait(u32),
    Other(u32, u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Mapping {
    None,
    Button(u32),
    Special(u32),
    Key(u32),
    Macro(Vec<MacroEvent>),
    Unknown(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    #[serde(default)]
    pub path: String,
    pub index: u32,
    pub mapping: Mapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LedMode {
    Off,
    On,
    Cycle,
    Breathing,
    Unknown(u32),
}

impl LedMode {
    /// ratbagd's number of this mode.
    pub fn code(self) -> u32 {
        match self {
            LedMode::Off => 0,
            LedMode::On => 1,
            LedMode::Cycle => 2,
            LedMode::Breathing => 3,
            LedMode::Unknown(n) => n,
        }
    }

    pub fn from_code(code: u32) -> LedMode {
        match code {
            0 => LedMode::Off,
            1 => LedMode::On,
            2 => LedMode::Cycle,
            3 => LedMode::Breathing,
            n => LedMode::Unknown(n),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Led {
    #[serde(default)]
    pub path: String,
    pub index: u32,
    pub mode: LedMode,
    /// Mode numbers the LED accepts (0 off, 1 on, 2 cycle, 3 breathing).
    #[serde(default)]
    pub modes: Vec<u32>,
    pub color: (u8, u8, u8),
    pub brightness: u32,
    pub duration_ms: u32,
}

// What a full read of a G502 HERO holds.
const PROFILES: usize = 5;
const LEVELS: usize = 5;
const BUTTONS: usize = 11;
const LEDS: usize = 2;

impl Mouse {
    /// Every profile with all its levels, buttons and lights; a partial read or file is not.
    pub fn complete(&self) -> bool {
        self.profiles.len() == PROFILES
            && self.profiles.iter().all(|p| p.resolutions.len() == LEVELS && p.buttons.len() == BUTTONS && p.leds.len() == LEDS)
    }

    /// Equal apart from the object paths, which change with the hidraw number after replugging.
    pub fn same_settings(&self, other: &Mouse) -> bool {
        let strip = |m: &Mouse| {
            let mut m = m.clone();
            m.path.clear();
            for p in &mut m.profiles {
                p.path.clear();
                p.resolutions.iter_mut().for_each(|r| r.path.clear());
                p.buttons.iter_mut().for_each(|b| b.path.clear());
                p.leds.iter_mut().for_each(|l| l.path.clear());
            }
            m
        };
        strip(self) == strip(other)
    }

    /// Takes the object paths of `fresh`, which has the same settings.
    pub fn take_paths_from(&mut self, fresh: &Mouse) {
        self.path.clone_from(&fresh.path);
        for (p, f) in self.profiles.iter_mut().zip(&fresh.profiles) {
            p.path.clone_from(&f.path);
            p.resolutions.iter_mut().zip(&f.resolutions).for_each(|(a, b)| a.path.clone_from(&b.path));
            p.buttons.iter_mut().zip(&f.buttons).for_each(|(a, b)| a.path.clone_from(&b.path));
            p.leds.iter_mut().zip(&f.leds).for_each(|(a, b)| a.path.clone_from(&b.path));
        }
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Reads the G502 HERO through ratbagd. Never writes anything.
pub fn read_mouse(bus: &dyn PropertyBus) -> MouseStatus {
    let manager = match bus.get_all(RATBAG_ROOT, IFACE_MANAGER) {
        Ok(p) => p,
        Err(e) => return MouseStatus::unavailable(e),
    };
    let devices = match paths(&manager, "Devices") {
        Ok(d) => d,
        Err(e) => return MouseStatus::Error(e),
    };
    for dev_path in devices {
        let dev = match bus.get_all(&dev_path, IFACE_DEVICE) {
            Ok(d) => d,
            // A device that vanished between listing and reading is skipped.
            Err(_) => continue,
        };
        let model = string(&dev, "Model").unwrap_or_default();
        if !model.starts_with(G502_MODEL_PREFIX) {
            continue;
        }
        return match read_device(bus, &dev_path, &dev) {
            Ok(m) => MouseStatus::Ready(m),
            Err(e) => MouseStatus::Error(e),
        };
    }
    MouseStatus::NotConnected
}

fn read_device(bus: &dyn PropertyBus, dev_path: &str, dev: &Props) -> Result<Mouse, String> {
    let mut profiles = Vec::new();
    let mut unwritten = Vec::new();
    for p in paths(dev, "Profiles")? {
        let props = bus.get_all(&p, IFACE_PROFILE).map_err(err_text)?;
        let profile = read_profile(bus, &p, &props)?;
        if bool_(&props, "IsDirty").unwrap_or(false) {
            unwritten.push(profile.index);
        }
        profiles.push(profile);
    }
    profiles.sort_by_key(|p| p.index);
    Ok(Mouse {
        path: dev_path.to_string(),
        name: string(dev, "Name")?,
        model: string(dev, "Model")?,
        firmware: string(dev, "FirmwareVersion").unwrap_or_default(),
        profiles,
        unwritten,
    })
}

fn read_profile(bus: &dyn PropertyBus, profile_path: &str, p: &Props) -> Result<Profile, String> {
    let mut resolutions = Vec::new();
    for path in paths(p, "Resolutions")? {
        let r = bus.get_all(&path, IFACE_RESOLUTION).map_err(err_text)?;
        resolutions.push(Resolution {
            supported: u32s(&r, "Resolutions"),
            path: path.clone(),
            index: u32_(&r, "Index")?,
            dpi: dpi(r.get("Resolution")).ok_or("Neispravan DPI")?,
            active: bool_(&r, "IsActive")?,
            default: bool_(&r, "IsDefault").unwrap_or(false),
            disabled: bool_(&r, "IsDisabled").unwrap_or(false),
        });
    }
    resolutions.sort_by_key(|r| r.index);

    let mut buttons = Vec::new();
    for path in paths(p, "Buttons")? {
        let b = bus.get_all(&path, IFACE_BUTTON).map_err(err_text)?;
        buttons.push(Button {
            path: path.clone(),
            index: u32_(&b, "Index")?,
            mapping: decode_mapping(b.get("Mapping")),
        });
    }
    buttons.sort_by_key(|b| b.index);

    let mut leds = Vec::new();
    for path in paths(p, "Leds")? {
        let l = bus.get_all(&path, IFACE_LED).map_err(err_text)?;
        leds.push(Led {
            path: path.clone(),
            modes: u32s(&l, "Modes"),
            index: u32_(&l, "Index")?,
            mode: LedMode::from_code(u32_(&l, "Mode")?),
            color: color(l.get("Color")),
            brightness: u32_(&l, "Brightness").unwrap_or(0),
            duration_ms: u32_(&l, "EffectDuration").unwrap_or(0),
        });
    }
    leds.sort_by_key(|l| l.index);

    let rate = u32_(p, "ReportRate").unwrap_or(0);
    Ok(Profile {
        path: profile_path.to_string(),
        index: u32_(p, "Index")?,
        name: string(p, "Name").unwrap_or_default(),
        active: bool_(p, "IsActive")?,
        disabled: bool_(p, "Disabled").unwrap_or(false),
        report_rate: (rate > 0).then_some(rate),
        report_rates: u32s(p, "ReportRates"),
        resolutions,
        buttons,
        leds,
    })
}

fn err_text(e: BusError) -> String {
    match e {
        BusError::ServiceMissing => "ratbagd je nestao tijekom čitanja".into(),
        BusError::NoBus(s) | BusError::Call(s) => s,
    }
}

fn missing(name: &str) -> String {
    format!("Nedostaje svojstvo {name}")
}

fn u32_(p: &Props, name: &str) -> Result<u32, String> {
    match p.get(name) {
        Some(PropValue::U32(v)) => Ok(*v),
        Some(PropValue::I32(v)) if *v >= 0 => Ok(*v as u32),
        _ => Err(missing(name)),
    }
}

fn bool_(p: &Props, name: &str) -> Result<bool, String> {
    match p.get(name) {
        Some(PropValue::Bool(v)) => Ok(*v),
        _ => Err(missing(name)),
    }
}

fn string(p: &Props, name: &str) -> Result<String, String> {
    match p.get(name) {
        Some(PropValue::Str(v)) => Ok(v.clone()),
        _ => Err(missing(name)),
    }
}

fn paths(p: &Props, name: &str) -> Result<Vec<String>, String> {
    match p.get(name) {
        Some(PropValue::Array(items)) => Ok(items
            .iter()
            .filter_map(|v| match v {
                PropValue::Path(s) | PropValue::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect()),
        _ => Err(missing(name)),
    }
}

fn u32s(p: &Props, name: &str) -> Vec<u32> {
    match p.get(name) {
        Some(PropValue::Array(items)) => items
            .iter()
            .filter_map(|v| if let PropValue::U32(x) = v { Some(*x) } else { None })
            .collect(),
        _ => Vec::new(),
    }
}

fn dpi(v: Option<&PropValue>) -> Option<Dpi> {
    match v? {
        PropValue::U32(d) => Some(Dpi::Single(*d)),
        PropValue::Struct(f) => match f.as_slice() {
            [PropValue::U32(x), PropValue::U32(y)] => Some(Dpi::Xy(*x, *y)),
            _ => None,
        },
        _ => None,
    }
}

fn color(v: Option<&PropValue>) -> (u8, u8, u8) {
    if let Some(PropValue::Struct(f)) = v {
        if let [PropValue::U32(r), PropValue::U32(g), PropValue::U32(b)] = f.as_slice() {
            return ((*r).min(255) as u8, (*g).min(255) as u8, (*b).min(255) as u8);
        }
    }
    (0, 0, 0)
}

/// Decodes a ratbagd `(uv)` button mapping.
pub fn decode_mapping(v: Option<&PropValue>) -> Mapping {
    let Some(PropValue::Struct(f)) = v else {
        return Mapping::Unknown(u32::MAX);
    };
    match f.as_slice() {
        [PropValue::U32(0), _] => Mapping::None,
        [PropValue::U32(1), PropValue::U32(b)] => Mapping::Button(*b),
        [PropValue::U32(2), PropValue::U32(s)] => Mapping::Special(*s),
        [PropValue::U32(3), PropValue::U32(k)] => Mapping::Key(*k),
        [PropValue::U32(4), PropValue::Array(events)] => Mapping::Macro(
            events
                .iter()
                .filter_map(|e| match e {
                    PropValue::Struct(ev) => match ev.as_slice() {
                        [PropValue::U32(1), PropValue::U32(k)] => Some(MacroEvent::Press(*k)),
                        [PropValue::U32(2), PropValue::U32(k)] => Some(MacroEvent::Release(*k)),
                        [PropValue::U32(3), PropValue::U32(ms)] => Some(MacroEvent::Wait(*ms)),
                        [PropValue::U32(t), PropValue::U32(v)] => Some(MacroEvent::Other(*t, *v)),
                        _ => None,
                    },
                    _ => None,
                })
                .collect(),
        ),
        [PropValue::U32(t), ..] => Mapping::Unknown(*t),
        _ => Mapping::Unknown(u32::MAX),
    }
}

// ---------------------------------------------------------------------------
// Real system bus
// ---------------------------------------------------------------------------

/// The real ratbagd connection on the system bus.
pub struct SystemBus {
    conn: zbus::blocking::Connection,
}

impl SystemBus {
    pub fn connect() -> Result<Self, BusError> {
        zbus::blocking::Connection::system()
            .map(|conn| SystemBus { conn })
            .map_err(|e| BusError::NoBus(e.to_string()))
    }
}

impl PropertyBus for SystemBus {
    fn get_all(&self, path: &str, iface: &str) -> Result<Props, BusError> {
        let reply = self
            .conn
            .call_method(
                Some(RATBAG_DEST),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(iface,),
            )
            .map_err(map_call_err)?;
        let map: HashMap<String, zbus::zvariant::OwnedValue> =
            reply.body().deserialize().map_err(|e| BusError::Call(e.to_string()))?;
        Ok(map.into_iter().map(|(k, v)| (k, convert(&v))).collect())
    }
}

fn convert(v: &zbus::zvariant::Value) -> PropValue {
    use zbus::zvariant::Value;
    match v {
        Value::U8(x) => PropValue::U32(*x as u32),
        Value::U16(x) => PropValue::U32(*x as u32),
        Value::U32(x) => PropValue::U32(*x),
        Value::I16(x) => PropValue::I32(*x as i32),
        Value::I32(x) => PropValue::I32(*x),
        Value::Bool(x) => PropValue::Bool(*x),
        Value::Str(s) => PropValue::Str(s.to_string()),
        Value::ObjectPath(p) => PropValue::Path(p.to_string()),
        Value::Array(a) => PropValue::Array(a.iter().map(convert).collect()),
        Value::Structure(s) => PropValue::Struct(s.fields().iter().map(convert).collect()),
        Value::Value(inner) => convert(inner),
        other => PropValue::Other(format!("{other:?}")),
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Write access to ratbagd. Only used by `edit::apply_*`, never by the read path.
pub trait RatbagBus: PropertyBus {
    fn set_property(&self, path: &str, iface: &str, name: &str, value: PropValue) -> Result<(), BusError>;
    /// Calls a method without arguments that returns `u` (SetActive, SetDefault, Commit).
    fn call_u32(&self, path: &str, iface: &str, method: &str) -> Result<u32, BusError>;
}

pub mod iface {
    pub const DEVICE: &str = super::IFACE_DEVICE;
    pub const PROFILE: &str = super::IFACE_PROFILE;
    pub const RESOLUTION: &str = super::IFACE_RESOLUTION;
    pub const BUTTON: &str = super::IFACE_BUTTON;
    pub const LED: &str = super::IFACE_LED;
}

fn map_call_err(e: zbus::Error) -> BusError {
    match &e {
        zbus::Error::MethodError(name, _, _)
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner" =>
        {
            BusError::ServiceMissing
        }
        _ => BusError::Call(e.to_string()),
    }
}

/// Converts our value tree into a D-Bus value. Arrays are only used for macros (`a(uu)`).
fn to_value(v: &PropValue) -> Result<zbus::zvariant::Value<'static>, BusError> {
    use zbus::zvariant::{StructureBuilder, Value};
    Ok(match v {
        PropValue::U32(x) => Value::U32(*x),
        PropValue::I32(x) => Value::I32(*x),
        PropValue::Bool(x) => Value::Bool(*x),
        PropValue::Str(s) => Value::from(s.clone()),
        PropValue::Variant(inner) => Value::Value(Box::new(to_value(inner)?)),
        PropValue::Struct(fields) => {
            let mut b = StructureBuilder::new();
            for f in fields {
                b = b.append_field(to_value(f)?);
            }
            Value::Structure(b.build().map_err(|e| BusError::Call(e.to_string()))?)
        }
        PropValue::Array(items) => {
            let mut pairs = Vec::new();
            for it in items {
                match it {
                    PropValue::Struct(f) => match f.as_slice() {
                        [PropValue::U32(a), PropValue::U32(b)] => pairs.push((*a, *b)),
                        _ => return Err(BusError::Call("nepodržan niz".into())),
                    },
                    _ => return Err(BusError::Call("nepodržan niz".into())),
                }
            }
            Value::from(pairs)
        }
        PropValue::Path(_) | PropValue::Other(_) => {
            return Err(BusError::Call("vrijednost se ne može zapisati".into()))
        }
    })
}

impl RatbagBus for SystemBus {
    fn set_property(&self, path: &str, iface: &str, name: &str, value: PropValue) -> Result<(), BusError> {
        let v = to_value(&value)?;
        self.conn
            .call_method(
                Some(RATBAG_DEST),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(iface, name, v),
            )
            .map(|_| ())
            .map_err(map_call_err)
    }

    fn call_u32(&self, path: &str, iface: &str, method: &str) -> Result<u32, BusError> {
        let reply = self
            .conn
            .call_method(Some(RATBAG_DEST), path, Some(iface), method, &())
            .map_err(map_call_err)?;
        reply.body().deserialize::<u32>().map_err(|e| BusError::Call(e.to_string()))
    }
}
