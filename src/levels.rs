//! DPI level rules for the "DPI" card: what a click on a level does, which labels a level
//! carries and when the "Uključena" / "Zadana" switches may be used.
//! Only the collected (unwritten) mouse model is changed here; writing stays in `edit`.

use crate::mouse::{Dpi, Profile, Resolution};

/// Small labels under a level tile. One level can carry two (e.g. "aktivna" and "zadana").
pub fn tags(r: &Resolution) -> Vec<&'static str> {
    let mut v = Vec::new();
    if r.disabled {
        v.push("isključena");
    }
    if r.active {
        v.push("aktivna");
    }
    if r.default {
        v.push("zadana");
    }
    v
}

/// Click on a level tile: only opens the level for editing (enabled or not). The active level
/// never changes here; that is `make_active` ("Postavi kao aktivnu"). Returns the level to open.
pub fn click(p: &Profile, index: u32) -> Option<u32> {
    p.resolutions.iter().any(|r| r.index == index).then_some(index)
}

/// Why "Postavi kao aktivnu" cannot be used on this level (`None` = it can).
pub fn activate_blocked(r: &Resolution) -> Option<&'static str> {
    if r.active {
        Some("Ova razina je već aktivna.")
    } else if r.disabled {
        Some("Isključena razina ne može biti aktivna. Prvo je uključi.")
    } else {
        None
    }
}

/// "Postavi kao aktivnu": makes an enabled level the active one.
pub fn make_active(p: &mut Profile, index: u32) -> Result<(), &'static str> {
    let r = p.resolutions.iter().find(|r| r.index == index).ok_or("Nema te razine.")?;
    if r.disabled {
        return Err("Isključena razina ne može biti aktivna. Prvo je uključi.");
    }
    for x in &mut p.resolutions {
        x.active = x.index == index;
    }
    Ok(())
}

/// Why the "Uključena" switch cannot be turned off for this level (`None` = it can).
pub fn disable_blocked(r: &Resolution) -> Option<&'static str> {
    match (r.active, r.default) {
        (true, true) => Some("Aktivna i zadana razina ne može se isključiti."),
        (true, false) => Some("Aktivna razina ne može se isključiti."),
        (false, true) => Some("Zadana razina ne može se isključiti. Prvo uključi Zadanu na drugoj razini."),
        _ => None,
    }
}

/// Why the "Zadana" switch cannot be changed for this level (`None` = it can be switched on).
pub fn default_blocked(r: &Resolution) -> Option<&'static str> {
    if r.default {
        Some("Zadana se mijenja tako da je uključiš na drugoj razini.")
    } else if r.disabled {
        Some("Isključena razina ne može biti zadana.")
    } else {
        None
    }
}

/// Switches a level on or off. Turning off the active or the default level is refused.
pub fn set_enabled(p: &mut Profile, index: u32, on: bool) -> Result<(), &'static str> {
    let r = p.resolutions.iter_mut().find(|r| r.index == index).ok_or("Nema te razine.")?;
    if !on {
        if let Some(why) = disable_blocked(r) {
            return Err(why);
        }
    }
    if on && r.disabled {
        // A switched-off level holds the smallest value (100): starting there would make the
        // mouse unusably slow, so it starts at 800 DPI (or the nearest value the mouse accepts).
        let d = match r.dpi {
            Dpi::Single(d) => d,
            Dpi::Xy(x, _) => x,
        };
        let smallest = r.supported.iter().copied().min().unwrap_or(100);
        if d <= smallest {
            let start = r.supported.iter().copied().filter(|v| *v >= ENABLED_START_DPI).min();
            r.dpi = Dpi::Single(if r.supported.is_empty() { ENABLED_START_DPI } else { start.unwrap_or(d) });
        }
    }
    r.disabled = !on;
    Ok(())
}

/// Starting value of a level that is switched on.
pub const ENABLED_START_DPI: u32 = 800;

/// Makes this level the default one (the previous default loses it). Only enabled levels.
pub fn make_default(p: &mut Profile, index: u32) -> Result<(), &'static str> {
    let r = p.resolutions.iter().find(|r| r.index == index).ok_or("Nema te razine.")?;
    if r.disabled {
        return Err("Isključena razina ne može biti zadana.");
    }
    for x in &mut p.resolutions {
        x.default = x.index == index;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Step 4g: values the mouse has but libratbag does not list
// ---------------------------------------------------------------------------

/// The value of a level (x for a separate x/y value).
pub fn value(r: &Resolution) -> u32 {
    match r.dpi {
        Dpi::Single(d) => d,
        Dpi::Xy(x, _) => x,
    }
}

/// A value the mouse has but is not on libratbag's list (libratbag 0.18 accepts only listed
/// values): once it is changed, it can never be set again, not by hand and not from the first copy.
pub fn is_special(r: &Resolution) -> bool {
    !r.supported.is_empty()
        && match r.dpi {
            Dpi::Single(d) => !r.supported.contains(&d),
            Dpi::Xy(x, y) => !r.supported.contains(&x) || !r.supported.contains(&y),
        }
}

/// Tooltip of a special value.
pub fn special_tip(value: &str) -> String {
    format!("{value} je posebna vrijednost. Ako je promijeniš, više je nećeš moći vratiti.")
}

/// Added to a confirmation line that loses a special value.
pub fn lost_note(value: &str) -> String {
    format!("Vrijednost {value} se poslije ne može vratiti.")
}

/// Values a level can be set to: the ones the mouse offers plus the value it had when read
/// (`read`), in its place by size (e.g. 2950 between 2800 and 3000), so it can be chosen again
/// before anything is written.
pub fn choices(r: &Resolution, read: Option<&Resolution>) -> Vec<u32> {
    let mut v = r.supported.clone();
    if let Some(old) = read {
        let d = value(old);
        if !v.contains(&d) {
            v.push(d);
        }
    }
    v.sort_unstable();
    v
}
