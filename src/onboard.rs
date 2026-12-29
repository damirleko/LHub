//! Step 4e: which profile and DPI level the G502 HERO really uses, read straight from the mouse
//! over HID++ 2.0 (feature 0x8100 "onboard profiles"), not from ratbagd.
//!
//! ratbagd 0.18 reads the active profile and level only when it starts, never sees presses of
//! G7/G8/G9, and reads the mouse's profile number (counted from 1) as an index counted from 0.
//! So `IsActive` from ratbagd is never used for the active profile or level.
//!
//! Only five functions of 0x8100 are used (see `MOUSE_ALLOWED`), checked before a byte is sent:
//! - fn 2: mode (1 = profiles from the mouse's memory)
//! - fn 3: set the current profile, parameters [0, profile counted from 1]
//! - fn 4: current profile, second byte of the reply, counted from 1
//! - fn 11: current DPI level, first byte, counted from 0
//! - fn 12: set the DPI level, parameter [level counted from 0]
//!
//! Reading or writing the mouse's memory and firmware are not possible through this module.
//! The feature index is always looked up through the root feature; replies are recognised by our
//! own software ID, so this works while ratbagd uses the same device.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hidpp::{Allowed, HidTransport, Hidpp, HidppError, Hidraw, FEATURE_ROOT};

pub const FEATURE_ONBOARD: u16 = 0x8100;
pub const FN_GET_MODE: u8 = 2;
pub const FN_SET_PROFILE: u8 = 3;
pub const FN_GET_PROFILE: u8 = 4;
pub const FN_GET_LEVEL: u8 = 11;
pub const FN_SET_LEVEL: u8 = 12;
/// Mode reply: profiles from the mouse's own memory.
pub const MODE_ONBOARD: u8 = 1;

/// The only HID++ calls made to the mouse.
pub const MOUSE_ALLOWED: Allowed = &[
    (FEATURE_ROOT, &[0]),
    (FEATURE_ONBOARD, &[FN_GET_MODE, FN_SET_PROFILE, FN_GET_PROFILE, FN_GET_LEVEL, FN_SET_LEVEL]),
];

pub const VENDOR_ID: u16 = 0x046d;
pub const PRODUCT_ID: u16 = 0xc08b;
/// The G502 HERO speaks HID++ on its second USB interface (input1).
pub const HIDPP_INTERFACE: &str = ":1.1";

/// What the mouse uses right now. Both counted from 0, like ratbagd's `Index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    pub profile: u32,
    pub level: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveError {
    /// No hidraw node of the mouse's HID++ interface.
    NotFound,
    /// The node exists but cannot be opened (e.g. the udev rule is missing).
    NoAccess(String),
    /// The mouse does not use its own profiles (host mode): the numbers would mean nothing.
    NotOnboard(u8),
    /// The mouse answered something impossible (e.g. profile 0).
    Strange(String),
    Hidpp(HidppError),
}

impl LiveError {
    pub fn text(&self) -> String {
        match self {
            LiveError::NotFound => "HID++ sučelje miša (046d:c08b, input1) nije pronađeno".into(),
            LiveError::NoAccess(e) => format!("HID++ sučelje miša ne može se otvoriti ({e})"),
            LiveError::NotOnboard(m) => format!("miš ne koristi profile iz svoje memorije (način {m})"),
            LiveError::Strange(e) => format!("miš je javio neočekivanu vrijednost: {e}"),
            LiveError::Hidpp(e) => e.text().replace("slušalice", "miš"),
        }
    }
}

impl From<HidppError> for LiveError {
    fn from(e: HidppError) -> Self {
        LiveError::Hidpp(e)
    }
}

/// Reads and switches the mouse's current profile and level. The real one is `HidppMouse`.
pub trait LiveMouse {
    fn read(&mut self) -> Result<Live, LiveError>;
    /// fn 3. `profile` counted from 0.
    fn set_profile(&mut self, profile: u32) -> Result<(), LiveError>;
    /// fn 12. `level` counted from 0; applies to the profile the mouse uses.
    fn set_level(&mut self, level: u32) -> Result<(), LiveError>;
}

/// The mouse over HID++ 2.0, limited to `MOUSE_ALLOWED`.
pub struct HidppMouse<T: HidTransport> {
    pub hidpp: Hidpp<T>,
}

impl<T: HidTransport> HidppMouse<T> {
    pub fn new(transport: T) -> Self {
        HidppMouse { hidpp: Hidpp::with_allowed(transport, MOUSE_ALLOWED) }
    }
}

impl<T: HidTransport> LiveMouse for HidppMouse<T> {
    fn read(&mut self) -> Result<Live, LiveError> {
        let mode = self.hidpp.call(FEATURE_ONBOARD, FN_GET_MODE, &[])?[0];
        if mode != MODE_ONBOARD {
            return Err(LiveError::NotOnboard(mode));
        }
        let p = self.hidpp.call(FEATURE_ONBOARD, FN_GET_PROFILE, &[])?[1];
        if p == 0 {
            return Err(LiveError::Strange("profil 0".into()));
        }
        let level = self.hidpp.call(FEATURE_ONBOARD, FN_GET_LEVEL, &[])?[0];
        Ok(Live { profile: p as u32 - 1, level: level as u32 })
    }

    fn set_profile(&mut self, profile: u32) -> Result<(), LiveError> {
        let n = u8::try_from(profile + 1).map_err(|_| LiveError::Strange(format!("profil {profile}")))?;
        self.hidpp.call(FEATURE_ONBOARD, FN_SET_PROFILE, &[0, n])?;
        Ok(())
    }

    fn set_level(&mut self, level: u32) -> Result<(), LiveError> {
        let n = u8::try_from(level).map_err(|_| LiveError::Strange(format!("razina {level}")))?;
        self.hidpp.call(FEATURE_ONBOARD, FN_SET_LEVEL, &[n])?;
        Ok(())
    }
}

/// hidraw nodes of the mouse's HID++ interface (input1), found through sysfs.
pub fn find_nodes(sys: &Path) -> Vec<PathBuf> {
    crate::hidpp::find_hidraw_in(sys, VENDOR_ID, PRODUCT_ID)
        .into_iter()
        .filter(|dev| {
            let name = dev.file_name().map(|n| n.to_owned()).unwrap_or_default();
            std::fs::canonicalize(sys.join(name).join("device"))
                .map(|p| p.to_string_lossy().contains(&format!("{HIDPP_INTERFACE}/")))
                .unwrap_or(false)
        })
        .collect()
}

/// Opens the real mouse (no root: the udev rule gives the logged-in person access).
pub fn open_real() -> Result<HidppMouse<Hidraw>, LiveError> {
    let nodes = find_nodes(Path::new("/sys/class/hidraw"));
    let Some(node) = nodes.first() else { return Err(LiveError::NotFound) };
    Hidraw::open(node).map(HidppMouse::new).map_err(|e| LiveError::NoAccess(e.to_string()))
}

/// Reads the real mouse once (read functions only: fn 2, fn 4, fn 11).
pub fn read_real() -> Result<Live, LiveError> {
    open_real()?.read()
}

/// Switches the profile with fn 3, then reads back. Returns what the mouse reports afterwards.
pub fn switch_profile(m: &mut dyn LiveMouse, profile: u32) -> Result<Live, String> {
    m.set_profile(profile).map_err(|e| format!("Miš nije prebačen na profil {}: {}.", profile + 1, e.text()))?;
    let now = m.read().map_err(|e| format!("Nakon prebacivanja miš se ne može pročitati: {}.", e.text()))?;
    if now.profile != profile {
        return Err(format!("Miš je trebao prijeći na profil {}, a javlja profil {}.", profile + 1, now.profile + 1));
    }
    Ok(now)
}

/// Sets the DPI level with fn 12, only when the mouse uses `profile`; then reads back.
pub fn switch_level(m: &mut dyn LiveMouse, profile: u32, level: u32) -> Result<Live, String> {
    let now = m.read().map_err(|e| format!("Miš se ne može pročitati: {}.", e.text()))?;
    if now.profile != profile {
        return Err(format!(
            "Miš koristi profil {}, a ne profil {}. Prvo prebaci miš na profil {}.",
            now.profile + 1,
            profile + 1,
            profile + 1
        ));
    }
    m.set_level(level).map_err(|e| format!("Razina {} nije postavljena: {}.", level + 1, e.text()))?;
    let after = m.read().map_err(|e| format!("Nakon postavljanja miš se ne može pročitati: {}.", e.text()))?;
    if after != (Live { profile, level }) {
        return Err(format!(
            "Miš je trebao koristiti razinu {}, a javlja profil {}, razinu {}.",
            level + 1,
            after.profile + 1,
            after.level + 1
        ));
    }
    Ok(after)
}

/// Puts the mouse back on `want`: first fn 3 (profile), then fn 12 (level), then reads back.
pub fn put_back(m: &mut dyn LiveMouse, want: Live) -> Result<Live, String> {
    m.set_profile(want.profile).map_err(|e| format!("Profil {} nije ponovno odabran: {}.", want.profile + 1, e.text()))?;
    m.set_level(want.level).map_err(|e| format!("Razina {} nije ponovno odabrana: {}.", want.level + 1, e.text()))?;
    let now = m.read().map_err(|e| format!("Miš se nakon toga ne može pročitati: {}.", e.text()))?;
    if now != want {
        return Err(format!(
            "Miš je trebao ostati na profilu {}, razini {}, a javlja profil {}, razinu {}.",
            want.profile + 1,
            want.level + 1,
            now.profile + 1,
            now.level + 1
        ));
    }
    Ok(now)
}
