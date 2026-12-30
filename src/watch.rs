//! `lhub --pozadina`: reads the headset battery once a minute, writes it to a file the bar widget
//! reads and sends battery notifications. It only ever reads from the device.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::headset::{self, Battery, HeadsetStatus, SystemRunner};

pub const FILE: &str = "slusalice.json";
const EVERY: Duration = Duration::from_secs(60);
const LOW: u8 = 15;
const CRITICAL: u8 = 5;
/// The low warnings are armed again above this level (or by charging).
const REARM_ABOVE: u8 = 20;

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
}

/// `None` when the other LHub process had the headset: that says nothing about the headset.
fn reading(status: &HeadsetStatus) -> Option<Reading> {
    let on = |percent, charging| Reading { state: State::On, percent, charging };
    let not_on = |state| Reading { state, percent: None, charging: false };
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
#[derive(Debug, Clone, Copy, Default)]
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
        let p = r.percent?;
        if !r.charging && p < 100 {
            self.full = false;
        }
        if r.charging {
            let say = p == 100 && !self.full;
            self.full |= say;
            return say.then_some(Notice::Full);
        }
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
}

impl Watcher {
    pub fn new(file: PathBuf) -> Self {
        Watcher { file, told: Told::default() }
    }

    /// One round: writes the file, then sends the notice that is due. A notice that could not be
    /// sent stays due.
    pub fn tick(
        &mut self,
        status: &HeadsetStatus,
        now: u64,
        send: &mut dyn FnMut(&Notice) -> Result<(), String>,
    ) -> io::Result<()> {
        let Some(r) = reading(status) else { return Ok(()) };
        let written = self.write(r, now);
        let before = self.told;
        if let Some(n) = self.told.next(r) {
            if let Err(e) = send(&n) {
                eprintln!("Obavijest nije poslana: {e}");
                self.told = before;
            }
        }
        written
    }

    /// Through a temporary file and a rename, so a reader never sees half a file.
    fn write(&self, r: Reading, now: u64) -> io::Result<()> {
        let s = Snapshot { version: 1, state: r.state, percent: r.percent, charging: r.charging, updated: now };
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string(&s)?)?;
        std::fs::rename(&tmp, &self.file)
    }
}

fn notify(n: &Notice) -> Result<(), String> {
    let bus = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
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
    let mut watcher = Watcher::new(dir.join(FILE));
    let runner = SystemRunner::default();
    loop {
        let status = headset::read_headset(&runner);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if let Err(e) = watcher.tick(&status, now, &mut notify) {
            eprintln!("Datoteka za traku nije zapisana: {e}");
        }
        std::thread::sleep(EVERY);
    }
}
