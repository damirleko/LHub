//! Step 4c tests with the fake mouse: texts (7), the key note (6), mouse lighting (12) and
//! "Druga tipka…" (17). The window checks for 1 and 6 are in the binary (`cargo test --bin`).

mod common;

use lhub::edit::{self, WriteOp};
use lhub::fake::{sample_g502, FakeRatbag};
use lhub::keys::{self, Captured, Mods};
use lhub::labels;
use lhub::onboard::HidppMouse;
use lhub::mouse::{LedMode, MacroEvent, Mapping};

use common::{read, temp_dir, NOW};

const KEY_T: u32 = 20;
/// GTK on Linux reports evdev code + 8.
const HW: u32 = 8;

// --- 7 ---------------------------------------------------------------------

#[test]
fn confirmation_heading_uses_the_object_form() {
    assert_eq!(labels::write_question(1), "Zapisati 1 promjenu na miš?");
    assert_eq!(labels::write_question(2), "Zapisati 2 promjene na miš?");
    assert_eq!(labels::write_question(5), "Zapisati 5 promjena na miš?");
    assert_eq!(labels::write_question(11), "Zapisati 11 promjena na miš?");
    assert_eq!(labels::write_question(21), "Zapisati 21 promjenu na miš?");
    // The count in the bottom bar stays in the plain form.
    assert_eq!(labels::changes_word(1), "promjena");
}

#[test]
fn restoring_says_vraceno_not_zapisano() {
    assert!(labels::mouse_done(true).starts_with("Vraćeno"));
    assert!(!labels::mouse_done(true).contains("Zapisano"));
    assert!(labels::mouse_done(false).starts_with("Zapisano"));
    assert!(labels::headset_done(true, &[]).starts_with("Vraćeno"));
    assert!(labels::headset_done(false, &["Vlastiti glas: 0 → 10".into()]).starts_with("Zapisano"));
    for t in [labels::mouse_done(true), labels::mouse_done(false)] {
        assert!(!t.contains('\n'), "success is one line");
    }
}

// --- 6 (model) ---------------------------------------------------------------

#[test]
fn key_note_is_short_and_follows_the_buttons() {
    let m = sample_g502();
    // Profil 1 has only mouse/special actions.
    assert!(!labels::needs_key_note(&m.profiles[0].buttons));
    let mut b = m.profiles[0].buttons.clone();
    b[6].mapping = Mapping::Key(KEY_T);
    assert!(labels::needs_key_note(&b));
    b[6].mapping = keys::combo_macro(&[29, 42], KEY_T);
    assert!(labels::needs_key_note(&b));
    // The note must fit in the room the card keeps for it (two lines in a narrow window).
    assert!(labels::KEY_NOTE.chars().count() <= 90, "{}", labels::KEY_NOTE.chars().count());
}

// --- 12 ----------------------------------------------------------------------

#[test]
fn brightness_only_where_the_mouse_reports_it() {
    assert!(!edit::led_shows_brightness(LedMode::On), "Stalno reports 0");
    assert!(!edit::led_shows_brightness(LedMode::Off));
    assert!(edit::led_shows_brightness(LedMode::Breathing));
    assert!(edit::led_shows_brightness(LedMode::Cycle));
    assert!(edit::led_shows_color(LedMode::On) && edit::led_shows_color(LedMode::Breathing));
    assert!(!edit::led_shows_color(LedMode::Cycle) && !edit::led_shows_color(LedMode::Off));
}

#[test]
fn switching_from_stalno_to_disanje_does_not_write_brightness_0() {
    let bus = FakeRatbag::new(sample_g502());
    let mut base = read(&bus);
    // As on the real mouse: "Stalno" reads back brightness 0.
    let p = &mut base.profiles[2];
    p.leds[0].mode = LedMode::On;
    p.leds[0].brightness = 0;
    let mut e = base.clone();
    edit::set_led_mode(&mut e.profiles[2].leds[0], LedMode::Breathing);
    assert_eq!(e.profiles[2].leds[0].brightness, 255);
    let ops = edit::diff(&base, &e);
    assert!(ops.contains(&edit::WriteOp::LedBrightness { profile: 2, led: 0, brightness: 255 }), "{ops:?}");
    // Back to "Stalno": brightness is not touched.
    let mut l = e.profiles[2].leds[0].clone();
    edit::set_led_mode(&mut l, LedMode::On);
    assert_eq!(l.brightness, 255);
}

// --- 17 ----------------------------------------------------------------------

#[test]
fn ctrl_shift_t_becomes_a_short_macro() {
    let mods = Mods { ctrl: true, shift: true, ..Default::default() };
    let got = keys::capture(KEY_T + HW, mods);
    let want = Mapping::Macro(vec![
        MacroEvent::Press(29),
        MacroEvent::Press(42),
        MacroEvent::Press(KEY_T),
        MacroEvent::Release(KEY_T),
        MacroEvent::Release(42),
        MacroEvent::Release(29),
    ]);
    assert_eq!(got, Captured::Action(want.clone()));
    let Mapping::Macro(ev) = &want else { unreachable!() };
    assert_eq!(keys::combo_of(ev), Some((vec![29, 42], KEY_T)));
}

#[test]
fn single_key_is_a_tap_and_esc_cancels() {
    assert_eq!(
        keys::capture(KEY_T + HW, Mods::default()),
        Captured::Action(Mapping::Macro(vec![MacroEvent::Press(KEY_T), MacroEvent::Release(KEY_T)]))
    );
    assert_eq!(keys::capture(1 + HW, Mods::default()), Captured::Cancel);
    assert_eq!(keys::capture(1 + HW, Mods { ctrl: true, ..Default::default() }), Captured::Cancel);
    // Holding only Ctrl or Shift waits for the real key.
    assert_eq!(keys::capture(29 + HW, Mods { ctrl: true, ..Default::default() }), Captured::Waiting);
    assert_eq!(keys::capture(42 + HW, Mods::default()), Captured::Waiting);
}

#[test]
fn captured_combo_is_written_as_macro_and_reads_back() {
    let dir = temp_dir("combo");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let Captured::Action(action) = keys::capture(KEY_T + HW, Mods { ctrl: true, shift: true, ..Default::default() }) else {
        panic!()
    };
    let mut e = base.clone();
    e.profiles[0].buttons[6].mapping = action.clone();
    assert!(edit::validate(&base, &e).is_empty(), "{:?}", edit::validate(&base, &e));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &e, NOW);
    assert!(out.ok(), "{out:?}");
    assert!(bus.writes().iter().any(|w| w.contains("Mapping type=4")), "{:?}", bus.writes());
    assert_eq!(read(&bus).profiles[0].buttons[6].mapping, action);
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
