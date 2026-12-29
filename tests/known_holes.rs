//! Holes found on 2026-12-29 and closed since; each test failed before its repair.

use std::path::PathBuf;

use moji_uredjaji::confirm;
use moji_uredjaji::edit::{self, Timing, WriteOp};
use moji_uredjaji::fake::{sample_g502, FakeRatbag};
use moji_uredjaji::fake_g733::FakeG733;
use moji_uredjaji::g733::{self, Change};
use moji_uredjaji::hidpp::Hidpp;
use moji_uredjaji::mouse::{self, Dpi, LedMode, Mapping, Mouse, MouseStatus};
use moji_uredjaji::onboard::HidppMouse;

const LIGHTS: u16 = 0x8070;
const EQ: u16 = 0x8310;

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("moji-uredjaji-holes-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Lighting that could not be read must not become an incomplete first copy: that copy is never
/// made again, so the original lighting would be lost.
#[test]
fn first_copy_is_not_saved_without_lighting() {
    let dir = temp_dir("copy");
    let mut f = FakeG733::new();
    f.faults.error_on = vec![LIGHTS];
    let mut h = Hidpp::new(f);
    g733::apply(&mut h, &dir, &Change::Sidetone(25));
    let copy = g733::load_first_copy(&dir).unwrap();
    assert!(copy.is_none_or(|c| !c.state.lights.is_empty()), "the first copy has no lighting");
}

/// A first copy without lighting (made before this was checked) stops a change of the lighting,
/// not the other changes.
#[test]
fn copy_without_lighting_stops_only_lighting() {
    let dir = temp_dir("old-copy");
    let mut h = Hidpp::new(FakeG733::new());
    assert!(g733::apply(&mut h, &dir, &Change::Sidetone(25)).ok());
    let mut b = g733::load_first_copy(&dir).unwrap().unwrap();
    b.state.zones.clear();
    b.state.lights.clear();
    std::fs::write(g733::first_copy_path(&dir), serde_json::to_string(&b).unwrap()).unwrap();

    let before = g733::read_state(&mut h).unwrap();
    let light = before.light(0).unwrap().with_color((9, 9, 9));
    let out = g733::apply(&mut h, &dir, &Change::Light { zone: 0, light, persist: false });
    assert!(out.error.is_some_and(|e| e.contains("nema ovu postavku")));
    assert_eq!(g733::read_state(&mut h).unwrap().lights, before.lights, "nothing written");
    assert!(g733::apply(&mut h, &dir, &Change::Sidetone(30)).ok());
}

/// One part that cannot be read now must not stop the others from coming back.
#[test]
fn restore_goes_on_past_an_unreadable_part() {
    let dir = temp_dir("restore");
    let mut h = Hidpp::new(FakeG733::new());
    assert!(g733::apply(&mut h, &dir, &Change::Sidetone(40)).ok());
    let mut f = FakeG733::new();
    f.sidetone = 40;
    f.faults.error_on = vec![EQ];
    let mut h = Hidpp::new(f);
    let out = g733::restore(&mut h, &dir);
    let now = g733::read_state(&mut h).unwrap();
    assert_eq!(now.sidetone, Some(0), "sidetone is back ({:?})", out.error);
}

/// The confirmation must name a part that will be sent although it cannot be read now.
#[test]
fn restore_sheet_names_an_unreadable_part() {
    let copy = g733::read_state(&mut Hidpp::new(FakeG733::new())).unwrap();
    let mut now = copy.clone();
    now.eq = None;
    now.eq_info = None;
    let sheet = confirm::headset_restore_sheet(&now, &copy);
    assert!(sheet.rows().next().is_some() || !sheet.notes.is_empty(), "nothing about the equalizer");
}

/// "Checked" may be said only when the value was really read back.
#[test]
fn equalizer_not_read_back_is_not_checked() {
    let mut after = g733::read_state(&mut Hidpp::new(FakeG733::new())).unwrap();
    after.eq = None;
    after.eq_info = None;
    assert!(g733::compare(&Change::Eq(vec![1; 10]), &after).is_some());
}

fn read(bus: &FakeRatbag) -> Mouse {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => m,
        other => panic!("not ready: {other:?}"),
    }
}

/// After a write the mouse refused, "Vrati" must try again, not say that all is back already.
#[test]
fn failed_restore_can_be_repeated() {
    let dir = temp_dir("again");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].report_rate = Some(500);
    assert!(edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST).ok());
    bus.faults.borrow_mut().write_fails = true;
    assert!(!edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST).ok());
    bus.faults.borrow_mut().write_fails = false;
    // Honest until ratbagd reads the mouse again: neither "all is back" nor a blind write.
    let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST);
    assert!(!out.ok() && !out.wrote, "says that the mouse has to be plugged in again");
    bus.replug();
    let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST);
    assert!(out.ok() && out.wrote, "{:?}", out.error);
    assert_eq!(bus.committed.borrow().profiles[1].report_rate, Some(1000));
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
    let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST);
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

/// The left click is checked against the mouse as it is now, not as it was when the window read it.
#[test]
fn left_click_is_checked_on_the_fresh_mouse() {
    let dir = temp_dir("left");
    let mut m = sample_g502();
    m.profiles[1].buttons[3].mapping = Mapping::Button(1);
    let bus = FakeRatbag::new(m).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].buttons[0].mapping = Mapping::Button(2);
    // Another program takes the second left click away meanwhile.
    bus.press_hardware(|m| m.profiles[1].buttons[3].mapping = Mapping::Button(4));
    edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST);
    assert!(bus.committed.borrow().profiles[1].buttons.iter().any(|b| b.mapping == Mapping::Button(1)), "no left click left");
}

/// From colour cycling (its stored colour is black) to "Stalno": the light must not go out.
#[test]
fn steady_after_cycle_is_not_black() {
    let mut led = sample_g502().profiles[0].leds[0].clone();
    edit::set_led_mode(&mut led, LedMode::On);
    assert_ne!(led.color, (0, 0, 0));
}

/// There and back again is no change.
#[test]
fn effect_there_and_back_is_no_change() {
    let mut base = sample_g502();
    base.profiles[3].leds[0].brightness = 0; // as the real mouse reports in "Stalno"
    let mut e = base.clone();
    edit::set_led_mode(&mut e.profiles[3].leds[0], LedMode::Breathing);
    edit::set_led_mode(&mut e.profiles[3].leds[0], LedMode::On);
    let ops: Vec<WriteOp> = edit::diff(&base, &e);
    assert!(ops.is_empty(), "{ops:?}");
}
