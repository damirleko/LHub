//! Step 4e: the profile and DPI level the mouse really uses. The fake mouse keeps its real state
//! apart from ratbagd's memory, with ratbagd 0.18's faults (G-keys unseen, profile counted one
//! too far at start, Commit selects what ratbagd remembers).

use std::path::PathBuf;
use std::time::Duration;

use moji_uredjaji::edit::{self, Timing};
use moji_uredjaji::fake::{sample_g502, FakeMouseHw, FakeRatbag};
use moji_uredjaji::hidpp::HidppError;
use moji_uredjaji::labels;
use moji_uredjaji::levels;
use moji_uredjaji::mouse::{self, Dpi, Mouse, MouseStatus};
use moji_uredjaji::onboard::{self, HidppMouse, Live, LiveMouse, FEATURE_ONBOARD};

const NOW: Timing = Timing::TEST;
/// Profil 2 (index 1) of the sample is what ratbagd remembers as active.
const RATBAGD_PROFILE: u32 = 1;
/// The person's mouse on 2026-12-29: profile 4, level 2 (2950 DPI).
const REAL: Live = Live { profile: 3, level: 1 };

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("moji-uredjaji-4e-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn temp_dir_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("moji-uredjaji-4e-{}-{name}", std::process::id()))
}

fn read(bus: &FakeRatbag) -> Mouse {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => m,
        other => panic!("not ready: {other:?}"),
    }
}

/// What the app shows: ratbagd's settings, active profile and level from the mouse itself.
fn shown(bus: &FakeRatbag, hw: &mut HidppMouse<FakeMouseHw>) -> Mouse {
    let mut m = read(bus);
    edit::with_live(&mut m, Some(hw.read().expect("mouse answers")));
    m
}

fn mouse_on_profile_4() -> (FakeRatbag, HidppMouse<FakeMouseHw>) {
    let bus = FakeRatbag::new(sample_g502()).with_real(REAL.profile, REAL.level);
    let hw = HidppMouse::new(bus.hw());
    (bus, hw)
}

fn real(bus: &FakeRatbag) -> Live {
    let (profile, level) = bus.real_now();
    Live { profile, level }
}

#[test]
fn g8_pressed_on_the_mouse_is_seen_and_ratbagd_is_not_trusted() {
    let (bus, mut hw) = mouse_on_profile_4();
    assert_eq!(hw.read().unwrap(), REAL);
    // G8 (DPI up) on the mouse: ratbagd does not notice, the mouse itself does.
    bus.press_g_key(|r| r.level = 2);
    assert_eq!(hw.read().unwrap(), Live { profile: 3, level: 2 });
    let m = read(&bus);
    assert_eq!(m.active_profile().map(|p| p.index), Some(RATBAGD_PROFILE), "ratbagd still thinks profile 2");
    let m = shown(&bus, &mut hw);
    assert_eq!(m.active_profile().map(|p| p.index), Some(3));
    let lv: Vec<u32> = m.profiles[3].resolutions.iter().filter(|r| r.active).map(|r| r.index).collect();
    assert_eq!(lv, vec![2], "the mark is on the level the mouse uses");
    assert!(m.profiles.iter().filter(|p| p.index != 3).all(|p| p.resolutions.iter().all(|r| !r.active)));
    // Only reads were sent.
    assert!(bus.real.borrow().functions().iter().all(|f| [2, 4, 11].contains(f)));
}

#[test]
fn mouse_on_profile_4_while_ratbagd_thinks_2_shows_4() {
    let (bus, mut hw) = mouse_on_profile_4();
    let m = shown(&bus, &mut hw);
    assert_eq!(m.active_profile().map(|p| p.index), Some(3));
    let r = &m.profiles[3].resolutions[1];
    assert!(r.active);
    assert_eq!(labels::mouse_now(3, 1, Some(&r.dpi.label())), "Miš sada: profil 4, 2950 DPI");
    // ratbagd restarted: it counts one too far (mouse 4 → its profile 5). Still shows 4.
    bus.restart_daemon();
    assert_eq!(read(&bus).active_profile().map(|p| p.index), Some(4), "ratbagd's counting fault");
    assert_eq!(shown(&bus, &mut hw).active_profile().map(|p| p.index), Some(3));
}

#[test]
fn apply_on_profile_2_keeps_the_mouse_on_profile_4_level_2() {
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    let mut e = base.clone();
    e.profiles[1].resolutions[0].dpi = Dpi::Single(500);
    e.profiles[1].leds[0].color = (237, 51, 59);
    let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("apply2"), &base, &e, NOW);
    assert!(out.ok(), "{out:?}");
    assert_eq!(real(&bus), REAL, "Primijeni must not move the mouse");
    assert_eq!(out.live_after, Some(REAL));
    // ratbagd was told what the mouse uses right before Commit.
    let log = bus.writes();
    let commit = log.iter().position(|l| l.contains("Commit")).unwrap();
    let set_profile = log.iter().position(|l| l.ends_with("/p3 SetActive")).expect("SetActive on profile 4");
    let set_level = log.iter().position(|l| l.ends_with("/p3/r1 SetActive")).expect("SetActive on its level 2");
    assert!(set_profile < commit && set_level < commit, "{log:?}");
    assert_eq!(bus.committed.borrow().profiles[1].resolutions[0].dpi, Dpi::Single(500));
    // No change in the mouse's profile → no switching calls.
    assert!(bus.real.borrow().switches().is_empty(), "{:?}", bus.real.borrow().calls);
}

#[test]
fn moved_by_commit_is_put_back_with_fn3_then_fn12() {
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    let e = {
        let mut e = base.clone();
        e.profiles[1].report_rate = Some(500);
        e
    };
    // ratbagd moves the mouse after the write anyway (as if it ignored SetActive).
    bus.faults.borrow_mut().gone = false;
    let out = {
        // Same write, but the mouse is pushed to ratbagd's profile 2 right after Commit.
        let mut wrapped = PushAfterCommit { inner: &mut hw, bus: &bus, reads: 0 };
        edit::apply_changes(&bus, Some(&mut wrapped), &temp_dir("moved"), &base, &e, NOW)
    };
    assert!(out.ok(), "{out:?}");
    assert_eq!(real(&bus), REAL);
    assert_eq!(bus.real.borrow().switches(), vec![(3, vec![0, 4, 0]), (12, vec![1, 0, 0])]);
}

/// Moves the fake mouse to profile 2 after the second read (the last one before the write).
struct PushAfterCommit<'a> {
    inner: &'a mut HidppMouse<FakeMouseHw>,
    bus: &'a FakeRatbag,
    reads: u32,
}

impl LiveMouse for PushAfterCommit<'_> {
    fn read(&mut self) -> Result<Live, onboard::LiveError> {
        self.reads += 1;
        if self.reads == 3 {
            self.bus.press_g_key(|r| {
                r.profile = 1;
                r.level = 1;
            });
        }
        self.inner.read()
    }
    fn set_profile(&mut self, p: u32) -> Result<(), onboard::LiveError> {
        self.inner.set_profile(p)
    }
    fn set_level(&mut self, l: u32) -> Result<(), onboard::LiveError> {
        self.inner.set_level(l)
    }
}

#[test]
fn restore_keeps_the_mouse_on_profile_4_level_2_and_leaves_the_copy() {
    let (bus, mut hw) = mouse_on_profile_4();
    let dir = temp_dir("restore");
    // A first write makes the first copy (it records ratbagd's wrong "profile 2 active").
    let base = shown(&bus, &mut hw);
    let mut e = base.clone();
    e.profiles[1].leds[0].color = (237, 51, 59);
    assert!(edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, NOW).ok());
    let copy = std::fs::read(moji_uredjaji::backup::first_copy_path(&dir)).unwrap();
    let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, NOW);
    assert!(out.ok(), "{out:?}");
    assert!(out.wrote);
    assert_eq!(bus.committed.borrow().profiles[1].leds[0].color, sample_g502().profiles[1].leds[0].color);
    assert_eq!(real(&bus), REAL, "restore must not move the mouse to the copy's profile");
    assert!(!out.changes.iter().any(|c| c.what.contains("Aktivn")), "{:?}", out.changes);
    assert_eq!(std::fs::read(moji_uredjaji::backup::first_copy_path(&dir)).unwrap(), copy, "copy unchanged");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn colour_change_in_another_profile_names_both_profiles() {
    // The evening of 2026-12-29: mouse on profile 4 (yellow), the change went to profile 5.
    assert_eq!(labels::write_target_note(&[4], Some(3)).as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profil 5."));
    assert_eq!(
        labels::other_profile_note(4, 3),
        "Uređuješ profil 5, a miš koristi profil 4. Promjenu ćeš osjetiti kad prebaciš miš na profil 5."
    );
    assert_eq!(labels::switch_profile_button(4), "Prebaci miš na profil 5");
    assert_eq!(labels::write_target_note(&[3], Some(3)), None, "same profile: no warning");
    assert_eq!(labels::write_target_note(&[1, 4], Some(3)).as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profile 2 i 5."));
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    let mut e = base.clone();
    e.profiles[4].leds[0].color = (237, 51, 59);
    let written = edit::written_profiles(&edit::diff(&base, &e));
    assert_eq!(labels::write_target_note(&written, Some(hw.read().unwrap().profile)).as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profil 5."));
}

#[test]
fn after_writing_the_used_profile_fn3_then_fn12_reload_it() {
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    let mut e = base.clone();
    e.profiles[3].leds[0].color = (237, 51, 59);
    let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("reload"), &base, &e, NOW);
    assert!(out.ok(), "{out:?}");
    assert_eq!(bus.real.borrow().switches(), vec![(3, vec![0, 4, 0]), (12, vec![1, 0, 0])], "same profile, same level");
    assert_eq!(real(&bus), REAL);
}

#[test]
fn mouse_that_cannot_be_read_directly() {
    let bus = FakeRatbag::new(sample_g502()).with_real(REAL.profile, REAL.level);
    let mut hw = HidppMouse::new(bus.hw());
    hw.hidpp.transport.silent = true;
    hw.hidpp.timeout = Duration::from_millis(5);
    assert!(hw.read().is_err());
    let mut m = read(&bus);
    edit::with_live(&mut m, None);
    assert!(m.active_profile().is_none(), "no profile marked active");
    assert!(m.profiles.iter().all(|p| p.resolutions.iter().all(|r| !r.active)), "no level marked active");
    assert_eq!(labels::write_target_note(&[1], None).as_deref(), Some("Ovo se zapisuje u profil 2. Aktivni profil i razina nisu poznati."));
    let base = m.clone();
    let mut e = m.clone();
    e.profiles[1].report_rate = Some(500);
    let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("unread"), &base, &e, NOW);
    // Without knowing the profile in use nothing is written: Commit would switch the mouse.
    assert!(!temp_dir_path("unread").exists(), "no first copy either");
    assert!(!out.ok() && !out.wrote && out.error.unwrap().contains("ne može izravno pročitati"));
    let out = edit::apply_changes(&bus, None, &temp_dir("unread2"), &base, &e, NOW);
    assert!(!out.ok() && !out.wrote);
    assert!(bus.writes().is_empty());
    assert_eq!(real(&bus), REAL);
}

#[test]
fn only_the_five_allowed_functions_reach_the_mouse() {
    let (bus, mut hw) = mouse_on_profile_4();
    for f in [0u8, 1, 5, 6, 7, 8, 9, 10, 13, 14, 15] {
        assert_eq!(hw.hidpp.call(FEATURE_ONBOARD, f, &[]), Err(HidppError::NotAllowedFunction(FEATURE_ONBOARD, f)));
    }
    for feature in [0x00C2u16, 0x00D0, 0x1802, 0x2201, 0x8010, 0x8070, 0x8110] {
        assert_eq!(hw.hidpp.call(feature, 0, &[]), Err(HidppError::NotAllowed(feature)));
    }
    assert!(hw.hidpp.transport.sent.is_empty(), "refused before a byte is sent");
    // A whole session: read, switch profile and level, write, restore.
    let dir = temp_dir("allowed");
    let base = shown(&bus, &mut hw);
    onboard::switch_profile(&mut hw, 1).unwrap();
    onboard::switch_level(&mut hw, 1, 2).unwrap();
    let mut e = base.clone();
    e.profiles[1].leds[0].color = (1, 2, 3);
    assert!(edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, NOW).ok());
    assert!(edit::restore_first_copy(&bus, Some(&mut hw), &dir, NOW).ok());
    let used = bus.real.borrow().functions();
    assert!(used.iter().all(|f| [2, 3, 4, 11, 12].contains(f)), "{used:?}");
    // Every request went to the root feature (index 0, fn 0) or to 0x8100 found through it.
    for r in &hw.hidpp.transport.sent {
        assert!(r[2] == 0 && r[3] >> 4 == 0 || r[2] == moji_uredjaji::fake::FAKE_ONBOARD_INDEX, "{r:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switches_act_at_once_and_only_on_the_used_profile() {
    let (bus, mut hw) = mouse_on_profile_4();
    // A level of profile 2 while the mouse uses profile 4: refused, nothing sent.
    let err = onboard::switch_level(&mut hw, 1, 2).unwrap_err();
    assert!(err.contains("Prvo prebaci miš na profil 2"), "{err}");
    assert!(bus.real.borrow().switches().is_empty());
    // "Prebaci miš na profil 2": fn 3, no ratbagd, no Commit.
    let now = onboard::switch_profile(&mut hw, 1).unwrap();
    assert_eq!(now.profile, 1);
    onboard::switch_level(&mut hw, 1, 2).unwrap();
    assert_eq!(real(&bus), Live { profile: 1, level: 2 });
    assert!(bus.writes().is_empty(), "{:?}", bus.writes());
}

#[test]
fn switching_off_the_level_in_use_moves_to_the_default_and_says_so() {
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    // Profile 4: 1050 (default), 2950 (the mouse uses it), …; 2950 gets switched off.
    let mut e = base.clone();
    e.profiles[3].resolutions[1].disabled = true;
    let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("off"), &base, &e, NOW);
    assert!(out.ok(), "{out:?}");
    assert_eq!(real(&bus), Live { profile: 3, level: 0 });
    assert!(out.notes.iter().any(|n| n.contains("zadanu razinu 1 (1050 DPI)")), "{:?}", out.notes);
}

#[test]
fn a_switched_on_level_starts_at_800_not_100() {
    let mut m = sample_g502();
    let p = &mut m.profiles[2];
    assert_eq!(p.resolutions[1].dpi, Dpi::Single(100));
    levels::set_enabled(p, 1, true).unwrap();
    assert_eq!(p.resolutions[1].dpi, Dpi::Single(800));
    // A level that already has a real value keeps it.
    let p = &mut m.profiles[0];
    p.resolutions[3].disabled = true;
    levels::set_enabled(p, 3, true).unwrap();
    assert_eq!(p.resolutions[3].dpi, Dpi::Single(6400));
}

#[test]
fn active_profile_and_level_are_never_a_collected_change() {
    let (bus, mut hw) = mouse_on_profile_4();
    let base = shown(&bus, &mut hw);
    let mut e = base.clone();
    edit::with_live(&mut e, Some(Live { profile: 0, level: 2 }));
    assert!(edit::diff(&base, &e).is_empty());
    assert!(edit::change_list(&base, &e).is_empty());
}

/// Loses the answers whose number (from 1) is in `lost`.
struct Lossy<'a> {
    inner: &'a mut HidppMouse<FakeMouseHw>,
    reads: u32,
    lost: &'a [u32],
}

impl LiveMouse for Lossy<'_> {
    fn read(&mut self) -> Result<Live, onboard::LiveError> {
        self.reads += 1;
        if self.lost.contains(&self.reads) {
            return Err(onboard::LiveError::NoAccess("proba".into()));
        }
        self.inner.read()
    }
    fn set_profile(&mut self, p: u32) -> Result<(), onboard::LiveError> {
        self.inner.set_profile(p)
    }
    fn set_level(&mut self, l: u32) -> Result<(), onboard::LiveError> {
        self.inner.set_level(l)
    }
}

#[test]
fn one_lost_answer_does_not_stop_the_write_or_move_the_mouse() {
    // The first read (asked again), and the read right before Commit (the earlier answer is used).
    for (name, lost) in [("first", &[1u32][..]), ("before-commit", &[2][..])] {
        let (bus, mut hw) = mouse_on_profile_4();
        let base = shown(&bus, &mut hw);
        let mut e = base.clone();
        e.profiles[1].report_rate = Some(500);
        let mut live = Lossy { inner: &mut hw, reads: 0, lost };
        let out = edit::apply_changes(&bus, Some(&mut live), &temp_dir(name), &base, &e, NOW);
        assert!(out.ok(), "{name}: {out:?}");
        assert_eq!(real(&bus), REAL, "{name}");
    }
}
