//! Step 4g tests: DPI values the mouse has but libratbag does not list (they cannot be set
//! again once changed), and the zone names. Everything runs on the fake mouse.

use std::path::PathBuf;

use moji_uredjaji::edit;
use moji_uredjaji::fake::{g502_supported_dpi, sample_g502, FakeRatbag};
use moji_uredjaji::labels;
use moji_uredjaji::levels;
use moji_uredjaji::onboard::HidppMouse;
use moji_uredjaji::mouse::{self, Dpi, Mouse, MouseStatus, PropValue, RatbagBus};

const NOW: edit::Timing = edit::Timing::TEST;

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("moji-uredjaji-test-{}-4g-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn read(bus: &FakeRatbag) -> Mouse {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => m,
        other => panic!("not ready: {other:?}"),
    }
}

fn texts(from: &Mouse, to: &Mouse) -> Vec<String> {
    edit::change_list(from, to).iter().map(|c| c.text()).collect()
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
        .flat_map(|p| p.resolutions.iter().filter(|r| !r.disabled && levels::is_special(r)).map(move |r| (p.index + 1, r.index + 1, levels::value(r))))
        .collect();
    assert_eq!(special, [(1, 4, 6400), (4, 1, 1050), (4, 2, 2950), (4, 3, 4750), (4, 4, 7050), (5, 1, 6400)]);
    assert_eq!(levels::special_tip("2950"), "2950 je posebna vrijednost. Ako je promijeniš, više je nećeš moći vratiti.");
}

/// Point 3: the confirmation says the old value cannot come back.
#[test]
fn confirmation_says_the_value_is_lost() {
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    let t = texts(&base, &e);
    assert_eq!(t, ["Profil 4 · DPI razina 2: 2950 → 3000. Vrijednost 2950 se poslije ne može vratiti."]);
    // A listed value says nothing of the sort.
    let mut e = base.clone();
    e.profiles[1].resolutions[3].dpi = Dpi::Single(2500);
    assert!(!texts(&base, &e)[0].contains("ne može vratiti"));
}

/// Point 2: switching such a level off loses it too.
#[test]
fn switching_off_a_special_level_says_it_is_lost() {
    let base = sample_g502();
    let mut e = base.clone();
    levels::set_enabled(&mut e.profiles[3], 1, false).unwrap();
    let t = texts(&base, &e);
    assert!(t.iter().any(|l| l.contains("DPI razina 2") && l.contains("Vrijednost 2950 se poslije ne može vratiti.")), "{t:?}");
    // An ordinary level: no warning.
    let mut e = base.clone();
    levels::set_enabled(&mut e.profiles[1], 3, false).unwrap();
    assert!(!texts(&base, &e).iter().any(|l| l.contains("ne može vratiti")));
}

/// Point 4: the first copy has 2950; everything else is restored, 2950 is named and 3000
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
    let saved = moji_uredjaji::backup::load_first_copy(&dir).unwrap().unwrap();
    let (ops, lost) = edit::restore_plan(&now, &saved.mouse);
    assert!(!ops.iter().any(|o| matches!(o, edit::WriteOp::ResolutionDpi { profile: 3, res: 1, .. })), "{ops:?}");
    assert_eq!(ops.len(), 2, "rate and the other level are restored: {ops:?}");
    assert_eq!(lost.len(), 1);
    assert!(lost[0].contains("Profil 4") && lost[0].contains("2950") && lost[0].contains("Ostaje 3000"), "{lost:?}");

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
    assert!(labels::MOUSE_RESTORED_EXCEPT.contains("osim"));
}

/// Point 5: the value read stays in its place by size (between 2800 and 3000).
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

/// Point 6: zone 1 is the logo, zone 2 the dashes.
#[test]
fn zones_are_named_logo_and_dashes() {
    assert_eq!(labels::g502_led_name(0), "Logo");
    assert_eq!(labels::g502_led_name(1), "Crtice");
    assert_eq!(moji_uredjaji::art::MOUSE_LOGO_LED, 0);
    assert_eq!(moji_uredjaji::art::MOUSE_DASHES_LED, 1);
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[1].leds[0].color = (255, 0, 0);
    assert!(texts(&base, &e)[0].contains("Logo"), "{:?}", texts(&base, &e));
}
