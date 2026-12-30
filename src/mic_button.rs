//! The microphone button on the G733. The headset tells nobody whether it is muted: each press only
//! sends one report, so the state is counted from the last time the headset was switched on. The
//! receiver's hidraw node is only read, without a lock, so headsetcontrol and the LHub window are
//! not in the way. Sound is not listened to: an unmuted microphone can send pure zeros in silence.
//!
//! When the microphone is on again (the rule, all in this file):
//! - the headset announces itself (`announces`), unless the charger was just plugged or unplugged;
//! - or the battery readings saw it off for long enough (`MicButton::headset_back`) and nothing was
//!   heard from it since.

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::{g733, hidpp};

/// One press of the button. Muting and unmuting send the same bytes.
const PRESS: [u8; 2] = [0x08, 0x00];
/// The same news about the charger can come twice.
const REPEAT: Duration = Duration::from_secs(5);

/// The message the headset sends by itself when it connects and when the charger changes: the
/// event of feature 0x1F20 (`11 ff <index> 00 <millivolts> <flags>`, as in Linux's
/// hid-logitech-hidpp). Returns whether it is on the charger. The feature index is not known
/// without asking, so the battery voltage has to make sense instead.
fn announces(report: &[u8]) -> Option<bool> {
    let [0x11, 0xFF, _, 0x00, high, low, flags @ (0x01 | 0x03 | 0x07), rest @ ..] = report else { return None };
    let millivolts = u16::from_be_bytes([*high, *low]);
    ((3000..5000).contains(&millivolts) && rest.iter().all(|b| *b == 0)).then_some(*flags != 0x01)
}

/// What is kept across restarts of the service (not of the computer).
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    muted: bool,
}

#[derive(Default)]
pub struct MicButton {
    muted: bool,
    file: Option<PathBuf>,
    charging: bool,
    unplugged: Option<Instant>,
    /// Seen off by a reading, and not heard from since.
    silent: bool,
}

impl MicButton {
    /// Remembers in `file`. A missing or damaged file means the microphone is on.
    pub fn new(file: PathBuf) -> Self {
        let saved: Option<Saved> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
        MicButton { muted: saved.unwrap_or_default().muted, file: Some(file), ..Self::default() }
    }

    /// One report from the receiver. For a press, whether the microphone is now muted.
    pub fn report(&mut self, report: &[u8]) -> Option<bool> {
        if report == PRESS {
            self.silent = false;
            self.set(!self.muted);
            return Some(self.muted);
        }
        let charging = announces(report)?;
        self.silent = false;
        if self.charging && !charging {
            self.unplugged = Some(Instant::now());
        }
        self.charging = charging;
        if !charging && self.unplugged.is_none_or(|t| t.elapsed() > REPEAT) {
            self.set(false);
        }
        None
    }

    /// A battery reading of a headset that is on.
    pub fn on_charger(&mut self, charging: bool) {
        self.charging = charging;
    }

    /// A reading saw the headset go off.
    pub fn headset_off(&mut self) {
        self.silent = true;
    }

    /// A reading sees it on again; `switched_off` is false after a short drop of the radio link.
    pub fn headset_back(&mut self, switched_off: bool) {
        if switched_off && self.silent {
            self.set(false);
        }
        self.silent = false;
    }

    fn set(&mut self, muted: bool) {
        if self.muted == muted {
            return;
        }
        self.muted = muted;
        if let Some(file) = &self.file {
            if let Err(e) = crate::watch::write_json(file, &Saved { muted }) {
                eprintln!("Ne mogu zapamtiti stanje mikrofona: {e}");
            }
        }
    }
}

pub fn lock(button: &Mutex<MicButton>) -> MutexGuard<'_, MicButton> {
    button.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The receiver's node, for reading only.
pub fn open_real() -> Option<std::fs::File> {
    hidpp::find_hidraw(g733::VENDOR_ID, g733::PRODUCT_ID).iter().find_map(|node| {
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(node).ok()
    })
}

/// Follows the button for ever. A missing or unplugged receiver is looked for again every `retry`.
pub fn follow(
    button: &Mutex<MicButton>,
    retry: Duration,
    open: &mut dyn FnMut() -> Option<std::fs::File>,
    send: &mut dyn FnMut(bool),
) {
    loop {
        if let Some(node) = open() {
            listen(node, button, send);
        }
        std::thread::sleep(retry);
    }
}

/// Sleeps until the receiver says something; returns when it is gone. Of presses that are already
/// waiting only the last is sent: the others are no longer true.
fn listen(mut node: std::fs::File, button: &Mutex<MicButton>, send: &mut dyn FnMut(bool)) {
    let mut buf = [0u8; 64];
    let mut unsent = None;
    loop {
        let mut pfd = libc::pollfd { fd: node.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for an open file descriptor.
        let ready = unsafe { libc::poll(&mut pfd, 1, if unsent.is_some() { 0 } else { -1 }) };
        if ready == 0 {
            if let Some(muted) = unsent.take() {
                send(muted);
            }
            continue;
        }
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        match node.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => unsent = lock(button).report(&buf[..n]).or(unsent),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && pfd.revents == libc::POLLIN => {}
            Err(_) => break,
        }
    }
    if let Some(muted) = unsent {
        send(muted);
    }
}
