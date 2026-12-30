//! DPI values the mouse has but libratbag does not list (they cannot be set again once
//! changed), and the zone names. Everything runs on the fake mouse.

mod common;

use lhub::confirm;
use lhub::edit;
use lhub::fake::{g502_supported_dpi, sample_g502, FakeRatbag};
use lhub::labels;
use lhub::levels;
use lhub::mouse::{self, Dpi, Mouse, PropValue, RatbagBus};
use lhub::onboard::HidppMouse;

use common::{read, temp_dir, NOW};

/// What the confirmation says for each change (`profile` = the only one written, from 0).
fn texts(from: &Mouse, to: &Mouse, profile: u32) -> Vec<String> {
    let sheet = confirm::write_sheet(from, to, None);
    assert!(sheet.groups.iter().all(|g| g.profile == Some(profile)), "{:?}", sheet.groups);
    sheet.sentences()
}

/// Like ratbagd, the fake refuses a value that is not on the list, and nothing changes.
#[test]
fn fake_refuses_a_value_that_is_not_listed() {
    let bus = FakeRatbag::new(sample_g502());
    let m = read(&bus);
    let r = &m.profiles[1].resolutions[1];
    assert!(!r.supported.contains(&2950));
    let err = bus.set_property(&r.path, mouse::iface::RESOLUTION, "Resolution", PropValue::Variant(Box::new(PropValue::U32(2950))));
    assert!(err.is_err(), "2950 is refused");
    assert!(bus.set_property(&r.path, mouse::iface::RESOLUTION, "Resolution", PropValue::Variant(Box::new(PropValue::U32(3000)))).is_ok());
    // And apply_changes refuses it before writing anything.
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    e.profiles[1].resolutions[1].dpi = Dpi::Single(2950);
    assert!(!edit::validate(&base, &e).is_empty());
}

/// The sample has the same special values as the real mouse.
#[test]
fn special_values_are_found() {
    let m = sample_g502();
    let special: Vec<(u32, u32, u32)> = m
        .profiles
        .iter()
        .flat_map(|p| {
            p.resolutions.iter().filter(|r| !r.disabled && levels::is_special(r)).map(move |r| (p.index + 1, r.index + 1, levels::value(r)))
        })
        .collect();
    assert_eq!(special, [(1, 4, 6400), (4, 1, 1050), (4, 2, 2950), (4, 3, 4750), (4, 4, 7050), (5, 1, 6400)]);
    assert_eq!(levels::special_tip("2950"), "2950 je posebna vrijednost. Ako je promijeniš, više je nećeš moći vratiti.");
}

/// The confirmation says the old value cannot come back.
#[test]
fn confirmation_says_the_value_is_lost() {
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    assert_eq!(texts(&base, &e, 3), ["Razina 2: iz 2950 DPI u 3000 DPI. Nema povratka na 2950"]);
    // A listed value says nothing of the sort.
    let mut e = base.clone();
    e.profiles[1].resolutions[3].dpi = Dpi::Single(2500);
    assert_eq!(texts(&base, &e, 1), ["Razina 4: iz 2400 DPI u 2500 DPI"]);
}

/// Switching such a level off loses it too.
#[test]
fn switching_off_a_special_level_says_it_is_lost() {
    let base = sample_g502();
    let mut e = base.clone();
    levels::set_enabled(&mut e.profiles[3], 1, false).unwrap();
    assert_eq!(texts(&base, &e, 3), ["Razina 2: iz uključeno u isključeno. Nema povratka na 2950"]);
    // An ordinary level: no warning.
    let mut e = base.clone();
    levels::set_enabled(&mut e.profiles[1], 3, false).unwrap();
    assert_eq!(texts(&base, &e, 1), ["Razina 4: iz uključeno u isključeno"]);
}

/// The first copy has 2950; everything else is restored, 2950 is named and 3000
/// stays (no closest value is set), and nothing says everything is back.
#[test]
fn restore_keeps_what_cannot_come_back_and_says_so() {
    let dir = temp_dir("restore");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    e.profiles[3].report_rate = Some(500);
    e.profiles[1].resolutions[1].dpi = Dpi::Single(850);
    assert!(edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &e, NOW).ok());
    assert_eq!(bus.committed.borrow().profiles[3].resolutions[1].dpi, Dpi::Single(3000));

    // The plan (what the confirmation shows).
    let now = read(&bus);
    let saved = lhub::backup::load_first_copy(&dir).unwrap().unwrap();
    let (ops, lost) = edit::restore_plan(&now, &saved.mouse);
    assert!(!ops.iter().any(|o| matches!(o, edit::WriteOp::ResolutionDpi { profile: 3, res: 1, .. })), "{ops:?}");
    assert_eq!(ops.len(), 2, "rate and the other level are restored: {ops:?}");
    assert_eq!(lost.len(), 1);
    assert!(lost[0].contains("Profil 4") && lost[0].contains("2950") && lost[0].contains("ostaje 3000"), "{lost:?}");

    let out = edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert_eq!(out.not_restored, lost);
    let m = bus.committed.borrow().clone();
    assert_eq!(m.profiles[3].report_rate, Some(1000), "other settings came back");
    assert_eq!(m.profiles[1].resolutions[1].dpi, Dpi::Single(800));
    assert_eq!(m.profiles[3].resolutions[1].dpi, Dpi::Single(3000), "stays, no closest value");
    assert!(!bus.writes().iter().any(|w| w.contains("2950") || w.contains("2900")), "{:?}", bus.writes());
    // The message never says that everything was restored.
    assert!(!labels::MOUSE_RESTORED_EXCEPT.contains("Miš opet ima postavke"));
    assert!(labels::MOUSE_RESTORED_EXCEPT.contains("Nije sve"));
}

/// The value read stays in its place by size (between 2800 and 3000).
#[test]
fn read_value_is_in_its_place_by_size() {
    let m = sample_g502();
    let r = &m.profiles[3].resolutions[1];
    let mut moved = r.clone();
    moved.dpi = Dpi::Single(3000);
    let c = levels::choices(&moved, Some(r));
    let i = c.iter().position(|v| *v == 2950).expect("2950 can be chosen again");
    assert_eq!((c[i - 1], c[i + 1]), (2800, 3000));
    assert!(c.windows(2).all(|w| w[0] < w[1]), "sorted");
    assert_eq!(c.len(), g502_supported_dpi().len() + 1);
    // A listed value adds nothing.
    let ordinary = &m.profiles[1].resolutions[1];
    assert_eq!(levels::choices(ordinary, Some(ordinary)), g502_supported_dpi());
}

/// Zone 1 is the logo, zone 2 the dashes.
#[test]
fn zones_are_named_logo_and_dashes() {
    assert_eq!(labels::g502_led_name(0), "Logo");
    assert_eq!(labels::g502_led_name(1), "Crtice");
    assert_eq!(lhub::art::MOUSE_LOGO_LED, 0);
    assert_eq!(lhub::art::MOUSE_DASHES_LED, 1);
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[1].leds[0].color = (255, 0, 0);
    assert!(texts(&base, &e, 1)[0].starts_with("Logo: "), "{:?}", texts(&base, &e, 1));
}
