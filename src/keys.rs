//! "Druga tipka…": turns a key press caught in the window into a mouse button action.
//! A key or combination (e.g. Ctrl+Shift+T) is always sent as a short macro: press the
//! modifiers, tap the key, release the modifiers in reverse order (see Piper issue 1076).

use crate::mouse::{MacroEvent, Mapping};

pub const KEY_ESC: u32 = 1;
pub const KEY_LEFTCTRL: u32 = 29;
pub const KEY_LEFTSHIFT: u32 = 42;
pub const KEY_LEFTALT: u32 = 56;
pub const KEY_LEFTMETA: u32 = 125;
/// evdev codes of modifier keys (both sides, AltGr, Super).
pub const MODIFIER_KEYS: [u32; 8] = [29, 42, 54, 56, 97, 100, 125, 126];

/// Modifiers held while a key was pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_: bool,
}

impl Mods {
    fn codes(&self) -> Vec<u32> {
        let mut v = Vec::new();
        if self.ctrl {
            v.push(KEY_LEFTCTRL);
        }
        if self.shift {
            v.push(KEY_LEFTSHIFT);
        }
        if self.alt {
            v.push(KEY_LEFTALT);
        }
        if self.super_ {
            v.push(KEY_LEFTMETA);
        }
        v
    }
}

/// Result of one key press in the "Druga tipka…" window.
#[derive(Debug, Clone, PartialEq)]
pub enum Captured {
    /// Esc: nothing changes.
    Cancel,
    /// Only a modifier so far (e.g. Ctrl held): keep waiting for the key.
    Waiting,
    /// The action to give the button.
    Action(Mapping),
}

/// `hw_keycode` is the keycode GTK reports on Linux (evdev code + 8).
pub fn capture(hw_keycode: u32, mods: Mods) -> Captured {
    let Some(key) = hw_keycode.checked_sub(8).filter(|k| *k > 0) else {
        return Captured::Waiting;
    };
    if key == KEY_ESC {
        return Captured::Cancel;
    }
    if MODIFIER_KEYS.contains(&key) {
        return Captured::Waiting;
    }
    Captured::Action(combo_macro(&mods.codes(), key))
}

/// Press modifiers, tap the key, release modifiers in reverse order.
pub fn combo_macro(mods: &[u32], key: u32) -> Mapping {
    let mut ev: Vec<MacroEvent> = mods.iter().map(|m| MacroEvent::Press(*m)).collect();
    ev.push(MacroEvent::Press(key));
    ev.push(MacroEvent::Release(key));
    ev.extend(mods.iter().rev().map(|m| MacroEvent::Release(*m)));
    Mapping::Macro(ev)
}

/// If a macro is exactly a key or combination made by `combo_macro`, its modifiers and key.
pub fn combo_of(ev: &[MacroEvent]) -> Option<(Vec<u32>, u32)> {
    let n = ev.len();
    if n < 2 || !n.is_multiple_of(2) {
        return None;
    }
    let m = (n - 2) / 2;
    let mut mods = Vec::new();
    for e in &ev[..m] {
        match e {
            MacroEvent::Press(k) if MODIFIER_KEYS.contains(k) => mods.push(*k),
            _ => return None,
        }
    }
    let key = match (&ev[m], &ev[m + 1]) {
        (MacroEvent::Press(a), MacroEvent::Release(b)) if a == b => *a,
        _ => return None,
    };
    let releases: Vec<u32> = ev[m + 2..]
        .iter()
        .map(|e| if let MacroEvent::Release(k) = e { Some(*k) } else { None })
        .collect::<Option<_>>()?;
    let expected: Vec<u32> = mods.iter().rev().copied().collect();
    (releases == expected).then_some((mods, key))
}
