//! Step 4b tests: the DPI level tiles and switches, checked against the fake mouse.

mod common;

use lhub::edit;
use lhub::fake::{sample_g502, FakeRatbag};
use lhub::levels;
use lhub::mouse::{self, Dpi, Mouse};
use lhub::onboard::{self, HidppMouse};

use common::{read, temp_dir, NOW};

/// "Profil 2" of the sample: 400, 800 (aktivna), 1600 (zadana), 2400, 100 (isključena).
const P2: usize = 1;

fn active(m: &Mouse) -> Vec<u32> {
    m.profiles[P2].resolutions.iter().filter(|r| r.active).map(|r| r.index).collect()
}

#[test]
fn click_on_disabled_level_only_opens_it() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let e = base.clone();
    assert!(e.profiles[P2].resolutions[4].disabled);
    assert_eq!(levels::click(&e.profiles[P2], 4), Some(4));
    assert_eq!(active(&e), vec![1], "active level must stay Razina 2");
    assert_eq!(e, base, "nothing changes");
    assert!(edit::diff(&base, &e).is_empty());
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &temp_dir("lv-off"), &base, &e, NOW);
    assert!(!out.wrote);
    assert!(bus.writes().is_empty(), "{:?}", bus.writes());
}

#[test]
fn click_on_enabled_level_only_opens_it() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let e = base.clone();
    assert_eq!(levels::click(&e.profiles[P2], 3), Some(3));
    assert_eq!(active(&e), vec![1], "opening a level must not make it active");
    assert!(edit::diff(&base, &e).is_empty());
}

#[test]
fn level_can_be_edited_without_becoming_active() {
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    levels::click(&e.profiles[P2], 3);
    e.profiles[P2].resolutions[3].dpi = mouse::Dpi::Single(2500);
    assert_eq!(active(&e), vec![1]);
    let ops = edit::diff(&base, &e);
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(matches!(ops[0], edit::WriteOp::ResolutionDpi { res: 3, .. }));
}

/// Step 4e: "Postavi kao aktivnu" switches the mouse at once (fn 12), without Primijeni:
/// the active level is never a collected change.
#[test]
fn set_as_active_button_switches_the_mouse_at_once() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let mut e = base.clone();
    assert_eq!(levels::activate_blocked(&e.profiles[P2].resolutions[3]), None);
    levels::make_active(&mut e.profiles[P2], 3).unwrap();
    assert!(edit::diff(&base, &e).is_empty(), "not a change for Primijeni");
    let mut hw = HidppMouse::new(bus.hw());
    let now = onboard::switch_level(&mut hw, 1, 3).expect("switches");
    assert_eq!((now.profile, now.level), (1, 3));
    assert_eq!(bus.real.borrow().switches(), vec![(12, vec![3, 0, 0])]);
    assert!(bus.writes().is_empty(), "no ratbagd write, no Commit: {:?}", bus.writes());
}

#[test]
fn disabled_or_already_active_level_cannot_be_set_active() {
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    let p = &mut e.profiles[P2];
    assert!(levels::activate_blocked(&p.resolutions[1]).is_some(), "already active");
    assert!(levels::activate_blocked(&p.resolutions[4]).is_some(), "disabled");
    assert!(levels::make_active(p, 4).is_err());
    assert_eq!(e, base);
}

/// Point 5: the confirmation shows the new value of the level that becomes default. The active
/// level is not in it any more (step 4e: it switches at once).
#[test]
fn confirmation_shows_new_value_of_new_default_level() {
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    let p = &mut e.profiles[P2];
    p.resolutions[3].dpi = mouse::Dpi::Single(2500);
    levels::make_active(p, 3).unwrap();
    levels::make_default(p, 3).unwrap();
    let texts: Vec<String> = edit::change_list(&base, &e).iter().map(|c| c.text()).collect();
    assert!(texts.contains(&"Profil 2 · DPI razina 4: 2400 → 2500".to_string()), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("Aktivna")), "{texts:?}");
    assert!(texts.contains(&"Profil 2 · Zadana DPI razina: razina 3 (1600) → razina 4 (2500)".to_string()), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("(2400)")), "{texts:?}");
}

#[test]
fn unknown_level_click_does_nothing() {
    let m = sample_g502();
    let before = m.clone();
    assert_eq!(levels::click(&m.profiles[P2], 9), None);
    assert_eq!(m, before);
}

#[test]
fn active_and_default_levels_cannot_be_disabled() {
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    let p = &mut e.profiles[P2];
    assert!(levels::set_enabled(p, 1, false).is_err(), "active");
    assert!(levels::set_enabled(p, 2, false).is_err(), "default");
    assert!(levels::disable_blocked(&p.resolutions[1]).unwrap().contains("Aktivna"));
    assert!(levels::disable_blocked(&p.resolutions[2]).unwrap().contains("Zadana"));
    assert_eq!(levels::disable_blocked(&p.resolutions[0]), None);
    // Profil 1, Razina 2 is both active and default.
    let p1 = &mut e.profiles[0];
    assert!(levels::set_enabled(p1, 1, false).is_err());
    assert!(levels::disable_blocked(&p1.resolutions[1]).unwrap().contains("Aktivna i zadana"));
    assert_eq!(e, base, "refused switches change nothing");
}

#[test]
fn default_moves_by_switching_it_on_elsewhere() {
    let base = read(&FakeRatbag::new(sample_g502()));
    let mut e = base.clone();
    let p = &mut e.profiles[P2];
    assert!(levels::default_blocked(&p.resolutions[2]).is_some(), "Zadana cannot be switched off on itself");
    assert!(levels::make_default(p, 4).is_err(), "disabled level cannot be default");
    levels::make_default(p, 0).unwrap();
    let defaults: Vec<u32> = p.resolutions.iter().filter(|r| r.default).map(|r| r.index).collect();
    assert_eq!(defaults, vec![0]);
    // The old default can now be switched off; the new one cannot.
    levels::set_enabled(p, 2, false).unwrap();
    assert!(levels::set_enabled(p, 0, false).is_err());
    assert!(edit::validate(&base, &e).is_empty(), "{:?}", edit::validate(&base, &e));
}

#[test]
fn disabled_level_can_be_switched_on_and_then_made_active() {
    let mut m = sample_g502();
    let p = &mut m.profiles[P2];
    assert!(levels::make_active(p, 4).is_err(), "still disabled");
    levels::set_enabled(p, 4, true).unwrap();
    levels::make_active(p, 4).unwrap();
    assert!(p.resolutions[4].active && !p.resolutions[4].disabled);
}

#[test]
fn tile_labels() {
    let m = sample_g502();
    let p2 = &m.profiles[P2].resolutions;
    assert_eq!(levels::tags(&p2[0]), Vec::<&str>::new());
    assert_eq!(levels::tags(&p2[1]), vec!["aktivna"]);
    assert_eq!(levels::tags(&p2[2]), vec!["zadana"]);
    assert_eq!(levels::tags(&p2[4]), vec!["isključena"]);
    assert_eq!(levels::tags(&m.profiles[0].resolutions[1]), vec!["aktivna", "zadana"]);
}

/// ratbagd refuses to switch off the level it remembers as active, also in a profile the mouse
/// does not use.
#[test]
fn level_ratbagd_remembers_can_be_switched_off() {
    let dir = temp_dir("active-off");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].resolutions[1].disabled = true; // 800: active for ratbagd, not the default
    let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert!(bus.committed.borrow().profiles[1].resolutions[1].disabled);
    assert_eq!(bus.real_now(), (3, 1), "the mouse stays where it was");
}

/// A level whose own value cannot come back must not be switched on at 100 DPI.
#[test]
fn restore_does_not_enable_a_level_at_100_dpi() {
    let copy = sample_g502();
    let mut now = copy.clone();
    now.profiles[3].resolutions[1].disabled = true;
    now.profiles[3].resolutions[1].dpi = Dpi::Single(100);
    let (ops, _) = edit::restore_plan(&now, &copy);
    let end = edit::simulate(&now, &ops);
    let r = &end.profiles[3].resolutions[1];
    assert!(r.disabled || r.dpi != Dpi::Single(100), "level 2 of profile 4 is on at 100 DPI");
}

/// The default level that cannot go back because its level stays off is said, not kept quiet.
#[test]
fn restore_says_that_the_default_stays() {
    let copy = sample_g502();
    let mut now = copy.clone();
    let r = &mut now.profiles[3].resolutions;
    r[0].disabled = true;
    r[0].default = false;
    r[0].dpi = Dpi::Single(100);
    r[1].default = true;
    let (ops, lost) = edit::restore_plan(&now, &copy);
    assert!(ops.is_empty(), "{ops:?}");
    assert!(lost.iter().any(|l| l == "Profil 4 · Zadana DPI razina: ostaje razina 2, jer razina 1 ostaje isključena."), "{lost:?}");
}
