//! Croatian display texts for values read from the devices.

use std::sync::RwLock;

use crate::mouse::{LedMode, MacroEvent, Mapping};

/// Physical name of a G502 HERO button by ratbagd index.
/// Estimated from the factory default mapping; not confirmed by pressing each button.
pub fn g502_button_name(index: u32) -> String {
    match index {
        0 => "Lijeva tipka".into(),
        1 => "Desna tipka".into(),
        2 => "Klik kotačića".into(),
        3 => "Bočna tipka natrag (G4)".into(),
        4 => "Bočna tipka naprijed (G5)".into(),
        5 => "Snajperska tipka (G6)".into(),
        6 => "Tipka G7".into(),
        7 => "Tipka G8".into(),
        8 => "Tipka G9".into(),
        9 => "Nagib kotačića desno".into(),
        10 => "Nagib kotačića lijevo".into(),
        n => format!("Tipka {}", n + 1),
    }
}

/// ratbag special actions are encoded as (1 << 30) + n.
const SPECIAL_BASE: u32 = 1 << 30;

pub fn special_name(code: u32) -> String {
    let n = code.wrapping_sub(SPECIAL_BASE);
    match n {
        1 => "Dvoklik",
        2 => "Kotačić lijevo",
        3 => "Kotačić desno",
        4 => "Kotačić gore",
        5 => "Kotačić dolje",
        6 => "Način kotačića",
        7 => "DPI kružno gore",
        8 => "DPI kružno dolje",
        9 => "DPI gore",
        10 => "DPI dolje",
        11 => "Privremeni DPI",
        12 => "Zadani DPI",
        13 => "Sljedeći profil",
        14 => "Prethodni profil (kružno)",
        15 => "Profil gore",
        16 => "Profil dolje",
        17 => "Drugi način (G-shift)",
        18 => "Razina baterije",
        _ => return format!("Posebna radnja {n}"),
    }
    .into()
}

pub fn mouse_button_name(b: u32) -> String {
    match b {
        1 => "Lijevi klik".into(),
        2 => "Desni klik".into(),
        3 => "Srednji klik".into(),
        4 => "Natrag".into(),
        5 => "Naprijed".into(),
        n => format!("Tipka miša {n}"),
    }
}

/// evdev codes of the keys that print a character: what is on them depends on the layout.
const PRINTING_KEYS: [std::ops::RangeInclusive<u32>; 5] = [2..=13, 16..=27, 30..=41, 43..=53, 86..=86];

/// Characters of the keyboard layout in use, by evdev code. Empty = US names.
static LAYOUT: RwLock<Vec<(u32, String)>> = RwLock::new(Vec::new());

/// `char_of` gives the character a key (evdev code) types without modifiers in the current
/// layout. Only names change; the mouse always gets the code.
pub fn set_layout(char_of: impl Fn(u32) -> Option<char>) {
    let names = PRINTING_KEYS
        .into_iter()
        .flatten()
        .filter_map(|code| {
            let c = char_of(code).filter(|c| !c.is_control() && !c.is_whitespace())?;
            let upper = c.to_uppercase();
            Some((code, if upper.len() == 1 { upper.to_string() } else { c.to_string() }))
        })
        .collect();
    *LAYOUT.write().unwrap_or_else(|e| e.into_inner()) = names;
}

/// Name of a Linux evdev key code: as printed on the keyboard in use (see `set_layout`), else the
/// US name; keys without a name show the code.
pub fn key_name(code: u32) -> String {
    if let Some((_, name)) = LAYOUT.read().unwrap_or_else(|e| e.into_inner()).iter().find(|(c, _)| *c == code) {
        return name.clone();
    }
    const LETTERS: [(u32, &str); 26] = [
        (30, "A"), (48, "B"), (46, "C"), (32, "D"), (18, "E"), (33, "F"), (34, "G"), (35, "H"),
        (23, "I"), (36, "J"), (37, "K"), (38, "L"), (50, "M"), (49, "N"), (24, "O"), (25, "P"),
        (16, "Q"), (19, "R"), (31, "S"), (20, "T"), (22, "U"), (47, "V"), (17, "W"), (45, "X"),
        (21, "Y"), (44, "Z"),
    ];
    if let Some((_, l)) = LETTERS.iter().find(|(c, _)| *c == code) {
        return (*l).into();
    }
    match code {
        1 => "Esc".into(),
        2..=10 => (code - 1).to_string(),
        11 => "0".into(),
        14 => "Backspace".into(),
        15 => "Tab".into(),
        28 => "Enter".into(),
        29 => "Ctrl".into(),
        42 => "Shift".into(),
        54 => "Desni Shift".into(),
        56 => "Alt".into(),
        57 => "Razmak".into(),
        12 => "-".into(),
        13 => "=".into(),
        26 => "[".into(),
        27 => "]".into(),
        39 => ";".into(),
        40 => "'".into(),
        41 => "`".into(),
        43 => "\\".into(),
        51 => ",".into(),
        52 => ".".into(),
        53 => "/".into(),
        86 => "<".into(),
        99 => "PrintScreen".into(),
        102 => "Home".into(),
        104 => "PageUp".into(),
        107 => "End".into(),
        109 => "PageDown".into(),
        110 => "Insert".into(),
        111 => "Delete".into(),
        97 => "Desni Ctrl".into(),
        100 => "AltGr".into(),
        125 => "Super".into(),
        59..=68 => format!("F{}", code - 58),
        87 => "F11".into(),
        88 => "F12".into(),
        103 => "Gore".into(),
        105 => "Lijevo".into(),
        106 => "Desno".into(),
        108 => "Dolje".into(),
        113 => "Utišaj".into(),
        114 => "Glasnoća −".into(),
        115 => "Glasnoća +".into(),
        164 => "Pokreni/pauziraj".into(),
        163 => "Sljedeća pjesma".into(),
        165 => "Prethodna pjesma".into(),
        n => format!("kod {n}"),
    }
}

pub fn macro_text(events: &[MacroEvent]) -> String {
    // Collapse "press X, release X" into a single tap for readability.
    let mut parts = Vec::new();
    let mut i = 0;
    while i < events.len() {
        match (&events[i], events.get(i + 1)) {
            (MacroEvent::Press(a), Some(MacroEvent::Release(b))) if a == b => {
                parts.push(format!("↕{}", key_name(*a)));
                i += 2;
                continue;
            }
            (MacroEvent::Press(a), _) => parts.push(format!("↓{}", key_name(*a))),
            (MacroEvent::Release(a), _) => parts.push(format!("↑{}", key_name(*a))),
            (MacroEvent::Wait(ms), _) => parts.push(format!("{ms} ms")),
            (MacroEvent::Other(t, v), _) => parts.push(format!("?{t}:{v}")),
        }
        i += 1;
    }
    if parts.is_empty() {
        "Makro (prazan)".into()
    } else {
        format!("Makro: {}", parts.join(" "))
    }
}

pub fn mapping_text(m: &Mapping) -> String {
    match m {
        Mapping::None => "Isključeno".into(),
        Mapping::Button(b) => mouse_button_name(*b),
        Mapping::Special(s) => special_name(*s),
        Mapping::Key(k) => format!("Tipkovnica: {}", key_name(*k)),
        Mapping::Macro(ev) => macro_text(ev),
        Mapping::Unknown(_) => "Nepoznato".into(),
    }
}

pub fn led_mode_text(m: LedMode) -> String {
    match m {
        LedMode::Off => "Isključeno".into(),
        LedMode::On => "Stalno".into(),
        LedMode::Cycle => "Izmjena boja".into(),
        LedMode::Breathing => "Disanje".into(),
        LedMode::Unknown(n) => format!("Način {n}"),
    }
}

/// G502 HERO LED names by index: zone 1 (index 0) is the "G" logo, zone 2 (index 1) the DPI
/// dashes (confirmed by the person on the real mouse, 2026-12-29).
/// After "Vrati prvu kopiju" when some values could not come back (never "everything is back").
pub const MOUSE_RESTORED_EXCEPT: &str = "Vraćeno je sve osim vrijednosti koje miš više ne prima. Što je ostalo, piše ispod.";

pub fn g502_led_name(index: u32) -> String {
    match index {
        0 => "Logo".into(),
        1 => "Crtice".into(),
        n => format!("Zona {}", n + 1),
    }
}

pub const MOUSE_BUSY: &str = "Miš je zauzet. Pričekaj trenutak pa pokušaj ponovno.";
/// The mouse is away while changes are not written yet.
pub const CHANGES_WAIT: &str = "Miš nije spojen. Nezapisane promjene čekaju dok ga ne spojiš.";
pub const RESTORE_NEEDS_MOUSE: &str = "Spoji miš i pritisni F5.";

pub fn profile_title(index: u32) -> String {
    format!("Profil {}", index + 1)
}

/// Croatian plural of "promjena" for a count (1 promjena, 2–4 promjene, 5+ promjena).
pub fn changes_word(n: usize) -> &'static str {
    let (d, h) = (n % 10, n % 100);
    if (2..=4).contains(&d) && !(12..=14).contains(&h) {
        "promjene"
    } else {
        "promjena"
    }
}

/// The same word as an object: "Zapisati 1 promjenu", "2 promjene", "5 promjena".
pub fn changes_word_acc(n: usize) -> &'static str {
    if n % 10 == 1 && n % 100 != 11 {
        "promjenu"
    } else {
        changes_word(n)
    }
}

/// Heading of the mouse confirmation dialog, e.g. "Zapisati 1 promjenu na miš?".
pub fn write_question(n: usize) -> String {
    format!("Zapisati {n} {} na miš?", changes_word_acc(n))
}

/// One-line success message after a mouse write or after "Vrati prvu kopiju".
pub fn mouse_done(restoring: bool) -> &'static str {
    if restoring {
        "Vraćeno. Miš opet ima postavke iz prve kopije."
    } else {
        "Zapisano. Isprobaj promjenu na mišu."
    }
}

/// One-line success message for the headset.
pub fn headset_done(restoring: bool, done: &[String]) -> String {
    if restoring {
        return "Vraćeno. Slušalice opet imaju postavke iz prve kopije.".into();
    }
    match done {
        [one] => sentence(&format!("Zapisano i provjereno: {one}")),
        _ => "Zapisano i provjereno: slušalice javljaju isto.".into(),
    }
}

/// Ends `text` with a full stop unless it already ends a sentence.
pub fn sentence(text: &str) -> String {
    let t = text.trim_end();
    if t.ends_with(['.', '!', '?', '…']) {
        t.to_string()
    } else {
        format!("{t}.")
    }
}

/// The whole headset success line, sentences separated by ". ".
pub fn headset_success(restoring: bool, done: &[String], first_copy_created: bool) -> String {
    let mut t = headset_done(restoring, done);
    if first_copy_created {
        t.push_str(" Prva kopija slušalica je spremljena.");
    }
    t
}

/// Note under the "Tipke" card when a button sends a keyboard key or combination.
/// The card always keeps room for it, so it never moves the layout.
pub const KEY_NOTE: &str = "Tipkovnica se šalje kao kratki makro (Piper 1076). Nakon zapisivanja isprobaj tipku.";

/// Whether the note above applies to these buttons.
pub fn needs_key_note(buttons: &[crate::mouse::Button]) -> bool {
    buttons.iter().any(|b| match &b.mapping {
        Mapping::Key(_) => true,
        Mapping::Macro(ev) => crate::keys::combo_of(ev).is_some(),
        _ => false,
    })
}

// ---------------------------------------------------------------------------
// Step 4e: the profile and level the mouse really uses
// ---------------------------------------------------------------------------

/// Shown when the mouse cannot be read directly; then no level is marked as active.
pub const LIVE_UNKNOWN: &str = "Aktivni profil i razina nisu poznati";

/// ratbagd holds values that did not reach the mouse; only plugging the mouse in again makes it
/// read the mouse.
pub const UNWRITTEN: &str = "Servis za miš drži postavke koje nisu stigle na miš, pa ono što ovdje vidiš možda nije na njemu. Odspoji miš s USB-a, ponovno ga spoji i pritisni F5.";

/// Top of the DPI card, e.g. "Miš sada: profil 4, 2950 DPI". Indexes counted from 0.
pub fn mouse_now(profile: u32, level: u32, dpi: Option<&str>) -> String {
    match dpi {
        Some(d) => format!("Miš sada: profil {}, {d} DPI", profile + 1),
        None => format!("Miš sada: profil {}, razina {}", profile + 1, level + 1),
    }
}

/// After an immediate switch.
pub fn mouse_now_toast(profile: u32, level: u32) -> String {
    format!("Miš sada koristi profil {}, razinu {}.", profile + 1, level + 1)
}

/// Banner over the Miš tab when the edited profile is not the one the mouse uses.
pub fn other_profile_note(edited: u32, used: u32) -> String {
    format!(
        "Uređuješ profil {e}, a miš koristi profil {u}. Promjenu ćeš osjetiti kad prebaciš miš na profil {e}.",
        e = edited + 1,
        u = used + 1
    )
}

pub fn switch_profile_button(profile: u32) -> String {
    format!("Prebaci miš na profil {}", profile + 1)
}

/// "1, 2 i 5"
fn and_list(numbers: &[u32]) -> String {
    let n: Vec<String> = numbers.iter().map(|p| (p + 1).to_string()).collect();
    match n.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} i {last}", rest.join(", ")),
    }
}

/// The orange line of the confirmation when a write goes to another profile than the one the
/// mouse uses (or that is not known), e.g. "Miš koristi profil 4, a ovo se zapisuje u profil 1."
pub fn write_target_note(written: &[u32], used: Option<u32>) -> Option<String> {
    if written.is_empty() {
        return None;
    }
    let word = if written.len() == 1 { "profil" } else { "profile" };
    match used {
        Some(u) if written.iter().all(|p| *p == u) => None,
        // The profile in use is written too: say when the others will be felt.
        Some(u) if written.contains(&u) => {
            let others: Vec<u32> = written.iter().copied().filter(|p| *p != u).collect();
            Some(if others.len() == 1 {
                format!("Miš koristi profil {}. Promjene u profilu {} osjetit ćeš kad ga uključiš.", u + 1, and_list(&others))
            } else {
                format!("Miš koristi profil {}. Promjene u profilima {} osjetit ćeš kad ih uključiš.", u + 1, and_list(&others))
            })
        }
        Some(u) => Some(format!("Miš koristi profil {}, a ovo se zapisuje u {word} {}.", u + 1, and_list(written))),
        None => Some(format!("Ovo se zapisuje u {word} {}. {LIVE_UNKNOWN}.", and_list(written))),
    }
}
