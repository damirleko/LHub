//! `lhub --pozadina`: reads the headset battery once a minute, writes it to a file the bar widget
//! reads and sends battery notifications. It only ever reads from the device. The percentage comes
//! from headsetcontrol, the charge state from the headset itself (`g733::read_charge`). While the
//! headset is off it is asked every few seconds, so that switching it on shows a card at once.
//! Beside that the microphone button is followed (`mic_button`), with a card for every press.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::g733::{self, Charge, ReadError};
use crate::headset::{self, Battery, HeadsetStatus, SystemRunner};
use crate::hidpp::{HidTransport, Hidpp, FEATURE_POWER};
use crate::mic_button::{self, MicButton};

pub const FILE: &str = "slusalice.json";
const EVERY: Duration = Duration::from_secs(60);
/// How often the headset is asked while it is off, and the loop's step.
pub const STEP: Duration = Duration::from_secs(3);
/// A headset seen off for less than this was not switched off: the radio link dropped.
const MIN_BREAK: u64 = 30;
/// How long a card waits for the percentage.
const PERCENT_WAIT: u64 = 6;
/// A card not sent within this is dropped: it would say what was true long ago.
const CARD_LIMIT: u64 = 20;
/// Readings in a row that may disagree with the quick check before the minute is waited for again.
const MAX_MISSED: u8 = 5;
/// An unchanged file younger than this (seconds) is not written again.
const FRESH: u64 = 30;
const APP: &str = "LHub";
const ICON: &str = "io.github.damirleko.LHub";
const LOW: u8 = 15;
const CRITICAL: u8 = 5;
/// The low warnings are armed again above this level (or by charging).
const REARM_ABOVE: u8 = 20;
const NOTIFY_WAIT: Duration = Duration::from_secs(5);
const MEMORY_FILE: &str = "obavijesti.json";
/// In the runtime directory: it survives a restart of the service, not of the computer.
const MIC_FILE: &str = "mikrofon.json";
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

/// What the quick check says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Probe {
    On,
    Off,
    Unknown,
    /// The LHub window has the headset: that says nothing about the headset.
    Busy,
}

/// Two messages: where the power feature is, and the charge state.
pub fn probe_with<T: HidTransport>(h: &mut Hidpp<T>) -> Probe {
    match g733::read_charge(h) {
        Ok(_) => Probe::On,
        Err(e) if e.means_offline() => Probe::Off,
        Err(_) => Probe::Unknown,
    }
}

fn probe() -> Probe {
    match g733::open_real() {
        Ok(mut h) => probe_with(&mut h),
        Err(ReadError::NotConnected) => Probe::Off,
        Err(ReadError::Busy) => Probe::Busy,
        Err(_) => Probe::Unknown,
    }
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
    /// The headset was switched on: a card on screen, not a message to keep.
    On { percent: Option<u8>, charging: bool },
    /// The microphone button was pressed: a card too.
    Mic { muted: bool },
}

impl Notice {
    pub fn title(&self) -> String {
        match self {
            Notice::Low(p) => format!("Slušalice: još {p} %"),
            Notice::Full => "Slušalice su pune".into(),
            Notice::On { percent: Some(p), .. } => format!("G733: {p} %"),
            Notice::On { percent: None, .. } => "G733: puni se".into(),
            Notice::Mic { muted: true } => "Mikrofon ugašen".into(),
            Notice::Mic { muted: false } => "Mikrofon uključen".into(),
        }
    }

    pub fn body(&self) -> &'static str {
        match self {
            Notice::Low(_) => "Priključi punjač",
            Notice::Full => "Možeš isključiti punjač",
            Notice::On { .. } | Notice::Mic { .. } => "",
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

#[derive(Serialize, PartialEq)]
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
    /// The file as last written.
    written: Option<Snapshot>,
    /// Since when the headset is seen off; stays through unknown readings.
    off_since: Option<u64>,
    /// Since when a card is waiting to be sent.
    card: Option<u64>,
    /// When headsetcontrol was last asked.
    last_read: Option<u64>,
    missed: u8,
    /// Told when the readings see the headset go off and come back.
    mic: Option<Arc<Mutex<MicButton>>>,
}

impl Watcher {
    pub fn new(file: PathBuf) -> Self {
        Watcher {
            file,
            told: Told::default(),
            memory: None,
            remembered: None,
            written: None,
            off_since: None,
            card: None,
            last_read: None,
            missed: 0,
            mic: None,
        }
    }

    /// Also remembers in `memory` what was said. A missing or damaged file is an empty memory.
    pub fn with_memory(file: PathBuf, memory: PathBuf) -> Self {
        let remembered = std::fs::read_to_string(&memory).ok().and_then(|t| serde_json::from_str(&t).ok());
        Watcher { memory: Some(memory), remembered, ..Self::new(file) }
    }

    pub fn following(mut self, mic: Arc<Mutex<MicButton>>) -> Self {
        self.mic = Some(mic);
        self
    }

    /// One step of the service, every `STEP`. A full reading (`read`) is due every minute; in
    /// between only an off headset is asked (`probe`), and it is read as soon as it answers.
    pub fn step(
        &mut self,
        now: u64,
        probe: &mut dyn FnMut() -> Probe,
        read: &mut dyn FnMut() -> (HeadsetStatus, Option<Charge>),
        send: &mut dyn FnMut(&Notice) -> Result<(), String>,
    ) -> io::Result<()> {
        // A clock that was turned back makes the reading due.
        let due = self.last_read.is_none_or(|t| now.checked_sub(t).is_none_or(|d| d >= EVERY.as_secs()));
        let hurry = !due
            // A step takes longer than `STEP`, so a waiting card is read for until it goes.
            && (self.card.is_some_and(|t| now.saturating_sub(t) <= CARD_LIMIT)
                || self.off_since.is_some()
                    && match probe() {
                        Probe::On => self.missed < MAX_MISSED,
                        Probe::Off => {
                            self.missed = 0;
                            false
                        }
                        Probe::Unknown | Probe::Busy => false,
                    });
        if !due && !hurry {
            return Ok(());
        }
        self.last_read = Some(now);
        let (status, charge) = read();
        if hurry && reading(&status).is_some_and(|r| r.state != State::On) {
            self.missed = self.missed.saturating_add(1);
        }
        self.tick(&status, charge, now, send)
    }

    /// What one reading says about the card: the one to send now, if any.
    fn card(&mut self, r: Reading, now: u64) -> Option<Notice> {
        match r.state {
            State::On => {
                self.missed = 0;
                let off_for = self.off_since.take().map(|t| now.saturating_sub(t));
                let switched_on = off_for.is_some_and(|d| d >= MIN_BREAK);
                if switched_on {
                    self.card = Some(now);
                }
                if let (Some(mic), Some(_)) = (&self.mic, off_for) {
                    mic_button::lock(mic).headset_back(switched_on);
                }
            }
            State::Off => {
                if self.off_since.is_none() {
                    self.off_since = Some(now);
                    if let Some(mic) = &self.mic {
                        mic_button::lock(mic).headset_off();
                    }
                }
                self.card = None;
            }
            State::Unknown => {}
        }
        let waited = now.saturating_sub(self.card?);
        if waited < PERCENT_WAIT && (r.state != State::On || r.percent.is_none()) {
            return None;
        }
        self.card = None;
        let shows = waited <= CARD_LIMIT && r.state == State::On && (r.percent.is_some() || r.charging);
        shows.then_some(Notice::On { percent: r.percent, charging: r.charging })
    }

    /// One reading: writes the file, then sends what is due. A warning that could not be sent
    /// stays due; a card does not, it would come too late.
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
        let card = self.card(r, now);
        let mut notice = self.told.next(r);
        if let Some(card) = card {
            match send(&card) {
                // The card already says the battery is low.
                Ok(()) => notice = notice.filter(|n| !matches!(n, Notice::Low(_))),
                Err(e) => eprintln!("Obavijest nije poslana: {e}"),
            }
        }
        if let Some(n) = notice {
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

    fn write(&mut self, r: Reading, now: u64) -> io::Result<()> {
        let s = Snapshot { version: 1, state: r.state, percent: r.percent, charging: r.charging, updated: now };
        // The bar follows the file: quick repeated readings leave an unchanged one alone.
        let same = self.written.as_ref().is_some_and(|w| {
            now.checked_sub(w.updated).is_some_and(|age| age < FRESH) && *w == Snapshot { updated: w.updated, ..s }
        });
        if same {
            return Ok(());
        }
        write_json(&self.file, &s)?;
        self.written = Some(s);
        Ok(())
    }
}

/// Through a temporary file and a rename, so a reader never sees half a file.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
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
fn read_charge(mic: &Mutex<MicButton>) -> Option<Charge> {
    charge_of(&mut g733::open_real().ok()?, mic)
}

/// Also tells the microphone button where the headset's messages about its power come from.
pub fn charge_of<T: HidTransport>(h: &mut Hidpp<T>, mic: &Mutex<MicButton>) -> Option<Charge> {
    let charge = g733::read_charge(h).ok().flatten();
    // Known from the reading just done: nothing more is sent.
    if let Ok((index, _)) = h.feature(FEATURE_POWER) {
        mic_button::lock(mic).power_index(index);
    }
    charge
}

/// The command the card runs when clicked: by name when `lhub` is in PATH, otherwise this
/// program's full path.
pub fn exec_argv(path: Option<&OsStr>, exe: &Path) -> Vec<String> {
    let runs = |p: PathBuf| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let in_path = path.is_some_and(|path| std::env::split_paths(path).any(|d| runs(d.join("lhub"))));
    let program = if in_path { "lhub".into() } else { exe.to_string_lossy().into_owned() };
    vec![program, "--tab".into(), "slusalice".into()]
}

/// The hints by which the shell draws the card; other notices have none.
fn hints(n: &Notice) -> HashMap<&'static str, zbus::zvariant::Value<'static>> {
    let (key, value) = match *n {
        Notice::On { percent, charging } => {
            ("x-lhub-headset", serde_json::json!({ "percent": percent, "charging": charging }))
        }
        Notice::Mic { muted } => ("x-lhub-mic", serde_json::json!({ "muted": muted })),
        Notice::Low(_) | Notice::Full => return HashMap::new(),
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| "lhub".into());
    let argv = exec_argv(std::env::var_os("PATH").as_deref(), &exe);
    HashMap::from([
        (key, value.to_string().into()),
        ("transient", true.into()),
        ("omarchy-exec-argv", serde_json::json!(argv).to_string().into()),
    ])
}

pub fn notify(n: &Notice) -> Result<(), String> {
    let bus = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.method_timeout(NOTIFY_WAIT).build())
        .map_err(|e| e.to_string())?;
    let no_actions: &[&str] = &[];
    // name, replaces id, icon, title, body, actions, hints, timeout (-1 = the daemon's default)
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(APP, 0u32, ICON, n.title(), n.body(), no_actions, hints(n), -1i32),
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
    let mic = Arc::new(Mutex::new(MicButton::new(dir.join(MIC_FILE))));
    let button = mic.clone();
    // A thread of its own: a press is heard also while the battery is being read.
    std::thread::spawn(move || {
        mic_button::follow(&button, STEP, &mut mic_button::open_real, &mut |muted| {
            // A card that cannot be sent now is dropped.
            if let Err(e) = notify(&Notice::Mic { muted }) {
                eprintln!("Obavijest nije poslana: {e}");
            }
        })
    });
    let mut watcher = match memory_path() {
        Some(memory) => Watcher::with_memory(file, memory),
        None => Watcher::new(file),
    }
    .following(mic.clone());
    let runner = SystemRunner::default();
    let mut read = || {
        let status = headset::read_headset(&runner);
        // Asked only while headsetcontrol sees the headset on.
        let charge = if reading(&status).is_some_and(|r| r.state == State::On) { read_charge(&mic) } else { None };
        (status, charge)
    };
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if let Err(e) = watcher.step(now, &mut probe, &mut read, &mut notify) {
            eprintln!("Datoteka za traku nije zapisana: {e}");
        }
        std::thread::sleep(STEP);
    }
}
