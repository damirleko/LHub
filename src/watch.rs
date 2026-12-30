//! `lhub --pozadina`: reads the headset battery once a minute, writes it to a file the bar widget
//! reads and sends battery notifications. It only ever reads from the device. The percentage comes
//! from headsetcontrol, the charge state from the headset itself (`g733::read_charge`).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::g733::{self, Charge};
use crate::headset::{self, Battery, HeadsetStatus, SystemRunner};

pub const FILE: &str = "slusalice.json";
const EVERY: Duration = Duration::from_secs(60);
const LOW: u8 = 15;
const CRITICAL: u8 = 5;
/// The low warnings are armed again above this level (or by charging).
const REARM_ABOVE: u8 = 20;
const NOTIFY_WAIT: Duration = Duration::from_secs(5);
const MEMORY_FILE: &str = "obavijesti.json";
/// An older memory, or one from further in the future than this allows, is not believed: a repeated
/// warning is better than a missing one.
const MEMORY_MAX_AGE: u64 = 12 * 60 * 60;
const CLOCK_SLACK: u64 = 60;
/// A level this far from the remembered one means the battery was charged or used meanwhile.
const CHANGED_BY: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    On,
    Off,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    state: State,
    percent: Option<u8>,
    charging: bool,
    charge: Option<Charge>,
}

/// `None` when the other LHub process had the headset: that says nothing about the headset.
fn reading(status: &HeadsetStatus) -> Option<Reading> {
    let on = |percent, charging| Reading { state: State::On, percent, charging, charge: None };
    let not_on = |state| Reading { state, percent: None, charging: false, charge: None };
    Some(match status {
        HeadsetStatus::Ready(h) => match &h.battery {
            Battery::Level { percent, charging } => on(Some(*percent), *charging),
            Battery::Charging => on(None, true),
            Battery::Unavailable(_) => not_on(State::Off),
            Battery::NotSupported => not_on(State::Unknown),
        },
        HeadsetStatus::NotConnected => not_on(State::Off),
        HeadsetStatus::Error(e) if e == headset::BUSY => return None,
        HeadsetStatus::ToolMissing | HeadsetStatus::Error(_) => not_on(State::Unknown),
    })
}

/// The headset's own state is the better one: headsetcontrol calls a full headset discharging. A
/// full headset on the charger still counts as charging.
fn with_charge(mut r: Reading, charge: Option<Charge>) -> Reading {
    if r.state == State::On {
        if let Some(c) = charge {
            r.charging = c != Charge::Discharging;
            r.charge = charge;
        }
    }
    r
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Notice {
    Low(u8),
    Full,
}

impl Notice {
    pub fn title(&self) -> String {
        match self {
            Notice::Low(p) => format!("Slušalice: još {p} %"),
            Notice::Full => "Slušalice su pune".into(),
        }
    }

    pub fn body(&self) -> &'static str {
        match self {
            Notice::Low(_) => "Priključi punjač",
            Notice::Full => "Možeš isključiti punjač",
        }
    }
}

/// What was already said, so that nothing is said twice.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Told {
    low: bool,
    critical: bool,
    full: bool,
}

impl Told {
    /// Off and unknown change nothing, so switching the headset off and on repeats nothing.
    fn next(&mut self, r: Reading) -> Option<Notice> {
        if r.state != State::On {
            return None;
        }
        if r.charging || r.percent.is_some_and(|p| p > REARM_ABOVE) {
            self.low = false;
            self.critical = false;
        }
        // Full is said on the headset's word only, and again once it was used off the charger.
        if r.charge == Some(Charge::Discharging) && r.percent.is_some_and(|p| p < 100) {
            self.full = false;
        }
        if r.charging {
            let say = r.charge == Some(Charge::Full) && !self.full;
            self.full |= say;
            return say.then_some(Notice::Full);
        }
        let p = r.percent?;
        if p <= CRITICAL && !self.critical {
            self.low = true;
            self.critical = true;
            return Some(Notice::Low(p));
        }
        if p <= LOW && !self.low {
            self.low = true;
            return Some(Notice::Low(p));
        }
        None
    }
}

/// `Told` as kept across restarts, with the last level seen.
#[derive(Serialize, Deserialize)]
struct Memory {
    told: Told,
    percent: Option<u8>,
    updated: u64,
}

impl Memory {
    /// What still holds for `r`, read at `now`.
    fn recall(self, r: Reading, now: u64) -> Told {
        let mut told = self.told;
        if self.updated > now.saturating_add(CLOCK_SLACK) || now.saturating_sub(self.updated) > MEMORY_MAX_AGE {
            return Told::default();
        }
        if let (Some(then), Some(p)) = (self.percent, r.percent) {
            if p > then.saturating_add(CHANGED_BY) {
                told.low = false;
                told.critical = false;
            }
            if p.saturating_add(CHANGED_BY) < then {
                told.full = false;
            }
        }
        told
    }
}

#[derive(Serialize)]
struct Snapshot {
    version: u32,
    state: State,
    percent: Option<u8>,
    charging: bool,
    updated: u64,
}

pub struct Watcher {
    file: PathBuf,
    told: Told,
    memory: Option<PathBuf>,
    /// Read at start, applied to the first reading of a headset that is on.
    remembered: Option<Memory>,
}

impl Watcher {
    pub fn new(file: PathBuf) -> Self {
        Watcher { file, told: Told::default(), memory: None, remembered: None }
    }

    /// Also remembers in `memory` what was said. A missing or damaged file is an empty memory.
    pub fn with_memory(file: PathBuf, memory: PathBuf) -> Self {
        let remembered = std::fs::read_to_string(&memory).ok().and_then(|t| serde_json::from_str(&t).ok());
        Watcher { memory: Some(memory), remembered, ..Self::new(file) }
    }

    /// One round: writes the file, then sends the notice that is due. A notice that could not be
    /// sent stays due.
    pub fn tick(
        &mut self,
        status: &HeadsetStatus,
        charge: Option<Charge>,
        now: u64,
        send: &mut dyn FnMut(&Notice) -> Result<(), String>,
    ) -> io::Result<()> {
        let Some(r) = reading(status).map(|r| with_charge(r, charge)) else { return Ok(()) };
        let written = self.write(r, now);
        if r.state == State::On {
            if let Some(m) = self.remembered.take() {
                self.told = m.recall(r, now);
            }
        }
        let before = self.told;
        if let Some(n) = self.told.next(r) {
            if let Err(e) = send(&n) {
                eprintln!("Obavijest nije poslana: {e}");
                self.told = before;
            }
        }
        if let (State::On, Some(path)) = (r.state, &self.memory) {
            let m = Memory { told: self.told, percent: r.percent, updated: now };
            if let Err(e) = write_json(path, &m) {
                eprintln!("Ne mogu zapamtiti što je javljeno: {e}");
            }
        }
        written
    }

    fn write(&self, r: Reading, now: u64) -> io::Result<()> {
        let s = Snapshot { version: 1, state: r.state, percent: r.percent, charging: r.charging, updated: now };
        write_json(&self.file, &s)
    }
}

/// Through a temporary file and a rename, so a reader never sees half a file.
fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string(value)?)?;
    std::fs::rename(&tmp, path)
}

/// `$XDG_STATE_HOME/lhub/`, by default `~/.local/state/lhub/`: unlike the runtime directory it
/// survives a login.
fn memory_path() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let state = set("XDG_STATE_HOME").or_else(|| set("HOME").map(|h| h.join(".local/state")))?;
    Some(state.join("lhub").join(MEMORY_FILE))
}

/// The headset's own charge state; `None` when it cannot be read.
fn read_charge() -> Option<Charge> {
    let mut h = g733::open_real().ok()?;
    g733::read_charge(&mut h).ok().flatten()
}

pub fn notify(n: &Notice) -> Result<(), String> {
    let bus = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.method_timeout(NOTIFY_WAIT).build())
        .map_err(|e| e.to_string())?;
    let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
    let no_actions: &[&str] = &[];
    // name, replaces id, icon, title, body, actions, hints, timeout (-1 = the daemon's default)
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &("LHub", 0u32, "io.github.damirleko.LHub", n.title(), n.body(), no_actions, hints, -1i32),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Runs until the process is stopped. Returns at once when another one already runs.
pub fn run() -> Result<(), String> {
    let dir = headset::runtime_dir().ok_or("Nedostaje XDG_RUNTIME_DIR.")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _only_one = match headset::lock_file(&dir.join("pozadina.lock"), Duration::ZERO) {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            println!("lhub --pozadina već radi.");
            return Ok(());
        }
        Err(e) => return Err(format!("Zaključavanje nije uspjelo: {e}")),
    };
    let file = dir.join(FILE);
    let mut watcher = match memory_path() {
        Some(memory) => Watcher::with_memory(file, memory),
        None => Watcher::new(file),
    };
    let runner = SystemRunner::default();
    loop {
        let status = headset::read_headset(&runner);
        // Asked only while headsetcontrol sees the headset on.
        let charge = if reading(&status).is_some_and(|r| r.state == State::On) { read_charge() } else { None };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if let Err(e) = watcher.tick(&status, charge, now, &mut notify) {
            eprintln!("Datoteka za traku nije zapisana: {e}");
        }
        std::thread::sleep(EVERY);
    }
}
