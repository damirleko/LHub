//! Step 2 tests: changing the mouse through a fake ratbagd.

mod common;

use lhub::backup;
use lhub::edit::{self, WriteOp};
use lhub::fake::{sample_g502, FakeRatbag};
use lhub::onboard::HidppMouse;
use lhub::mouse::{Dpi, LedMode, MacroEvent, Mapping, Mouse};

use common::{read, temp_dir, NOW};

const KEY_A: u32 = 30;
const KEY_ALT: u32 = 56;

fn edit(m: &Mouse, f: impl FnOnce(&mut Mouse)) -> Mouse {
    let mut e = m.clone();
    f(&mut e);
    e
}

#[test]
fn reads_back_the_five_profiles_from_the_fake() {
    let bus = FakeRatbag::new(sample_g502());
    let m = read(&bus);
    assert_eq!(m, sample_g502());
    assert_eq!(m.profiles.len(), 5);
}

#[test]
fn apply_saves_first_copy_writes_and_verifies() {
    let dir = temp_dir("apply");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| {
        let p = &mut m.profiles[1];
        p.resolutions[1].dpi = Dpi::Single(850);
        p.report_rate = Some(500);
        p.buttons[3].mapping = Mapping::Special((1 << 30) + 9);
        p.leds[0].color = (97, 214, 255);
    });
    let changes = edit::change_list(&base, &edited);
    let texts: Vec<_> = changes.iter().map(|c| c.text()).collect();
    assert!(texts.contains(&"Profil 2 · DPI razina 2: 800 → 850".to_string()), "{texts:?}");
    assert!(texts.contains(&"Profil 2 · Brzina javljanja: 1000 Hz → 500 Hz".to_string()), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("Bočna tipka natrag (G4): Natrag → DPI gore")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("#00DCFF → #61D6FF")), "{texts:?}");

    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert!(out.first_copy_created);
    // The backup is the state before the write.
    let saved = backup::load_first_copy(&dir).unwrap().unwrap();
    assert_eq!(saved.mouse, sample_g502());
    // The mouse now has the new values.
    assert_eq!(bus.committed.borrow().profiles[1].resolutions[1].dpi, Dpi::Single(850));
    // Backup was written before the first Set (the file exists; first write happened after).
    assert!(bus.writes().last().unwrap().ends_with("Commit"));
}

#[test]
fn first_copy_is_never_overwritten() {
    let dir = temp_dir("never-overwrite");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let e1 = edit(&base, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(900));
    assert!(edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &e1, NOW).ok());
    let first = std::fs::read_to_string(backup::first_copy_path(&dir)).unwrap();

    let base2 = read(&bus);
    let e2 = edit(&base2, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(1000));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base2, &e2, NOW);
    assert!(out.ok());
    assert!(!out.first_copy_created);
    assert_eq!(std::fs::read_to_string(backup::first_copy_path(&dir)).unwrap(), first);
    assert_eq!(backup::load_first_copy(&dir).unwrap().unwrap().mouse.profiles[1].resolutions[1].dpi, Dpi::Single(800));
}

#[test]
fn no_write_when_backup_cannot_be_saved() {
    // The backup "folder" is a file, so the copy cannot be saved.
    let dir = temp_dir("blocked");
    std::fs::write(&dir, "not a folder").unwrap();
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(900));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.error.as_deref().unwrap().contains("nije spremljena"));
    assert!(!out.wrote);
    assert!(bus.writes().is_empty(), "wrote without backup: {:?}", bus.writes());
}

#[test]
fn no_write_when_existing_first_copy_is_damaged() {
    let dir = temp_dir("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(backup::first_copy_path(&dir), "{ broken").unwrap();
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(900));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.error.is_some());
    assert!(bus.writes().is_empty());
    // And the damaged file is left alone.
    assert_eq!(std::fs::read_to_string(backup::first_copy_path(&dir)).unwrap(), "{ broken");
}

#[test]
fn profile_cannot_lose_left_click() {
    let dir = temp_dir("left-click");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[0].buttons[0].mapping = Mapping::Button(2));
    let problems = edit::validate(&base, &edited);
    assert!(problems.iter().any(|p| p.contains("Profil 1") && p.contains("lijevi klik")), "{problems:?}");
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.error.is_some());
    assert!(bus.writes().is_empty());

    // Moving left click to another button is fine.
    let moved = edit(&base, |m| {
        m.profiles[0].buttons[0].mapping = Mapping::Button(4);
        m.profiles[0].buttons[3].mapping = Mapping::Button(1);
    });
    assert!(edit::validate(&base, &moved).is_empty());
}

#[test]
fn dpi_and_rate_limited_to_supported_values() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let bad_dpi = edit(&base, |m| m.profiles[1].resolutions[0].dpi = Dpi::Single(855));
    assert!(edit::validate(&base, &bad_dpi).iter().any(|p| p.contains("855")));
    let too_high = edit(&base, |m| m.profiles[1].resolutions[0].dpi = Dpi::Single(26000));
    assert!(!edit::validate(&base, &too_high).is_empty());
    let bad_rate = edit(&base, |m| m.profiles[1].report_rate = Some(2000));
    assert!(edit::validate(&base, &bad_rate).iter().any(|p| p.contains("2000")));
    // Unchanged values the mouse already has (1050 DPI in profile 4) never block a write.
    let ok = edit(&base, |m| m.profiles[3].report_rate = Some(500));
    assert!(edit::validate(&base, &ok).is_empty(), "{:?}", edit::validate(&base, &ok));
    // Step 4e: switching off the level the mouse uses is no longer refused here; when writing,
    // the mouse goes to the default level (see step4e.rs).
    let off = edit(&base, |m| m.profiles[1].resolutions[1].disabled = true);
    assert!(edit::validate(&base, &off).is_empty(), "{:?}", edit::validate(&base, &off));
}

#[test]
fn enabling_a_level_and_making_it_active_is_ordered() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| {
        let p = &mut m.profiles[2];
        p.resolutions[1].disabled = false;
        p.resolutions[1].dpi = Dpi::Single(1600);
        for r in &mut p.resolutions {
            r.active = r.index == 1;
        }
    });
    let ops = edit::diff(&base, &edited);
    assert_eq!(
        ops,
        vec![
            WriteOp::ResolutionEnabled { profile: 2, res: 1, enabled: true },
            WriteOp::ResolutionDpi { profile: 2, res: 1, dpi: Dpi::Single(1600) },
            // Step 4e: the active level is not written with Primijeni.
        ]
    );
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &temp_dir("order"), &base, &edited, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
}

/// Point 1: Commit returns 0 before the mouse is written; success only once IsDirty is false.
#[test]
fn waits_for_is_dirty_to_clear_after_commit() {
    let dir = temp_dir("dirty-ok");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(900));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert!(bus.dirty.borrow().is_empty());
    // The fake only finished the write because the app kept checking after Commit.
    assert_eq!(bus.committed.borrow().profiles[1].resolutions[1].dpi, Dpi::Single(900));
    let log = bus.log.borrow();
    let commit = log.iter().position(|l| l.ends_with("Commit")).unwrap();
    assert!(log[commit + 1..].iter().any(|l| l.contains("/profile/") && l.starts_with("GetAll")));
}

/// Point 1: the write fails after Commit returned 0. ratbagd keeps the new values in memory,
/// so reading back "matches" — only IsDirty shows the failure.
#[test]
fn write_failure_after_commit_is_reported_through_is_dirty() {
    let dir = temp_dir("dirty-fail");
    let bus = FakeRatbag::new(sample_g502());
    bus.faults.borrow_mut().write_fails = true;
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].resolutions[1].dpi = Dpi::Single(900));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(!out.ok());
    let err = out.error.as_deref().unwrap();
    assert!(err.contains("IsDirty") && err.contains("Profil 2"), "{err}");
    // The values in ratbagd's memory look right, which is why this check is needed.
    assert!(out.mismatches.is_empty(), "{:?}", out.mismatches);
    assert_eq!(bus.working.borrow().profiles[1].resolutions[1].dpi, Dpi::Single(900));
    assert_eq!(bus.committed.borrow().profiles[1].resolutions[1].dpi, Dpi::Single(800));
    assert!(out.wrote, "Vrati staro must be offered");
}

/// Point 3: a single key is always sent as a short macro (type 4), never as type 3.
#[test]
fn single_key_is_sent_as_press_release_macro() {
    let dir = temp_dir("key-macro");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].buttons[3].mapping = Mapping::Key(KEY_A));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    let writes = bus.writes();
    assert!(writes.iter().any(|w| w.ends_with("/p1/b3 Mapping type=4")), "{writes:?}");
    assert!(!writes.iter().any(|w| w.contains("type=3")), "{writes:?}");
    assert_eq!(
        bus.committed.borrow().profiles[1].buttons[3].mapping,
        Mapping::Macro(vec![MacroEvent::Press(KEY_A), MacroEvent::Release(KEY_A)])
    );
}

/// Point 3 also holds for "Vrati staro": a key in the first copy goes back as a macro.
#[test]
fn restore_sends_a_saved_key_as_macro() {
    let dir = temp_dir("key-restore");
    let mut start = sample_g502();
    start.profiles[0].buttons[4].mapping = Mapping::Key(KEY_A);
    let bus = FakeRatbag::new(start);
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[0].buttons[4].mapping = Mapping::Button(5));
    assert!(edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW).ok());
    bus.log.borrow_mut().clear();
    let back = edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, NOW);
    assert!(back.ok(), "{:?} {:?}", back.error, back.mismatches);
    let writes = bus.writes();
    assert!(writes.iter().any(|w| w.ends_with("/p0/b4 Mapping type=4")), "{writes:?}");
    assert!(!writes.iter().any(|w| w.contains("type=3")), "{writes:?}");
}

/// Macros already on the mouse (profile 3: Ctrl+C, Ctrl+V) are read, saved and restored.
#[test]
fn existing_macros_survive_backup_and_restore() {
    let dir = temp_dir("macros");
    let original = sample_g502();
    let bus = FakeRatbag::new(original.clone());
    let base = read(&bus);
    let edited = edit(&base, |m| {
        m.profiles[2].buttons[6].mapping = Mapping::Button(3);
        m.profiles[2].buttons[7].mapping = Mapping::None;
        m.profiles[2].buttons[5].mapping = Mapping::Button(1);
    });
    assert!(edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW).ok());
    let saved = lhub::backup::load_first_copy(&dir).unwrap().unwrap();
    assert_eq!(saved.mouse.profiles[2].buttons[6].mapping, original.profiles[2].buttons[6].mapping);
    assert!(edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, NOW).ok());
    let now = bus.committed.borrow().clone();
    assert_eq!(now.profiles[2].buttons[6].mapping, original.profiles[2].buttons[6].mapping);
    assert_eq!(now.profiles[2].buttons[7].mapping, original.profiles[2].buttons[7].mapping);
    assert_eq!(
        lhub::labels::mapping_text(&now.profiles[2].buttons[6].mapping),
        "Makro: ↓Ctrl ↕C ↑Ctrl"
    );
}

#[test]
fn failing_set_stops_and_is_reported() {
    let bus = FakeRatbag::new(sample_g502());
    bus.faults.borrow_mut().fail_set = Some("Mapping".into());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].buttons[4].mapping = Mapping::Button(3));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &temp_dir("failset"), &base, &edited, NOW);
    assert!(out.error.as_deref().unwrap().contains("Bočna tipka naprijed"), "{:?}", out.error);
    assert!(!bus.writes().iter().any(|w| w.ends_with("Commit")));
}

/// Piper issue 1076: on the wired G502 HERO a single key can come back with extra modifiers.
#[test]
fn piper_1076_extra_modifiers_on_a_key_are_detected() {
    let dir = temp_dir("piper1076");
    let bus = FakeRatbag::new(sample_g502());
    bus.faults.borrow_mut().add_modifier_to_keys = Some(KEY_ALT);
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].buttons[3].mapping = Mapping::Key(KEY_A));
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(!out.ok());
    assert_eq!(out.mismatches.len(), 1, "{:?}", out.mismatches);
    let msg = &out.mismatches[0];
    assert!(msg.contains("Bočna tipka natrag (G4)"), "{msg}");
    assert!(msg.contains("modifikatore (Alt)"), "{msg}");
    assert!(msg.contains("1076"), "{msg}");

    // And "Vrati staro" puts the button back.
    let back = edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, NOW);
    assert!(back.ok(), "{:?} {:?}", back.error, back.mismatches);
    assert_eq!(bus.committed.borrow().profiles[1].buttons[3].mapping, Mapping::Button(4));
}

#[test]
fn key_and_single_tap_macro_are_the_same() {
    let tap = Mapping::Macro(vec![MacroEvent::Press(KEY_A), MacroEvent::Release(KEY_A)]);
    assert!(edit::same_mapping(&Mapping::Key(KEY_A), &tap));
    assert_eq!(edit::added_modifiers(&Mapping::Key(KEY_A), &tap), None);
    let with_ctrl = Mapping::Macro(vec![
        MacroEvent::Press(29),
        MacroEvent::Press(KEY_A),
        MacroEvent::Release(KEY_A),
        MacroEvent::Release(29),
    ]);
    assert_eq!(edit::added_modifiers(&Mapping::Key(KEY_A), &with_ctrl), Some(vec![29]));
}

#[test]
fn unreleased_macro_key_is_refused() {
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| {
        m.profiles[1].buttons[6].mapping = Mapping::Macro(vec![MacroEvent::Press(48)]);
    });
    assert!(edit::validate(&base, &edited).iter().any(|p| p.contains("ne otpušta")));
}

#[test]
fn restore_brings_back_all_five_profiles() {
    let dir = temp_dir("restore");
    let original = sample_g502();
    let bus = FakeRatbag::new(original.clone());
    let base = read(&bus);
    let edited = edit(&base, |m| {
        m.profiles[0].resolutions[0].dpi = Dpi::Single(1000);
        m.profiles[1].report_rate = Some(125);
        m.profiles[2].buttons[6].mapping = Mapping::Button(3); // was the Ctrl+C macro
        m.profiles[3].leds[1].mode = LedMode::Off;
        m.profiles[4].resolutions[1].disabled = false;
        for p in &mut m.profiles {
            p.active = p.index == 3;
        }
    });
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert_ne!(*bus.committed.borrow(), original);

    let restored = edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, NOW);
    assert!(restored.ok(), "{:?} {:?}", restored.error, restored.mismatches);
    assert!(!restored.changes.is_empty());
    let now = bus.committed.borrow().clone();
    // Disabled levels keep whatever DPI they hold; everything that matters is back.
    assert!(edit::diff(&now, &original).is_empty(), "{:?}", edit::diff(&now, &original));
    assert_eq!(now.profiles[2].buttons[6].mapping, original.profiles[2].buttons[6].mapping);
    assert!(now.profiles[1].active);
}

#[test]
fn restore_without_first_copy_writes_nothing() {
    let bus = FakeRatbag::new(sample_g502());
    let out = edit::restore_first_copy(&bus, Some(&mut HidppMouse::new(bus.hw())), &temp_dir("no-copy"), NOW);
    assert!(out.error.is_some());
    assert!(bus.writes().is_empty());
}

#[test]
fn hardware_dpi_button_press_shows_on_next_read() {
    // If ratbagd updates its state when the DPI or profile button is pressed,
    // the next read shows it. (Whether the real ratbagd does this is checked on hardware.)
    let bus = FakeRatbag::new(sample_g502());
    bus.press_hardware(|m| {
        for r in &mut m.profiles[1].resolutions {
            r.active = r.index == 2;
        }
        for p in &mut m.profiles {
            p.active = p.index == 1;
        }
    });
    let m = read(&bus);
    assert!(m.profiles[1].resolutions[2].active);
}

#[test]
fn apply_does_not_undo_a_dpi_change_made_on_the_mouse_meanwhile() {
    let dir = temp_dir("meanwhile");
    let bus = FakeRatbag::new(sample_g502());
    let base = read(&bus);
    let edited = edit(&base, |m| m.profiles[1].report_rate = Some(250));
    // The person presses "DPI up" after the window was read.
    bus.press_hardware(|m| {
        for r in &mut m.profiles[1].resolutions {
            r.active = r.index == 2;
        }
    });
    bus.press_g_key(|r| r.level = 2);
    let out = edit::apply_changes(&bus, Some(&mut HidppMouse::new(bus.hw())), &dir, &base, &edited, NOW);
    assert!(out.ok(), "{:?}", out.mismatches);
    assert!(bus.committed.borrow().profiles[1].resolutions[2].active);
}

/// The folder keeps the app's old name on purpose: the first copy of the mouse settings lives
/// there, and under another path the app would miss it and save a new one over changed settings.
#[test]
fn first_copy_folder_keeps_the_old_name() {
    let dir = backup::default_dir().unwrap();
    assert!(dir.ends_with(".local/share/moji-uredjaji"), "{}", dir.display());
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
    edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, NOW);
    assert!(bus.committed.borrow().profiles[1].buttons.iter().any(|b| b.mapping == Mapping::Button(1)), "no left click left");
}
