//! A fake ratbagd holding a G502 HERO in memory, used by the tests.
//!
//! It behaves like ratbagd 0.18: `Set` and `SetActive` change the daemon's working state and mark
//! the profile as having unwritten changes (`IsDirty`). `Commit` returns 0 at once, before
//! anything is written; the write finishes a little later and only then `IsDirty` turns false.
//! When the write fails, ratbagd keeps the new values in memory and `IsDirty` stays true.
//!
//! Step 4e: the profile and DPI level the mouse really uses (`real`) are kept apart from what
//! ratbagd remembers (`IsActive`), with ratbagd 0.18's faults: it never sees G7/G8/G9, it reads
//! the mouse's profile number (from 1) as an index (from 0) when it starts, and a finished
//! Commit puts the mouse on the profile and level ratbagd remembers. `FakeMouseHw` answers the
//! HID++ 0x8100 calls for `real` and records every call.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use crate::hidpp::HidTransport;

use crate::mouse::{
    self, BusError, Button, Dpi, Led, LedMode, MacroEvent, Mapping, Mouse, Profile, PropValue, PropertyBus,
    Props, RatbagBus, Resolution, RATBAG_ROOT,
};

/// Things that can go wrong on purpose.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Piper issue 1076: a single key (or one-key macro) written to a button comes back with
    /// this modifier added.
    pub add_modifier_to_keys: Option<u32>,
    /// The write to the mouse fails after `Commit` already returned 0: the new values stay in
    /// ratbagd's memory and `IsDirty` stays true.
    pub write_fails: bool,
    /// `Set` of this property name fails.
    pub fail_set: Option<String>,
    /// Every call fails as if ratbagd had stopped.
    pub gone: bool,
}

pub struct FakeRatbag {
    pub working: RefCell<Mouse>,
    /// What is really stored on the "mouse".
    pub committed: RefCell<Mouse>,
    /// Profiles with unwritten changes (`IsDirty`).
    pub dirty: RefCell<BTreeSet<u32>>,
    /// After `Commit`: profile reads left until the write to the mouse finishes.
    pub write_in_progress: Cell<Option<u32>>,
    pub faults: RefCell<Faults>,
    /// Every call, e.g. "GetAll /path iface", "Set /path Mapping type=4", "Call /path Commit".
    pub log: RefCell<Vec<String>>,
    /// What the mouse itself uses right now (shared with `FakeMouseHw`).
    pub real: Rc<RefCell<RealState>>,
}

/// The mouse's own state, apart from ratbagd's memory.
#[derive(Debug, Clone)]
pub struct RealState {
    /// Counted from 0.
    pub profile: u32,
    /// Counted from 0.
    pub level: u32,
    /// fn 2 answer: 1 = profiles from the mouse's memory.
    pub mode: u8,
    /// Default level of each profile (the mouse starts a profile on it).
    pub defaults: Vec<u32>,
    /// Every 0x8100 call: (function, first parameters).
    pub calls: Vec<(u8, Vec<u8>)>,
}

impl RealState {
    pub fn functions(&self) -> Vec<u8> {
        self.calls.iter().map(|(f, _)| *f).collect()
    }
    /// The switching calls only (fn 3 and fn 12) with their parameters.
    pub fn switches(&self) -> Vec<(u8, Vec<u8>)> {
        self.calls.iter().filter(|(f, _)| *f == 3 || *f == 12).cloned().collect()
    }
}

const DEV: &str = "hidraw0";
/// Profile reads after `Commit` until the fake write finishes.
const WRITE_READS: u32 = 6;

impl FakeRatbag {
    pub fn new(mut m: Mouse) -> Self {
        assign_paths(&mut m);
        let profile = m.profiles.iter().find(|p| p.active).map(|p| p.index).unwrap_or(0);
        let level = m
            .profiles
            .iter()
            .find(|p| p.index == profile)
            .and_then(|p| p.resolutions.iter().find(|r| r.active))
            .map(|r| r.index)
            .unwrap_or(0);
        let real = RealState { profile, level, mode: 1, defaults: defaults(&m), calls: Vec::new() };
        FakeRatbag {
            working: RefCell::new(m.clone()),
            committed: RefCell::new(m),
            dirty: RefCell::new(BTreeSet::new()),
            write_in_progress: Cell::new(None),
            faults: RefCell::new(Faults::default()),
            log: RefCell::new(Vec::new()),
            real: Rc::new(RefCell::new(real)),
        }
    }

    /// The mouse uses `profile`/`level` (from 0) while ratbagd still remembers what it had.
    pub fn with_real(self, profile: u32, level: u32) -> Self {
        {
            let mut r = self.real.borrow_mut();
            r.profile = profile;
            r.level = level;
        }
        self
    }

    /// A HID++ connection to this fake mouse.
    pub fn hw(&self) -> FakeMouseHw {
        FakeMouseHw::new(self.real.clone())
    }

    pub fn real_now(&self) -> (u32, u32) {
        let r = self.real.borrow();
        (r.profile, r.level)
    }

    /// G7/G8/G9 or the DPI buttons pressed on the mouse: only the mouse changes; ratbagd does
    /// not notice (as ratbagd 0.18).
    pub fn press_g_key(&self, f: impl FnOnce(&mut RealState)) {
        f(&mut self.real.borrow_mut());
    }

    /// ratbagd (re)starts and reads the active profile with its counting fault: the mouse's
    /// profile N (from 1) is taken as index N (from 0), i.e. one profile too far.
    pub fn restart_daemon(&self) {
        let (profile, level) = {
            let r = self.real.borrow();
            (r.profile + 1, r.level)
        };
        for m in [&mut *self.working.borrow_mut(), &mut *self.committed.borrow_mut()] {
            for p in &mut m.profiles {
                p.active = p.index == profile;
                for x in &mut p.resolutions {
                    x.active = p.index == profile && x.index == level;
                }
            }
        }
    }

    /// The mouse is unplugged and plugged in again: ratbagd forgets what it held and reads the mouse.
    pub fn replug(&self) {
        *self.working.borrow_mut() = self.committed.borrow().clone();
        self.dirty.borrow_mut().clear();
        self.write_in_progress.set(None);
    }

    pub fn writes(&self) -> Vec<String> {
        self.log.borrow().iter().filter(|l| !l.starts_with("GetAll")).cloned().collect()
    }

    /// Imitates pressing a DPI or profile button on the mouse itself.
    pub fn press_hardware(&self, f: impl Fn(&mut Mouse)) {
        f(&mut self.working.borrow_mut());
        f(&mut self.committed.borrow_mut());
    }
}

fn defaults(m: &Mouse) -> Vec<u32> {
    m.profiles
        .iter()
        .map(|p| p.resolutions.iter().find(|r| r.default).map(|r| r.index).unwrap_or(0))
        .collect()
}

pub fn assign_paths(m: &mut Mouse) {
    let base = RATBAG_ROOT;
    m.path = format!("{base}/device/{DEV}");
    for p in &mut m.profiles {
        let pi = p.index;
        p.path = format!("{base}/profile/{DEV}/p{pi}");
        for r in &mut p.resolutions {
            r.path = format!("{base}/resolution/{DEV}/p{pi}/r{}", r.index);
        }
        for b in &mut p.buttons {
            b.path = format!("{base}/button/{DEV}/p{pi}/b{}", b.index);
        }
        for l in &mut p.leds {
            l.path = format!("{base}/led/{DEV}/p{pi}/l{}", l.index);
        }
    }
}

fn unwrap(v: &PropValue) -> &PropValue {
    match v {
        PropValue::Variant(inner) => unwrap(inner),
        other => other,
    }
}

fn strip_variants(v: &PropValue) -> PropValue {
    match v {
        PropValue::Variant(inner) => strip_variants(inner),
        PropValue::Struct(f) => PropValue::Struct(f.iter().map(strip_variants).collect()),
        PropValue::Array(a) => PropValue::Array(a.iter().map(strip_variants).collect()),
        other => other.clone(),
    }
}

fn u(v: u32) -> PropValue {
    PropValue::U32(v)
}

fn paths<'a>(it: impl Iterator<Item = &'a String>) -> PropValue {
    PropValue::Array(it.map(|p| PropValue::Path(p.clone())).collect())
}

fn mapping_prop(m: &Mapping) -> PropValue {
    let (t, payload) = match m {
        Mapping::None => (0, u(0)),
        Mapping::Button(b) => (1, u(*b)),
        Mapping::Special(s) => (2, u(*s)),
        Mapping::Key(k) => (3, u(*k)),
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
                        PropValue::Struct(vec![u(a), u(b)])
                    })
                    .collect(),
            ),
        ),
        Mapping::Unknown(t) => (*t, u(0)),
    };
    PropValue::Struct(vec![u(t), payload])
}

fn led_code(m: LedMode) -> u32 {
    match m {
        LedMode::Off => 0,
        LedMode::On => 1,
        LedMode::Cycle => 2,
        LedMode::Breathing => 3,
        LedMode::Unknown(n) => n,
    }
}

fn props(items: Vec<(&str, PropValue)>) -> Props {
    items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

impl FakeRatbag {
    fn check_gone(&self) -> Result<(), BusError> {
        if self.faults.borrow().gone {
            Err(BusError::ServiceMissing)
        } else {
            Ok(())
        }
    }
}

impl PropertyBus for FakeRatbag {
    fn get_all(&self, path: &str, iface: &str) -> Result<Props, BusError> {
        self.log.borrow_mut().push(format!("GetAll {path} {iface}"));
        self.check_gone()?;
        let m = self.working.borrow();
        if path == RATBAG_ROOT {
            return Ok(props(vec![("Devices", PropValue::Array(vec![PropValue::Path(m.path.clone())]))]));
        }
        if path == m.path {
            return Ok(props(vec![
                ("Name", PropValue::Str(m.name.clone())),
                ("Model", PropValue::Str(m.model.clone())),
                ("FirmwareVersion", PropValue::Str(m.firmware.clone())),
                ("Profiles", paths(m.profiles.iter().map(|p| &p.path))),
            ]));
        }
        for p in &m.profiles {
            if path == p.path {
                // Reading profiles lets the write that started with Commit go on and finish.
                if let Some(left) = self.write_in_progress.get() {
                    if left <= 1 {
                        self.write_in_progress.set(None);
                        if !self.faults.borrow().write_fails {
                            self.dirty.replace(BTreeSet::new());
                            *self.committed.borrow_mut() = m.clone();
                            // ratbagd 0.18: the finished write selects the profile and level
                            // ratbagd remembers, whatever the mouse used.
                            let mut real = self.real.borrow_mut();
                            real.defaults = defaults(&m);
                            if let Some(ap) = m.profiles.iter().find(|p| p.active) {
                                real.profile = ap.index;
                                if let Some(ar) = ap.resolutions.iter().find(|r| r.active) {
                                    real.level = ar.index;
                                }
                            }
                        }
                    } else {
                        self.write_in_progress.set(Some(left - 1));
                    }
                }
                return Ok(props(vec![
                    ("IsDirty", PropValue::Bool(self.dirty.borrow().contains(&p.index))),
                    ("Index", u(p.index)),
                    ("Name", PropValue::Str(p.name.clone())),
                    ("IsActive", PropValue::Bool(p.active)),
                    ("Disabled", PropValue::Bool(p.disabled)),
                    ("ReportRate", u(p.report_rate.unwrap_or(0))),
                    ("ReportRates", PropValue::Array(p.report_rates.iter().map(|r| u(*r)).collect())),
                    ("Resolutions", paths(p.resolutions.iter().map(|r| &r.path))),
                    ("Buttons", paths(p.buttons.iter().map(|b| &b.path))),
                    ("Leds", paths(p.leds.iter().map(|l| &l.path))),
                ]));
            }
            for r in &p.resolutions {
                if path == r.path {
                    let dpi = match r.dpi {
                        Dpi::Single(d) => u(d),
                        Dpi::Xy(x, y) => PropValue::Struct(vec![u(x), u(y)]),
                    };
                    return Ok(props(vec![
                        ("Index", u(r.index)),
                        ("Resolution", dpi),
                        ("Resolutions", PropValue::Array(r.supported.iter().map(|d| u(*d)).collect())),
                        ("IsActive", PropValue::Bool(r.active)),
                        ("IsDefault", PropValue::Bool(r.default)),
                        ("IsDisabled", PropValue::Bool(r.disabled)),
                    ]));
                }
            }
            for b in &p.buttons {
                if path == b.path {
                    return Ok(props(vec![("Index", u(b.index)), ("Mapping", mapping_prop(&b.mapping))]));
                }
            }
            for l in &p.leds {
                if path == l.path {
                    return Ok(props(vec![
                        ("Index", u(l.index)),
                        ("Mode", u(led_code(l.mode))),
                        ("Modes", PropValue::Array(l.modes.iter().map(|x| u(*x)).collect())),
                        ("Color", PropValue::Struct(vec![u(l.color.0 as u32), u(l.color.1 as u32), u(l.color.2 as u32)])),
                        ("Brightness", u(l.brightness)),
                        ("EffectDuration", u(l.duration_ms)),
                    ]));
                }
            }
        }
        let _ = iface;
        Err(BusError::Call(format!("UnknownObject {path}")))
    }
}

/// Profile index from an object path like ".../button/hidraw0/p2/b5".
fn profile_of(path: &str) -> Option<u32> {
    let rest = path.split(&format!("/{DEV}/p")).nth(1)?;
    rest.split('/').next()?.parse().ok()
}

impl RatbagBus for FakeRatbag {
    fn set_property(&self, path: &str, iface: &str, name: &str, value: PropValue) -> Result<(), BusError> {
        let detail = match (name, &value) {
            ("Mapping", PropValue::Struct(f)) => match f.first() {
                Some(PropValue::U32(t)) => format!(" type={t}"),
                _ => String::new(),
            },
            _ => String::new(),
        };
        self.log.borrow_mut().push(format!("Set {path} {name}{detail}"));
        self.set_inner(path, iface, name, value)?;
        if let Some(p) = profile_of(path) {
            self.dirty.borrow_mut().insert(p);
        }
        Ok(())
    }

    fn call_u32(&self, path: &str, iface: &str, method: &str) -> Result<u32, BusError> {
        self.log.borrow_mut().push(format!("Call {path} {method}"));
        self.check_gone()?;
        if method == "Commit" {
            // Like ratbagd 0.18: answer 0 right away; the write happens afterwards.
            if !self.dirty.borrow().is_empty() {
                self.write_in_progress.set(Some(WRITE_READS));
            }
            return Ok(0);
        }
        let r = self.call_inner(path, iface, method)?;
        if let Some(p) = profile_of(path) {
            self.dirty.borrow_mut().insert(p);
        }
        Ok(r)
    }
}

impl FakeRatbag {
    fn set_inner(&self, path: &str, _iface: &str, name: &str, value: PropValue) -> Result<(), BusError> {
        self.check_gone()?;
        let faults = self.faults.borrow().clone();
        if faults.fail_set.as_deref() == Some(name) {
            return Err(BusError::Call(format!("org.freedesktop.DBus.Error.InvalidArgs: {name}")));
        }
        let mut m = self.working.borrow_mut();
        let bad = || BusError::Call(format!("bad value for {name}"));
        for p in &mut m.profiles {
            if path == p.path && name == "ReportRate" {
                let PropValue::U32(hz) = unwrap(&value) else { return Err(bad()) };
                if !p.report_rates.contains(hz) {
                    return Err(BusError::Call("InvalidArgs: report rate".into()));
                }
                p.report_rate = Some(*hz);
                return Ok(());
            }
            for r in &mut p.resolutions {
                if path != r.path {
                    continue;
                }
                match name {
                    "IsDisabled" => {
                        let PropValue::Bool(b) = unwrap(&value) else { return Err(bad()) };
                        // libratbag 0.18 refuses both.
                        if *b && r.active {
                            return Err(BusError::Call("disabling the active resolution is not allowed".into()));
                        }
                        if *b && r.default {
                            return Err(BusError::Call("disabling the default resolution is not allowed".into()));
                        }
                        r.disabled = *b;
                    }
                    "Resolution" => {
                        // Must be a variant inside the variant, as ratbagd expects.
                        let PropValue::Variant(inner) = &value else { return Err(bad()) };
                        let PropValue::U32(d) = unwrap(inner) else { return Err(bad()) };
                        if !r.supported.contains(d) {
                            return Err(BusError::Call("InvalidArgs: resolution".into()));
                        }
                        r.dpi = Dpi::Single(*d);
                    }
                    _ => return Err(bad()),
                }
                return Ok(());
            }
            for b in &mut p.buttons {
                if path != b.path {
                    continue;
                }
                let mut mapping = mouse::decode_mapping(Some(&strip_variants(&value)));
                let single_key = match &mapping {
                    Mapping::Key(k) => Some(*k),
                    Mapping::Macro(ev) => match ev.as_slice() {
                        [MacroEvent::Press(a), MacroEvent::Release(b)] if a == b => Some(*a),
                        _ => None,
                    },
                    _ => None,
                };
                if let (Some(modifier), Some(k)) = (faults.add_modifier_to_keys, single_key) {
                    mapping = Mapping::Macro(vec![
                        MacroEvent::Press(modifier),
                        MacroEvent::Press(k),
                        MacroEvent::Release(k),
                        MacroEvent::Release(modifier),
                    ]);
                }
                b.mapping = mapping;
                return Ok(());
            }
            for l in &mut p.leds {
                if path != l.path {
                    continue;
                }
                match (name, unwrap(&value)) {
                    ("Mode", PropValue::U32(n)) => {
                        l.mode = match n {
                            0 => LedMode::Off,
                            1 => LedMode::On,
                            2 => LedMode::Cycle,
                            3 => LedMode::Breathing,
                            n => LedMode::Unknown(*n),
                        }
                    }
                    ("Color", PropValue::Struct(f)) => match f.as_slice() {
                        [PropValue::U32(r), PropValue::U32(g), PropValue::U32(b)] => {
                            l.color = (*r as u8, *g as u8, *b as u8)
                        }
                        _ => return Err(bad()),
                    },
                    ("Brightness", PropValue::U32(b)) => l.brightness = *b,
                    ("EffectDuration", PropValue::U32(d)) => l.duration_ms = *d,
                    _ => return Err(bad()),
                }
                return Ok(());
            }
        }
        Err(BusError::Call(format!("UnknownObject {path}")))
    }

    fn call_inner(&self, path: &str, _iface: &str, method: &str) -> Result<u32, BusError> {
        let mut m = self.working.borrow_mut();
        let profile_paths: Vec<String> = m.profiles.iter().map(|p| p.path.clone()).collect();
        if method == "SetActive" && profile_paths.iter().any(|p| p == path) {
            for p in &mut m.profiles {
                p.active = p.path == path;
            }
            return Ok(0);
        }
        for p in &mut m.profiles {
            if let Some(r) = p.resolutions.iter().find(|r| r.path == path) {
                if r.disabled {
                    return Err(BusError::Call(format!("{method}: a disabled resolution is not allowed")));
                }
                for r in &mut p.resolutions {
                    match method {
                        "SetActive" => r.active = r.path == path,
                        "SetDefault" => r.default = r.path == path,
                        _ => return Err(BusError::Call("UnknownMethod".into())),
                    }
                }
                return Ok(0);
            }
        }
        Err(BusError::Call(format!("UnknownObject {path}")))
    }
}

/// DPI values the real G502 HERO reports through ratbagd.
pub fn g502_supported_dpi() -> Vec<u32> {
    let mut v: Vec<u32> = (100..=1000).step_by(50).collect();
    v.extend((1100..=2600).step_by(100));
    v.extend((2800..=5000).step_by(200));
    v.extend((5500..=25500).step_by(500));
    v
}

/// A G502 HERO with the five profiles seen on the person's mouse (2026-12-29).
pub fn sample_g502() -> Mouse {
    let supported = g502_supported_dpi();
    let res = |list: &[(u32, bool, bool, bool)]| -> Vec<Resolution> {
        list.iter()
            .enumerate()
            .map(|(i, (dpi, active, default, disabled))| Resolution {
                path: String::new(),
                index: i as u32,
                dpi: Dpi::Single(*dpi),
                supported: supported.clone(),
                active: *active,
                default: *default,
                disabled: *disabled,
            })
            .collect()
    };
    let std_buttons = || -> Vec<Mapping> {
        vec![
            Mapping::Button(1),
            Mapping::Button(2),
            Mapping::Button(3),
            Mapping::Button(4),
            Mapping::Button(5),
            Mapping::Special((1 << 30) + 11),
            Mapping::Special((1 << 30) + 10),
            Mapping::Special((1 << 30) + 9),
            Mapping::Special((1 << 30) + 13),
            Mapping::Special((1 << 30) + 3),
            Mapping::Special((1 << 30) + 2),
        ]
    };
    let buttons = |maps: Vec<Mapping>| -> Vec<Button> {
        maps.into_iter()
            .enumerate()
            .map(|(i, m)| Button { path: String::new(), index: i as u32, mapping: m })
            .collect()
    };
    let leds = |mode: LedMode, color: (u8, u8, u8), dur: u32| -> Vec<Led> {
        (0..2)
            .map(|i| Led {
                path: String::new(),
                index: i,
                mode,
                modes: vec![0, 1, 2, 3],
                color,
                brightness: 255,
                duration_ms: dur,
            })
            .collect()
    };
    let profile = |index: u32, active: bool, rate: u32, r: Vec<Resolution>, b: Vec<Button>, l: Vec<Led>| Profile {
        path: String::new(),
        index,
        name: String::new(),
        active,
        disabled: false,
        report_rate: Some(rate),
        report_rates: vec![125, 250, 500, 1000],
        resolutions: r,
        buttons: b,
        leds: l,
    };
    let mut p2_buttons = std_buttons();
    p2_buttons[5] = Mapping::Special((1 << 30) + 17);
    p2_buttons[6] = Mapping::Macro(vec![
        MacroEvent::Press(29),
        MacroEvent::Press(46),
        MacroEvent::Release(46),
        MacroEvent::Release(29),
    ]);
    p2_buttons[7] = Mapping::Macro(vec![
        MacroEvent::Press(29),
        MacroEvent::Press(47),
        MacroEvent::Release(47),
        MacroEvent::Release(29),
    ]);
    let mut m = Mouse {
        unwritten: vec![],
        path: String::new(),
        name: "Logitech G502 HERO Gaming Mouse".into(),
        model: "usb:046d:c08b:0".into(),
        firmware: String::new(),
        profiles: vec![
            profile(
                0,
                false,
                1000,
                res(&[(1200, false, false, false), (2400, true, true, false), (3200, false, false, false), (6400, false, false, false), (100, false, false, true)]),
                buttons(std_buttons()),
                leds(LedMode::Cycle, (0, 0, 0), 8000),
            ),
            profile(
                1,
                true,
                1000,
                res(&[(400, false, false, false), (800, true, false, false), (1600, false, true, false), (2400, false, false, false), (100, false, false, true)]),
                buttons(std_buttons()),
                leds(LedMode::Breathing, (0, 220, 255), 8000),
            ),
            profile(
                2,
                false,
                500,
                res(&[(2400, true, true, false), (100, false, false, true), (100, false, false, true), (100, false, false, true), (100, false, false, true)]),
                buttons(p2_buttons),
                leds(LedMode::On, (255, 255, 255), 0),
            ),
            profile(
                3,
                false,
                1000,
                res(&[(1050, true, true, false), (2950, false, false, false), (4750, false, false, false), (7050, false, false, false), (100, false, false, true)]),
                buttons(std_buttons()),
                leds(LedMode::On, (255, 220, 0), 0),
            ),
            profile(
                4,
                false,
                1000,
                res(&[(6400, true, true, false), (100, false, false, true), (100, false, false, true), (100, false, false, true), (100, false, false, true)]),
                buttons(std_buttons()),
                leds(LedMode::On, (128, 0, 255), 0),
            ),
        ],
    };
    assign_paths(&mut m);
    m
}

// ---------------------------------------------------------------------------
// The mouse's HID++ interface (feature 0x8100 at index 12, as on the person's mouse)
// ---------------------------------------------------------------------------

/// Where 0x8100 sits on the fake mouse (looked up through the root feature, never assumed).
pub const FAKE_ONBOARD_INDEX: u8 = 12;

pub struct FakeMouseHw {
    pub real: Rc<RefCell<RealState>>,
    replies: VecDeque<Vec<u8>>,
    /// Answers nothing (switched off / wrong interface).
    pub silent: bool,
    /// Every report sent, as bytes.
    pub sent: Vec<Vec<u8>>,
}

impl FakeMouseHw {
    pub fn new(real: Rc<RefCell<RealState>>) -> Self {
        FakeMouseHw { real, replies: VecDeque::new(), silent: false, sent: Vec::new() }
    }
}

impl HidTransport for FakeMouseHw {
    fn write_report(&mut self, r: &[u8]) -> std::io::Result<()> {
        self.sent.push(r.to_vec());
        if self.silent || r.len() < 7 {
            return Ok(());
        }
        let (index, fs) = (r[2], r[3]);
        let (function, p) = (fs >> 4, &r[4..]);
        let mut out = vec![0x11, 0xFF, index, fs];
        let mut params = [0u8; 16];
        let mut error = None;
        if index == 0 {
            if function == 0 && p[0] == 0x81 && p[1] == 0x00 {
                params[0] = FAKE_ONBOARD_INDEX;
            } // any other feature: index 0 = the mouse does not have it
        } else if index == FAKE_ONBOARD_INDEX {
            let mut real = self.real.borrow_mut();
            real.calls.push((function, p[..3].to_vec()));
            match function {
                2 => params[0] = real.mode,
                3 => {
                    let n = p[1] as u32;
                    if n == 0 || n as usize > real.defaults.len() {
                        error = Some(0x02);
                    } else {
                        real.profile = n - 1;
                        real.level = real.defaults[(n - 1) as usize];
                    }
                }
                4 => {
                    params[0] = 0;
                    params[1] = real.profile as u8 + 1;
                }
                11 => params[0] = real.level as u8,
                12 => {
                    if p[0] > 4 {
                        error = Some(0x02);
                    } else {
                        real.level = p[0] as u32;
                    }
                }
                _ => error = Some(0x07),
            }
        } else {
            error = Some(0x06);
        }
        if let Some(code) = error {
            out = vec![0x11, 0xFF, 0xFF, index, fs, code];
            out.resize(20, 0);
        } else {
            out.extend_from_slice(&params);
        }
        self.replies.push_back(out);
        Ok(())
    }

    fn read_report(&mut self, buf: &mut [u8], _timeout: Duration) -> std::io::Result<usize> {
        match self.replies.pop_front() {
            Some(r) => {
                buf[..r.len()].copy_from_slice(&r);
                Ok(r.len())
            }
            None => Ok(0),
        }
    }
}
