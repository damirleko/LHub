//! Drawings recoloured per zone, button places and icons, the DPI scale's helpers.
//! Pure functions only; the window itself is checked in src/ui_tests.rs.

use lhub::art::{self, Look};
use lhub::fake::{g502_supported_dpi, sample_g502};
use lhub::fake_g733::FakeG733;
use lhub::g733;
use lhub::hidpp::Hidpp;
use lhub::mouse::{LedMode, MacroEvent, Mapping};

fn group<'a>(svg: &'a str, id: &str) -> &'a str {
    let start = svg.find(&format!("<g id=\"{id}\"")).expect("group exists");
    &svg[start..start + svg[start..].find('>').unwrap() + 1]
}

/// The part of a group up to its glow (or to the next zone).
fn has_glow(svg: &str, id: &str) -> bool {
    let start = svg.find(&format!("<g id=\"{id}\"")).unwrap();
    let tail = &svg[start..];
    let end = tail[1..].find("<g id=\"zona-").map(|e| e + 1).unwrap_or(tail.len());
    tail[..end].contains("<g filter=")
}

#[test]
fn mouse_drawing_takes_the_profile_colours() {
    let mut m = sample_g502();
    let p = &mut m.profiles[3]; // yellow, "Stalno"
    p.leds[1].color = (237, 51, 59);
    let svg = art::mouse_svg(Some(p));
    assert!(group(&svg, "zona-logo").contains("fill=\"#FFDC00\""), "{}", group(&svg, "zona-logo"));
    assert!(group(&svg, "zona-crtice").contains("fill=\"#ED333B\""));
    assert!(has_glow(&svg, "zona-logo") && has_glow(&svg, "zona-crtice"), "lit zones keep their glow");
    // Only the colour of the groups changes; the shape stays the same.
    let original = art::MOUSE_SVG;
    assert_eq!(svg.matches("<path").count(), original.matches("<path").count());
}

#[test]
fn zone_off_is_grey_without_glow() {
    let mut m = sample_g502();
    let p = &mut m.profiles[3];
    p.leds[0].mode = LedMode::Off;
    p.leds[1].color = (0, 0, 0); // black counts as off
    let svg = art::mouse_svg(Some(p));
    for id in ["zona-logo", "zona-crtice"] {
        assert!(group(&svg, id).contains(&format!("fill=\"{}\"", art::ZONE_OFF)), "{id}");
        assert!(!has_glow(&svg, id), "{id}: no glow when off");
    }
    // No profile (not read): both off.
    let svg = art::mouse_svg(None);
    assert!(group(&svg, "zona-logo").contains(art::ZONE_OFF));
}

#[test]
fn colour_cycle_is_a_rainbow() {
    let m = sample_g502();
    let svg = art::mouse_svg(Some(&m.profiles[0]));
    assert!(group(&svg, "zona-logo").contains("url(#moji-duga)"));
    assert!(svg.contains("<linearGradient id=\"moji-duga\""));
    assert_eq!(svg.matches("id=\"moji-duga\"").count(), 1, "one gradient for both zones");
}

#[test]
fn headset_lower_leds_take_zone_0_and_upper_zone_1() {
    let mut f = FakeG733::new();
    f.zones[0].3 = [0x00, 0xFF, 0x80, 0x00, 0, 0, 0, 0, 0, 0]; // zone 0 (lower), static
    let s = g733::read_state(&mut Hidpp::new(f)).unwrap();
    let svg = art::headset_svg(Some(&s), None);
    let lower = art::hex(s.light(0).unwrap().color());
    let upper = art::hex(s.light(1).unwrap().color());
    assert_ne!(lower, upper);
    assert!(group(&svg, "zona-donje").contains(&format!("stroke=\"{lower}\"")), "{}", group(&svg, "zona-donje"));
    assert!(group(&svg, "zona-gornje").contains(&format!("stroke=\"{upper}\"")), "{}", group(&svg, "zona-gornje"));
    assert!(has_glow(&svg, "zona-donje") && has_glow(&svg, "zona-gornje"));
    // The G on the cup has no light: it is never recoloured.
    assert_eq!(group(&svg, "oznaka-g"), group(art::HEADSET_SVG, "oznaka-g"));
    assert!(!has_glow(&svg, "oznaka-g"));
    // Black = off, only that zone; switched off = both off.
    let mut black = s.clone();
    black.lights[0].1 = black.lights[0].1.with_color((0, 0, 0));
    let svg = art::headset_svg(Some(&black), None);
    assert!(group(&svg, "zona-donje").contains(art::ZONE_OFF));
    assert!(!has_glow(&svg, "zona-donje"));
    assert!(has_glow(&svg, "zona-gornje"));
    let svg = art::headset_svg(None, None);
    for id in ["zona-gornje", "zona-donje"] {
        assert!(group(&svg, id).contains(&format!("stroke=\"{}\"", art::ZONE_OFF)), "{id}");
        assert!(!has_glow(&svg, id), "{id}");
    }
}

/// One unbroken light line per earcup: both zones draw it whole, from top to bottom, and the
/// upper one lies over the lower one, fading out downwards. A zone that is off keeps its line
/// (grey) and loses only its own glow.
#[test]
fn headset_strip_is_one_line_per_earcup() {
    const LEFT: &str = "M174 965L238 1368";
    const RIGHT: &str = "M944 1110C902 1112 886 1130 872 1165L766 1480";
    // A zone's markup: from its group to the next named group.
    fn zone<'a>(svg: &'a str, id: &str) -> &'a str {
        let tail = &svg[svg.find(&format!("<g id=\"{id}\"")).expect("group exists")..];
        &tail[..tail[1..].find("<g id=").map(|e| e + 1).unwrap_or(tail.len())]
    }
    fn lines(part: &str) -> Vec<&str> {
        part.split(" d=\"").skip(1).map(|p| &p[..p.find('"').unwrap()]).collect()
    }

    let mut s = g733::read_state(&mut Hidpp::new(FakeG733::new())).unwrap();
    for (zone, light) in &mut s.lights {
        *light = light.with_color(if *zone == 0 { (0, 0, 255) } else { (255, 0, 0) });
    }
    let lit = art::headset_svg(Some(&s), None);
    for (id, colour) in [("zona-gornje", "#FF0000"), ("zona-donje", "#0000FF")] {
        // Glow and line, on the left and on the right cup: no shorter pieces.
        assert_eq!(lines(zone(&lit, id)), [LEFT, RIGHT, LEFT, RIGHT], "{id}");
        assert!(group(&lit, id).contains(&format!("stroke=\"{colour}\"")), "{id}");
        assert!(has_glow(&lit, id), "{id}");
    }
    // The upper line lies over the lower one and fades out; the lower one is hidden at the very
    // top, or its colour would show around the edges of a grey upper end.
    assert!(lit.find("<g id=\"zona-donje\"") < lit.find("<g id=\"zona-gornje\""));
    assert!(zone(&lit, "zona-gornje").contains("<g mask=\"url(#hmu)\""));
    assert!(zone(&lit, "zona-donje").contains("<g mask=\"url(#hme)\""));

    for (off, other) in [(1, "zona-donje"), (0, "zona-gornje")] {
        let id = if off == 1 { "zona-gornje" } else { "zona-donje" };
        let mut one = s.clone();
        for (zone, light) in &mut one.lights {
            if *zone == off {
                *light = light.with_color((0, 0, 0));
            }
        }
        let svg = art::headset_svg(Some(&one), None);
        assert_eq!(lines(zone(&svg, id)), [LEFT, RIGHT], "{id} off: the line stays, its glow goes");
        assert!(group(&svg, id).contains(art::ZONE_OFF), "{id}");
        assert!(!has_glow(&svg, id), "{id}");
        assert_eq!(zone(&svg, other).trim_end(), zone(&lit, other).trim_end(), "{other} unchanged");
    }
}

/// The headset has no light in the logo: its zones are the lower and the upper LEDs.
#[test]
fn headset_zones_are_named_by_their_place() {
    let zone = |index: u8, location: u16| g733::Zone { index, location, effects: vec![] };
    assert_eq!(g733::zone_name(&zone(0, 0xFF02)), "Donje ledice");
    assert_eq!(g733::zone_name(&zone(1, 0xFF01)), "Gornje ledice");
    // By the reported location, not by the order.
    assert_eq!(g733::zone_name(&zone(0, 0xFF01)), "Gornje ledice");
    // No known location: by the index.
    assert_eq!(g733::zone_name(&zone(0, 0)), "Donje ledice");
    assert_eq!(g733::zone_name(&zone(1, 0)), "Gornje ledice");
    assert_eq!(g733::zone_name(&zone(2, 0)), "Zona 3");
}

#[test]
fn profile_circle_colours() {
    let mut m = sample_g502();
    assert_eq!(art::profile_looks(&m.profiles[0]), [Look::Rainbow]);
    assert_eq!(art::profile_looks(&m.profiles[1]), [Look::Color((0, 220, 255))]);
    m.profiles[4].leds[1].color = (237, 51, 59);
    assert_eq!(art::profile_looks(&m.profiles[4]), [Look::Color((128, 0, 255)), Look::Color((237, 51, 59))]);
    for l in &mut m.profiles[2].leds {
        l.mode = LedMode::Off;
    }
    assert_eq!(art::profile_looks(&m.profiles[2]), [Look::Off]);
}

#[test]
fn every_button_has_a_place_and_a_line_end() {
    for b in 0..11 {
        assert!(art::mouse_anchor(b).is_some(), "button {b}");
        assert!(art::mouse_tile_place(b).is_some(), "button {b}");
    }
    assert_eq!(art::mouse_anchor(6), Some((300.0, 690.0)), "G7 as given");
    let labels: Vec<_> = (3..=8).map(|b| art::mouse_tile_label(b).unwrap()).collect();
    assert_eq!(labels, ["G4", "G5", "G6", "G7", "G8", "G9"]);
    let mut order = art::MOUSE_GRID_ORDER.to_vec();
    order.sort();
    assert_eq!(order, (0..11).collect::<Vec<_>>(), "the grid has each button once");
}

#[test]
fn action_icons_and_short_texts() {
    const S: u32 = 1 << 30;
    assert_eq!(art::action_icon(&Mapping::Button(1)), Some("lc"));
    assert_eq!(art::action_icon(&Mapping::Special(S + 10)), Some("down"));
    assert_eq!(art::action_icon(&Mapping::Special(S + 9)), Some("up"));
    assert_eq!(art::action_icon(&Mapping::Special(S + 11)), Some("aim"));
    assert_eq!(art::action_icon(&Mapping::Special(S + 13)), Some("next"));
    assert_eq!(art::action_icon(&Mapping::None), Some("off"));
    let copy = Mapping::Macro(vec![MacroEvent::Press(29), MacroEvent::Press(46), MacroEvent::Release(46), MacroEvent::Release(29)]);
    assert_eq!(art::action_icon(&copy), None);
    assert_eq!(art::action_short(&copy), "Ctrl+C");
    assert_eq!(art::action_short(&Mapping::Key(28)), "Enter");
    assert_eq!(art::action_short(&Mapping::Macro(vec![MacroEvent::Wait(50)])), "Makro");
    assert_eq!(art::action_short(&Mapping::Special(S + 17)), "G-shift");
}

#[test]
fn dpi_scale_is_logarithmic_and_snaps_to_offered_values() {
    let offered = g502_supported_dpi();
    // 100 → 0, 25500 → 1, 1600 (≈ geometric middle of 100…25500) near 0.5.
    assert!((art::dpi_frac(100, 100, 25500)).abs() < 1e-9);
    assert!((art::dpi_frac(25500, 100, 25500) - 1.0).abs() < 1e-9);
    assert!((art::dpi_frac(1600, 100, 25500) - 0.5).abs() < 0.01);
    for i in 0..=200 {
        let f = i as f64 / 200.0;
        let v = art::dpi_at(f, &offered).unwrap();
        assert!(offered.contains(&v), "{v} at {f}");
    }
    assert_eq!(art::dpi_step(2400, &offered, true), Some(2500));
    assert_eq!(art::dpi_step(2950, &offered, true), Some(3000), "a value the mouse does not list steps to the next one");
    assert_eq!(art::dpi_step(100, &offered, false), None);
}

#[test]
fn close_dots_are_kept_apart_and_can_each_be_picked() {
    let xs = [100.0, 101.0, 103.0, 400.0, 899.0];
    let out = art::spread(&xs, 50.0, 20.0, 900.0);
    let mut s = out.clone();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for w in s.windows(2) {
        assert!(w[1] - w[0] >= 50.0 - 1e-9, "{out:?}");
    }
    assert!(out.iter().all(|x| (20.0..=900.0).contains(x)), "{out:?}");
    for (i, x) in out.iter().enumerate() {
        assert_eq!(art::dot_at(&out, *x + 3.0, 18.0), Some(i));
    }
    assert_eq!(art::dot_at(&out, 700.0, 18.0), None, "nothing between dots");
    // Order is kept: a smaller value stays left.
    assert!(out[0] < out[1] && out[1] < out[2]);
}

/// The microphone is lit red when muted and green when live; unknown leaves the drawing as it is.
#[test]
fn headset_microphone_light() {
    let unknown = art::headset_svg(None, None);
    assert!(!unknown.contains("mikrofon-svjetlo"));
    for (muted, colour) in [(true, "#FF5A4D"), (false, "#86D993")] {
        let svg = art::headset_svg(None, Some(muted));
        assert!(group(&svg, "mikrofon-svjetlo").contains(&format!("stroke=\"{colour}\"")));
        assert!(svg.ends_with("</g></svg>") && svg.len() > unknown.len());
    }
}
