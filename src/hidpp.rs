//! Minimal HID++ 2.0 client for the G733 headset over hidraw.
//!
//! Message: 20 bytes `0x11, 0xFF, feature index, (function << 4) | swid, parameters...`.
//! swid is random 1–15. A reply must carry the same feature index (byte 3) and the same
//! function/swid byte (byte 4). An error reply has 0xFF or 0x8F as byte 3, followed by the
//! feature index, the function/swid byte and the error code. Each request waits at most 1 s.
//!
//! Feature indexes are never hard-coded: each connection asks the root feature (index 0,
//! function 0, parameters = feature ID high byte, low byte).
//!
//! Each session has its own allow list (`HEADSET_ALLOWED`, `onboard::MOUSE_ALLOWED`); only the
//! features (and functions) listed there can be used. Anything else (e.g. 0x8010 G-keys or a
//! firmware feature) is refused before a byte is sent.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const REPORT_LONG: u8 = 0x11;
pub const DEVICE_INDEX: u8 = 0xFF;
pub const REPORT_LEN: usize = 20;
pub const TIMEOUT: Duration = Duration::from_secs(1);

pub const FEATURE_ROOT: u16 = 0x0000;
pub const FEATURE_EQUALIZER: u16 = 0x8310;
pub const FEATURE_SIDETONE: u16 = 0x8300;
pub const FEATURE_POWER: u16 = 0x1F20;
pub const FEATURE_LEDS: u16 = 0x8070;

/// The only features this app talks to on the headset.
pub const ALLOWED_FEATURES: [u16; 5] =
    [FEATURE_ROOT, FEATURE_EQUALIZER, FEATURE_SIDETONE, FEATURE_POWER, FEATURE_LEDS];

/// What one session may call: (feature, functions). An empty function list = any function.
pub type Allowed = &'static [(u16, &'static [u8])];

/// Headset (G733): the five features of step 4, any of their functions.
pub const HEADSET_ALLOWED: Allowed = &[
    (FEATURE_ROOT, &[]),
    (FEATURE_EQUALIZER, &[]),
    (FEATURE_SIDETONE, &[]),
    (FEATURE_POWER, &[]),
    (FEATURE_LEDS, &[]),
];

/// Software IDs that other programs use (kernel driver 0x01, libratbag 0x04): never ours, so a
/// reply meant for them is never taken for ours.
const FOREIGN_SWIDS: [u8; 2] = [0x01, 0x04];

#[derive(Debug, Clone, PartialEq)]
pub enum HidppError {
    /// No answer within 1 s (headset off, out of range, or a wrong reply).
    Timeout,
    /// The device answered with an error report (byte 3 = 0xFF or 0x8F).
    Device { report: u8, code: u8 },
    /// The receiver refused even the feature lookup (index 0): the headset behind it is not
    /// reachable. Seen on the real G733 receiver when the headset is off: 0xFF / 0x05.
    Unreachable { report: u8, code: u8 },
    /// The headset does not have this feature.
    FeatureMissing(u16),
    /// This app is not allowed to use this feature.
    NotAllowed(u16),
    /// This app is not allowed to use this function of the feature.
    NotAllowedFunction(u16, u8),
    Io(String),
}

impl HidppError {
    /// True when the headset itself is not answering (off or out of range).
    pub fn means_offline(&self) -> bool {
        matches!(
            self,
            HidppError::Timeout
                | HidppError::Device { report: 0x8F, .. }
                // The real G733 receiver answers 0xFF/0x05 to every feature call while the
                // headset is off (seen 2026-12-29), even though feature lookups still work.
                | HidppError::Device { report: 0xFF, code: 0x05 }
                | HidppError::Unreachable { .. }
        )
    }

    pub fn text(&self) -> String {
        match self {
            HidppError::Timeout => "slušalice nisu odgovorile unutar 1 s".into(),
            HidppError::Device { report, code } => {
                format!("javljena greška 0x{report:02X}/0x{code:02X} — {}", error_name(*report, *code))
            }
            HidppError::Unreachable { report, code } => {
                format!("prijemnik ne dohvaća slušalice (greška 0x{report:02X}/0x{code:02X})")
            }
            HidppError::FeatureMissing(id) => format!("slušalice nemaju funkciju 0x{id:04X}"),
            HidppError::NotAllowed(id) => format!("funkcija 0x{id:04X} nije dopuštena u ovoj aplikaciji"),
            HidppError::NotAllowedFunction(id, f) => format!("poziv {f} funkcije 0x{id:04X} nije dopušten u ovoj aplikaciji"),
            HidppError::Io(e) => format!("greška veze: {e}"),
        }
    }
}

fn error_name(report: u8, code: u8) -> &'static str {
    if report == 0x8F {
        return match code {
            0x04 => "veza nije uspjela",
            0x07 => "zauzeto",
            0x08 => "nepoznat uređaj",
            0x09 => "uređaj nije dostupan",
            0x0A => "zahtjev nije dostupan",
            _ => "HID++ 1.0 greška",
        };
    }
    match code {
        0x02 => "neispravan parametar",
        0x03 => "izvan raspona",
        0x04 => "hardverska greška",
        0x05 => "prijemnik ne dohvaća slušalice",
        0x06 => "neispravan indeks funkcionalnosti",
        0x07 => "neispravna funkcija",
        0x08 => "zauzeto",
        0x09 => "nije podržano",
        _ => "nepoznata greška",
    }
}

/// Raw report transport; the real one is hidraw, tests use a fake headset.
pub trait HidTransport {
    fn write_report(&mut self, report: &[u8]) -> io::Result<()>;
    /// Reads one report, waiting at most `timeout`. `Ok(0)` means nothing arrived in time.
    fn read_report(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
}

/// The real hidraw device node.
pub struct Hidraw {
    file: std::fs::File,
    pub path: PathBuf,
    /// Kept for as long as the node is open (headset only, see `headset::lock_headset`).
    pub lock: Option<crate::headset::DeviceLock>,
}

impl Hidraw {
    pub fn open(path: &Path) -> io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        Ok(Hidraw { file, path: path.to_path_buf(), lock: None })
    }
}

impl HidTransport for Hidraw {
    fn write_report(&mut self, report: &[u8]) -> io::Result<()> {
        self.file.write_all(report)
    }

    fn read_report(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        use std::os::unix::io::AsRawFd;
        let mut pfd = libc::pollfd { fd: self.file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd for an open file descriptor.
        let n = unsafe { libc::poll(&mut pfd, 1, ms) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Ok(0);
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "uređaj je odspojen"));
        }
        match self.file.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
            Err(e) => Err(e),
        }
    }
}

/// Finds the hidraw node of a USB device by vendor/product ID through sysfs.
pub fn find_hidraw(vendor: u16, product: u16) -> Vec<PathBuf> {
    find_hidraw_in(Path::new("/sys/class/hidraw"), vendor, product)
}

pub fn find_hidraw_in(sys: &Path, vendor: u16, product: u16) -> Vec<PathBuf> {
    let want = format!("{vendor:08X}:{product:08X}");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(sys) else { return out };
    let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        let uevent = sys.join(&name).join("device/uevent");
        let Ok(text) = std::fs::read_to_string(&uevent) else { continue };
        let hit = text.lines().any(|l| {
            l.strip_prefix("HID_ID=")
                .map(|id| id.to_uppercase().ends_with(&want))
                .unwrap_or(false)
        });
        if hit {
            out.push(PathBuf::from("/dev").join(&name));
        }
    }
    out
}

/// Small random source for swid (no extra crate needed).
struct Swid(u64);

impl Swid {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9)
            ^ (std::process::id() as u64).rotate_left(32);
        Swid(seed | 1)
    }
    fn next(&mut self) -> u8 {
        // xorshift64
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        let id = (x % 15) as u8 + 1;
        if FOREIGN_SWIDS.contains(&id) {
            return self.next();
        }
        id
    }
}

/// A HID++ 2.0 session. Feature indexes are looked up per session.
pub struct Hidpp<T: HidTransport> {
    pub transport: T,
    features: HashMap<u16, (u8, u8)>,
    swid: Swid,
    pub timeout: Duration,
    allowed: Allowed,
}

impl<T: HidTransport> Hidpp<T> {
    /// A headset session (features of `HEADSET_ALLOWED`).
    pub fn new(transport: T) -> Self {
        Self::with_allowed(transport, HEADSET_ALLOWED)
    }

    /// A session that may only call what `allowed` lists.
    pub fn with_allowed(transport: T, allowed: Allowed) -> Self {
        Hidpp { transport, features: HashMap::new(), swid: Swid::new(), timeout: TIMEOUT, allowed }
    }

    fn feature_allowed(&self, id: u16) -> bool {
        self.allowed.iter().any(|(f, _)| *f == id)
    }

    fn function_allowed(&self, id: u16, function: u8) -> bool {
        self.allowed.iter().any(|(f, fns)| *f == id && (fns.is_empty() || fns.contains(&function)))
    }

    /// Sends one request to `index` and waits for the matching reply.
    /// Returns the 16 parameter bytes of the reply.
    fn raw_request(&mut self, index: u8, function: u8, params: &[u8]) -> Result<Vec<u8>, HidppError> {
        let swid = self.swid.next();
        let fs = (function << 4) | swid;
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = REPORT_LONG;
        msg[1] = DEVICE_INDEX;
        msg[2] = index;
        msg[3] = fs;
        for (i, p) in params.iter().take(REPORT_LEN - 4).enumerate() {
            msg[4 + i] = *p;
        }
        self.transport.write_report(&msg).map_err(|e| HidppError::Io(e.to_string()))?;
        let deadline = Instant::now() + self.timeout;
        let mut buf = [0u8; 64];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(HidppError::Timeout);
            }
            let n = self.transport.read_report(&mut buf, left).map_err(|e| HidppError::Io(e.to_string()))?;
            if n == 0 {
                return Err(HidppError::Timeout);
            }
            let r = &buf[..n];
            if n < 5 || !(r[0] == 0x10 || r[0] == 0x11 || r[0] == 0x12) {
                continue; // not HID++ (or too short): ignore
            }
            if (r[2] == 0xFF || r[2] == 0x8F) && r[3] == index && r[4] == fs {
                return Err(HidppError::Device { report: r[2], code: r.get(5).copied().unwrap_or(0) });
            }
            if r[2] == index && r[3] == fs {
                let mut out = r[4..].to_vec();
                out.resize(16, 0);
                return Ok(out);
            }
            // Anything else (notifications, replies to other requests) is skipped.
        }
    }

    /// Asks the root feature where `id` lives. Returns (index, version).
    pub fn feature(&mut self, id: u16) -> Result<(u8, u8), HidppError> {
        if !self.feature_allowed(id) {
            return Err(HidppError::NotAllowed(id));
        }
        if id == FEATURE_ROOT {
            return Ok((0, 0));
        }
        if let Some(f) = self.features.get(&id) {
            return Ok(*f);
        }
        let r = self.raw_request(0x00, 0x0, &[(id >> 8) as u8, id as u8]).map_err(|e| match e {
            HidppError::Device { report, code } => HidppError::Unreachable { report, code },
            other => other,
        })?;
        if r[0] == 0 {
            return Err(HidppError::FeatureMissing(id));
        }
        let f = (r[0], r[2]);
        self.features.insert(id, f);
        Ok(f)
    }

    /// Calls `function` of feature `id` (only allowed features).
    pub fn call(&mut self, id: u16, function: u8, params: &[u8]) -> Result<Vec<u8>, HidppError> {
        if !self.feature_allowed(id) {
            return Err(HidppError::NotAllowed(id));
        }
        if !self.function_allowed(id, function) {
            // Refused before a single byte is sent.
            return Err(HidppError::NotAllowedFunction(id, function));
        }
        let (index, _) = self.feature(id)?;
        self.raw_request(index, function, params)
    }
}
