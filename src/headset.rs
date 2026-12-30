//! Headset backend: reads the G733 state by running `headsetcontrol -o json`.
//!
//! Only `-o json` (status + battery) is run. Sidetone, lighting and the equalizer go over
//! HID++ (see `g733.rs`), never through headsetcontrol.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// USB product id of the G733 as printed by headsetcontrol.
pub const G733_PRODUCT_ID: &str = "0x0ab5";
pub const LOGITECH_VENDOR_ID: &str = "0x046d";

/// Error text when the other LHub process keeps the headset for longer than `LOCK_WAIT`.
pub const BUSY: &str = "Slušalice trenutno čita drugi dio LHuba.";
/// Longer than one `headsetcontrol` run is allowed to take.
const LOCK_WAIT: Duration = Duration::from_secs(8);

/// Holds the lock until the last clone is dropped.
pub type DeviceLock = Arc<File>;

/// Where the lock files and the file for the bar live.
pub fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("lhub"))
}

thread_local! {
    static HELD: RefCell<HashMap<PathBuf, Weak<File>>> = RefCell::default();
}

/// Cross-process `flock` on `path`, waiting at most `wait`. A thread that already holds it gets the
/// same lock again instead of waiting for itself.
pub fn lock_file(path: &Path, wait: Duration) -> io::Result<DeviceLock> {
    if let Some(held) = HELD.with(|h| h.borrow().get(path).and_then(Weak::upgrade)) {
        return Ok(held);
    }
    let file = File::options().create(true).append(true).open(path)?;
    let deadline = Instant::now() + wait;
    // SAFETY: flock on a file descriptor that stays open for the whole call.
    while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::WouldBlock {
            return Err(e);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, BUSY));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let lock = Arc::new(file);
    HELD.with(|h| h.borrow_mut().insert(path.to_path_buf(), Arc::downgrade(&lock)));
    Ok(lock)
}

/// The lock around every talk to the headset (headsetcontrol and HID++). Without a usable runtime
/// directory there is nothing to share, so reading goes on unlocked.
pub fn lock_headset() -> io::Result<Option<DeviceLock>> {
    let Some(dir) = runtime_dir() else { return Ok(None) };
    if std::fs::create_dir_all(&dir).is_err() {
        return Ok(None);
    }
    match lock_file(&dir.join("slusalice.lock"), LOCK_WAIT) {
        Ok(lock) => Ok(Some(lock)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(e),
        Err(_) => Ok(None),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HeadsetStatus {
    Ready(Headset),
    /// headsetcontrol works but does not see a G733 (receiver not plugged in).
    NotConnected,
    /// headsetcontrol is not installed / not in PATH.
    ToolMissing,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Headset {
    pub device: String,
    pub product: String,
    pub capabilities: Vec<String>,
    /// Capabilities whose current value can be read back from the device.
    pub readable: Vec<String>,
    pub battery: Battery,
}

impl Headset {
    pub fn can(&self, cap: &str) -> bool {
        self.capabilities.iter().any(|c| c == cap)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Battery {
    Level { percent: u8, charging: bool },
    /// Charging but no level reported.
    Charging,
    /// The headset did not answer (off, out of range) or the read failed.
    Unavailable(String),
    /// The device has no battery capability.
    NotSupported,
}

/// Result of running an external command.
#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs external commands; faked in tests.
pub trait CommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput>;
}

/// Real runner with a timeout so a stuck USB read never freezes the app.
pub struct SystemRunner {
    pub timeout: Duration,
}

impl Default for SystemRunner {
    fn default() -> Self {
        SystemRunner { timeout: Duration::from_secs(6) }
    }
}

impl CommandRunner for SystemRunner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput> {
        // Released when the program has ended.
        let _lock = if program == "headsetcontrol" { lock_headset()? } else { None };
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if start.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "headsetcontrol nije odgovorio na vrijeme",
                ));
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        let mut stdout = String::new();
        let mut stderr = String::new();
        if let Some(mut o) = child.stdout.take() {
            let _ = o.read_to_string(&mut stdout);
        }
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut stderr);
        }
        Ok(CmdOutput { success: status.success(), stdout, stderr })
    }
}

/// Reads the G733 status. Never changes a setting.
pub fn read_headset(runner: &dyn CommandRunner) -> HeadsetStatus {
    match runner.run("headsetcontrol", &["-o", "json"]) {
        Ok(out) => {
            if out.stdout.trim().is_empty() {
                let msg = if out.stderr.trim().is_empty() {
                    "headsetcontrol nije vratio podatke".to_string()
                } else {
                    out.stderr.trim().to_string()
                };
                return HeadsetStatus::Error(msg);
            }
            parse_headset_json(&out.stdout)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HeadsetStatus::ToolMissing,
        Err(e) => HeadsetStatus::Error(e.to_string()),
    }
}

/// Parses headsetcontrol's JSON output (api_version 1.x) and picks the G733.
pub fn parse_headset_json(text: &str) -> HeadsetStatus {
    let root: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return HeadsetStatus::Error(format!("Neispravan ispis headsetcontrola: {e}")),
    };
    let Some(devices) = root.get("devices").and_then(|d| d.as_array()) else {
        return HeadsetStatus::NotConnected;
    };
    let dev = devices.iter().find(|d| {
        d.get("id_product").and_then(|v| v.as_str()).map(|s| s.eq_ignore_ascii_case(G733_PRODUCT_ID))
            == Some(true)
            && d.get("id_vendor").and_then(|v| v.as_str()).map(|s| s.eq_ignore_ascii_case(LOGITECH_VENDOR_ID))
                != Some(false)
    });
    let Some(dev) = dev else {
        return HeadsetStatus::NotConnected;
    };

    let strings = |key: &str| -> Vec<String> {
        dev.get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    let capabilities = strings("capabilities_str");
    let readable = strings("readable_capabilities_str");
    let battery_error = dev
        .get("errors")
        .and_then(|e| e.get("battery"))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let battery = if !capabilities.iter().any(|c| c == "battery") {
        Battery::NotSupported
    } else {
        let b = dev.get("battery");
        let status = b.and_then(|b| b.get("status")).and_then(|s| s.as_str()).unwrap_or("");
        let level = b.and_then(|b| b.get("level")).and_then(|l| l.as_i64()).unwrap_or(-1);
        let valid = (0..=100).contains(&level);
        match status {
            "BATTERY_AVAILABLE" if valid => Battery::Level { percent: level as u8, charging: false },
            "BATTERY_CHARGING" if valid => Battery::Level { percent: level as u8, charging: true },
            "BATTERY_CHARGING" => Battery::Charging,
            _ => Battery::Unavailable(battery_error.unwrap_or_else(|| {
                if status.is_empty() { "Nema podatka o bateriji".into() } else { status.to_string() }
            })),
        }
    };

    HeadsetStatus::Ready(Headset {
        device: dev.get("device").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        product: dev.get("product").and_then(|v| v.as_str()).unwrap_or("G733").to_string(),
        capabilities,
        readable,
        battery,
    })
}
