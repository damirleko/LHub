//! Helpers shared by the test files; not every file uses all of them.
#![allow(dead_code)]

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lhub::headset::{Battery, Headset, HeadsetStatus};
use lhub::mouse::{self, Mouse, MouseStatus, PropertyBus};

/// Writing without the real waits.
pub const NOW: lhub::edit::Timing = lhub::edit::Timing::TEST;

pub fn read(bus: &dyn PropertyBus) -> Mouse {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => m,
        other => panic!("not ready: {other:?}"),
    }
}

/// What headsetcontrol says about the G733.
pub fn status(battery: Battery) -> HeadsetStatus {
    HeadsetStatus::Ready(Headset { capabilities: vec!["battery".into()], battery })
}

pub fn level(percent: u8) -> HeadsetStatus {
    status(Battery::Level { percent, charging: false })
}

pub fn charging(percent: u8) -> HeadsetStatus {
    status(Battery::Level { percent, charging: true })
}

pub fn off() -> HeadsetStatus {
    status(Battery::Unavailable("BATTERY_UNAVAILABLE".into()))
}

/// A path of its own in the temporary folder, removed when dropped (also when the test fails).
pub struct TempDir(PathBuf);

impl Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // A test may have put a plain file here.
        let _ = std::fs::remove_dir_all(&self.0).or_else(|_| std::fs::remove_file(&self.0));
    }
}

/// Nothing is there yet. Every call gives another path, also for the same `name`.
pub fn temp_dir(name: &str) -> TempDir {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = TempDir(std::env::temp_dir().join(format!("lhub-test-{}-{n}-{name}", std::process::id())));
    // Left by an earlier run with the same process number.
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Like `temp_dir`, with the folder made.
pub fn new_temp_dir(name: &str) -> TempDir {
    let dir = temp_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The same numbers in every run (xorshift).
pub struct Rng(u64);

impl Rng {
    pub fn seeded(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}
