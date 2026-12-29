//! Step 4f: drawings recoloured per zone, button places and icons, the DPI scale's helpers.
//! Pure functions only; the window itself is checked in src/ui_tests.rs.

use moji_uredjaji::art::{self, Look};
use moji_uredjaji::fake::{g502_supported_dpi, sample_g502};
use moji_uredjaji::fake_g733::FakeG733;
use moji_uredjaji::g733;
use moji_uredjaji::hidpp::Hidpp;
use moji_uredjaji::mouse::{LedMode, MacroEvent, Mapping};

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
fn headset_strips_take_zone_1_and_g_zone_0() {
    let mut f = FakeG733::new();
    f.zones[0].3 = [0x00, 0xFF, 0x80, 0x00, 0, 0, 0, 0, 0, 0]; // zone 0 (logo), static
    let s = g733::read_state(&mut Hidpp::new(f)).unwrap();
    let svg = art::headset_svg(Some(&s));
    let logo = s.light(0).unwrap().color();
    let strips = s.light(1).unwrap().color();
    assert!(group(&svg, "zona-logo").contains(&format!("fill=\"{}\"", art::hex(logo))), "{}", group(&svg, "zona-logo"));
    assert!(group(&svg, "zona-trake").contains(&format!("stroke=\"{}\"", art::hex(strips))));
    // Black = off; switched off = both off.
    let mut black = s.clone();
    black.lights[0].1 = black.lights[0].1.with_color((0, 0, 0));
    let svg = art::headset_svg(Some(&black));
    assert!(group(&svg, "zona-logo").contains(art::ZONE_OFF));
    assert!(!has_glow(&svg, "zona-logo"));
    let svg = art::headset_svg(None);
    assert!(group(&svg, "zona-trake").contains(&format!("stroke=\"{}\"", art::ZONE_OFF)));
    assert!(!has_glow(&svg, "zona-trake"));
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
