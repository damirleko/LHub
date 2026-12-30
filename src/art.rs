//! What the window shows, kept free of GTK so it can be tested.
//!
//! - The device drawings (`izgled/mis.svg`, `izgled/slusalice.svg`) recoloured per zone by
//!   changing the colour of one group; a zone that is off is #39424E without its glow group.
//! - Where the button tiles go around the mouse and where their lines end on the drawing.
//! - The icon or short text for a button action, the colours of a profile circle.
//! - The DPI scale: logarithmic position, snapping to values the mouse offers, and keeping close
//!   dots and their numbers apart.

use crate::g733::{self, G733State, Light, ZonePlace, EFFECT_CYCLE, EFFECT_OFF};
use crate::mouse::{Led, LedMode, Mapping, Profile, SPECIAL_BASE};

pub const MOUSE_SVG: &str = include_str!("../izgled/mis.svg");
pub const HEADSET_SVG: &str = include_str!("../izgled/slusalice.svg");
pub const MOUSE_SIZE: (f64, f64) = (1248.0, 2088.0);
pub const HEADSET_SIZE: (f64, f64) = (1470.0, 1764.0);
/// A zone that is off (or black).
pub const ZONE_OFF: &str = "#39424E";
/// Colour of a light that had none when it gets an effect with a colour.
pub const START_COLOR: (u8, u8, u8) = (0x61, 0xD6, 0xFF);
const RAINBOW_ID: &str = "moji-duga";

/// How a lighting zone looks on a drawing or a circle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    Off,
    Color((u8, u8, u8)),
    /// Colour cycle.
    Rainbow,
}

pub fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// A mouse LED: off, its colour (black counts as off), or a rainbow for colour cycling.
pub fn led_look(l: &Led) -> Look {
    match l.mode {
        LedMode::Off => Look::Off,
        LedMode::Cycle => Look::Rainbow,
        _ if l.color == (0, 0, 0) => Look::Off,
        _ => Look::Color(l.color),
    }
}

/// A headset zone, the same way.
pub fn light_look(l: &Light) -> Look {
    match l.effect {
        EFFECT_OFF => Look::Off,
        EFFECT_CYCLE => Look::Rainbow,
        _ if l.uses_color() && l.color() == (0, 0, 0) => Look::Off,
        _ if l.uses_color() => Look::Color(l.color()),
        _ => Look::Off,
    }
}

/// Colours of a profile circle: one colour, two halves when the zones differ, a rainbow, or
/// grey (all off).
pub fn profile_looks(p: &Profile) -> Vec<Look> {
    let mut v: Vec<Look> = Vec::new();
    for l in &p.leds {
        let look = led_look(l);
        if !v.contains(&look) {
            v.push(look);
        }
    }
    if v.is_empty() {
        v.push(Look::Off);
    }
    v
}

/// Sets the colour of the group `<g id="…">` (attribute `attr`, "fill" or "stroke"). Off removes
/// the group's glow (the inner group with a filter); a rainbow uses a gradient.
fn recolor(svg: &str, id: &str, attr: &str, look: Look) -> String {
    let open = format!("<g id=\"{id}\"");
    let Some(start) = svg.find(&open) else { return svg.to_string() };
    let tag_end = start + svg[start..].find('>').unwrap_or(0);
    let tag = &svg[start..=tag_end];
    let value = match look {
        Look::Off => ZONE_OFF.to_string(),
        Look::Color(c) => hex(c),
        Look::Rainbow => format!("url(#{RAINBOW_ID})"),
    };
    let key = format!("{attr}=\"");
    let new_tag = match tag.find(&key) {
        Some(a) => {
            let vs = a + key.len();
            let ve = vs + tag[vs..].find('"').unwrap_or(0);
            format!("{}{}{}", &tag[..vs], value, &tag[ve..])
        }
        None => tag.replacen('>', &format!(" {attr}=\"{value}\">"), 1),
    };
    let mut out = format!("{}{}{}", &svg[..start], new_tag, &svg[tag_end + 1..]);
    if look == Look::Off {
        // The glow: the first inner group with a filter, up to its closing tag.
        let body = start + new_tag.len();
        if let Some(f) = out[body..].find("<g filter=") {
            let fs = body + f;
            if let Some(fe) = out[fs..].find("</g>") {
                out.replace_range(fs..fs + fe + 4, "");
            }
        }
    }
    if look == Look::Rainbow && !out.contains(&format!("id=\"{RAINBOW_ID}\"")) {
        let grad = format!(
            "<linearGradient id=\"{RAINBOW_ID}\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
             <stop offset=\"0\" stop-color=\"#FF5A5A\"/><stop offset=\".25\" stop-color=\"#FFD84D\"/>\
             <stop offset=\".5\" stop-color=\"#66E680\"/><stop offset=\".75\" stop-color=\"#61D6FF\"/>\
             <stop offset=\"1\" stop-color=\"#B373FF\"/></linearGradient>"
        );
        if let Some(d) = out.find("<defs>") {
            out.insert_str(d + "<defs>".len(), &grad);
        }
    }
    out
}

/// LED index → drawing group: zone 1 (index 0) is the logo, zone 2 the dashes (confirmed on the
/// real mouse by the person, 2026-12-29).
pub const MOUSE_LOGO_LED: u32 = 0;
pub const MOUSE_DASHES_LED: u32 = 1;

/// The mouse drawing in the colours of `p`.
pub fn mouse_svg(p: Option<&Profile>) -> String {
    let look = |i: u32| p.and_then(|p| p.leds.iter().find(|l| l.index == i)).map(led_look).unwrap_or(Look::Off);
    let s = recolor(MOUSE_SVG, "zona-logo", "fill", look(MOUSE_LOGO_LED));
    recolor(&s, "zona-crtice", "fill", look(MOUSE_DASHES_LED))
}

/// The light along the top of the microphone: core and glow when muted, then when live.
const MIC_MUTED: &str = "#FF5A4D";
const MIC_LIVE: &str = "#86D993";

/// The headset drawing: the upper and the lower part of each light line in the colour of their
/// zone; the "G" is only a mark, the headset has no light there. Switched off (`state` None):
/// both zones off. `muted`: the microphone is drawn lit red or green, unlit when unknown (the
/// headset itself has no such light).
pub fn headset_svg(state: Option<&G733State>, muted: Option<bool>) -> String {
    let look = |place: ZonePlace| {
        state
            .and_then(|s| s.zones.iter().find(|z| g733::zone_place(z) == place).and_then(|z| s.light(z.index)))
            .map(light_look)
            .unwrap_or(Look::Off)
    };
    let s = recolor(HEADSET_SVG, "zona-gornje", "stroke", look(ZonePlace::Upper));
    let s = recolor(&s, "zona-donje", "stroke", look(ZonePlace::Lower));
    let Some(muted) = muted else { return s };
    let color = if muted { MIC_MUTED } else { MIC_LIVE };
    let light = format!(
        "<g id=\"mikrofon-svjetlo\" stroke=\"{color}\" fill=\"none\" stroke-linecap=\"round\">\
         <path filter=\"url(#hf)\" stroke-width=\"30\" d=\"M95 1618L200 1645\"/>\
         <path stroke-width=\"13\" d=\"M95 1618L200 1645\"/></g></svg>"
    );
    s.replacen("</svg>", &light, 1)
}

// ---------------------------------------------------------------------------
// Mouse buttons around the drawing
// ---------------------------------------------------------------------------

/// Where a button's line ends on mis.svg (drawing coordinates), by ratbagd button index.
pub fn mouse_anchor(button: u32) -> Option<(f64, f64)> {
    Some(match button {
        0 => (470.0, 330.0),  // left click
        1 => (960.0, 330.0),  // right click
        2 => (732.0, 450.0),  // wheel click
        3 => (278.0, 1290.0), // G4
        4 => (256.0, 1050.0), // G5
        5 => (150.0, 970.0),  // G6
        6 => (300.0, 690.0),  // G7
        7 => (310.0, 460.0),  // G8
        8 => (745.0, 985.0),  // G9
        9 => (877.0, 553.0),  // wheel tilt right
        10 => (579.0, 553.0), // wheel tilt left
        _ => return None,
    })
}

/// Where a button's tile sits, as a fraction of the drawing's width and height (centre), as in
/// izgled/mis.png: three over the top, six on the left, two on the right.
pub fn mouse_tile_place(button: u32) -> Option<(f64, f64)> {
    let left = |row: f64| (-0.42, 0.087 + row * 0.1606);
    Some(match button {
        0 => (0.01, -0.105),
        2 => (0.58, -0.105),
        1 => (1.04, -0.105),
        10 => left(0.0),
        7 => left(1.0),
        6 => left(2.0),
        5 => left(3.0),
        4 => left(4.0),
        3 => left(5.0),
        9 => (1.44, 0.21),
        8 => (1.44, 0.44),
        _ => return None,
    })
}

/// The label next to a tile ("G4"…"G9"); clicks and tilts have none.
pub fn mouse_tile_label(button: u32) -> Option<&'static str> {
    Some(match button {
        3 => "G4",
        4 => "G5",
        5 => "G6",
        6 => "G7",
        7 => "G8",
        8 => "G9",
        _ => return None,
    })
}

/// Short names for the icon grid of a narrow window (never shortened further).
pub fn mouse_button_short(button: u32) -> String {
    match button {
        0 => "Lijevi".into(),
        1 => "Desni".into(),
        2 => "Kotačić".into(),
        9 => "Nagib D".into(),
        10 => "Nagib L".into(),
        n => mouse_tile_label(n).map(str::to_string).unwrap_or_else(|| format!("Tipka {}", n + 1)),
    }
}

/// Grid order (narrow window): top row first, then left column top to bottom, then right.
pub const MOUSE_GRID_ORDER: [u32; 11] = [0, 2, 1, 10, 9, 7, 6, 5, 8, 4, 3];

/// The icon of an action, if it has one.
pub fn action_icon(m: &Mapping) -> Option<&'static str> {
    Some(match m {
        Mapping::Button(1) => "lc",
        Mapping::Button(2) => "rc",
        Mapping::Button(3) => "mc",
        Mapping::Button(4) => "left",
        Mapping::Button(5) => "right",
        Mapping::None => "off",
        Mapping::Special(s) => match s.wrapping_sub(SPECIAL_BASE) {
            2 => "left",
            3 => "right",
            4 | 7 | 9 | 15 => "up",
            5 | 8 | 10 | 16 => "down",
            11 => "aim",
            12 => "gauge",
            13 | 14 => "next",
            _ => return None,
        },
        _ => return None,
    })
}

/// Tile text that breaks only after "+" ("Ctrl+" / "Shift+" / "T"), never inside a word.
pub fn break_after_plus(text: &str) -> String {
    text.replace('+', "+\u{200B}")
}

/// Smaller letters on a tile when a part between "+" is too long for its width ("" = normal).
pub fn tile_text_size(text: &str) -> &'static str {
    let longest = text.split('+').map(|p| p.chars().count()).max().unwrap_or(0);
    match longest {
        0..=8 => "",
        9..=11 => "small",
        _ => "tiny",
    }
}

/// Short text for an action without an icon (Ctrl+C, a key, "Makro", "2×", "G-shift").
pub fn action_short(m: &Mapping) -> String {
    use crate::labels::key_name;
    match m {
        Mapping::Key(k) => key_name(*k),
        Mapping::Macro(ev) => match crate::keys::combo_of(ev) {
            Some((mods, key)) => {
                let mut parts: Vec<String> = mods.iter().map(|m| key_name(*m)).collect();
                parts.push(key_name(key));
                parts.join("+")
            }
            None => "Makro".into(),
        },
        Mapping::Special(s) => match s.wrapping_sub(SPECIAL_BASE) {
            1 => "2×".into(),
            6 => "Kotač".into(),
            17 => "G-shift".into(),
            18 => "Bat.".into(),
            n => format!("#{n}"),
        },
        Mapping::Button(b) => format!("T{b}"),
        Mapping::Unknown(_) => "?".into(),
        Mapping::None => "—".into(),
    }
}

// ---------------------------------------------------------------------------
// DPI scale
// ---------------------------------------------------------------------------

/// Position 0…1 of `dpi` on a logarithmic scale from `min` to `max`.
pub fn dpi_frac(dpi: u32, min: u32, max: u32) -> f64 {
    let (lo, hi) = ((min.max(1)) as f64, (max.max(min + 1)) as f64);
    ((dpi.max(1) as f64).ln() - lo.ln()) / (hi.ln() - lo.ln())
}

/// The offered value closest (on the log scale) to position `frac`. Never anything else.
pub fn dpi_at(frac: f64, offered: &[u32]) -> Option<u32> {
    let (min, max) = (*offered.iter().min()?, *offered.iter().max()?);
    offered.iter().copied().min_by(|a, b| {
        let da = (dpi_frac(*a, min, max) - frac).abs();
        let db = (dpi_frac(*b, min, max) - frac).abs();
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// The next offered value above or below `dpi` (keyboard arrows).
pub fn dpi_step(dpi: u32, offered: &[u32], up: bool) -> Option<u32> {
    if up {
        offered.iter().copied().filter(|v| *v > dpi).min()
    } else {
        offered.iter().copied().filter(|v| *v < dpi).max()
    }
}

/// Moves positions (in pixels, any order) apart so neighbours are at least `gap` apart, staying
/// within `lo..hi` where possible. Keeps the order of equal values by index.
pub fn spread(xs: &[f64], gap: f64, lo: f64, hi: f64) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..xs.len()).collect();
    idx.sort_by(|a, b| xs[*a].partial_cmp(&xs[*b]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    let mut out = xs.to_vec();
    // Forward: push right; backward: pull back inside `hi`.
    let mut prev = f64::NEG_INFINITY;
    for &i in &idx {
        out[i] = out[i].max(lo).max(prev + gap);
        prev = out[i];
    }
    let mut next = f64::INFINITY;
    for &i in idx.iter().rev() {
        out[i] = out[i].min(hi).min(next - gap);
        next = out[i];
    }
    out
}

/// The dot under `x` (closest within `radius`), so close dots can each still be picked.
pub fn dot_at(dots: &[f64], x: f64, radius: f64) -> Option<usize> {
    dots.iter()
        .enumerate()
        .map(|(i, d)| (i, (d - x).abs()))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
}
