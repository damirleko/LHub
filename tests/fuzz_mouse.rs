//! Random edits of the fake mouse (always the same ones, from fixed seeds): whatever is applied
//! must be on the mouse, nothing else may change, and the first copy brings everything back.

use std::path::PathBuf;

use moji_uredjaji::edit::{self, Timing, WriteOp};
use moji_uredjaji::fake::{sample_g502, FakeRatbag};
use moji_uredjaji::keys;
use moji_uredjaji::levels;
use moji_uredjaji::mouse::{self, Dpi, LedMode, Mapping, Mouse, MouseStatus};
use moji_uredjaji::onboard::{HidppMouse, LiveMouse};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("moji-uredjaji-fuzz-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn read(bus: &FakeRatbag) -> Mouse {
    match mouse::read_mouse(bus) {
        MouseStatus::Ready(m) => m,
        other => panic!("not ready: {other:?}"),
    }
}

/// One change a person can make in the window.
fn random_edit(m: &mut Mouse, r: &mut Rng) {
    let p = &mut m.profiles[r.below(5)];
    let level = r.below(5) as u32;
    match r.below(9) {
        0 => p.report_rate = Some([125, 250, 500, 1000][r.below(4)]),
        1 | 2 => {
            let x = &mut p.resolutions[level as usize];
            if !x.disabled {
                x.dpi = Dpi::Single(x.supported[r.below(x.supported.len())]);
            }
        }
        3 => drop(levels::set_enabled(p, level, r.below(2) == 0)),
        4 => drop(levels::make_default(p, level)),
        5 => {
            let mods: &[u32] = [&[][..], &[29], &[29, 42]][r.below(3)];
            p.buttons[r.below(11)].mapping = keys::combo_macro(mods, 16 + r.below(10) as u32);
        }
        6 => {
            let v = [Mapping::Button(1), Mapping::Button(3), Mapping::None, Mapping::Key(30), Mapping::Special((1 << 30) + 9)];
            p.buttons[r.below(11)].mapping = v[r.below(5)].clone();
        }
        7 => {
            let mode = [LedMode::Off, LedMode::On, LedMode::Cycle, LedMode::Breathing][r.below(4)];
            edit::set_led_mode(&mut p.leds[r.below(2)], mode);
        }
        _ => p.leds[r.below(2)].color = (r.below(256) as u8, r.below(256) as u8, r.below(256) as u8),
    }
}

#[test]
fn random_edits_are_written_exactly_and_restored() {
    let (mut written, mut refused) = (0, 0);
    for seed in 1..=400u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let dir = temp_dir(&format!("write-{seed}"));
        let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
        let mut hw = HidppMouse::new(bus.hw());
        // Several rounds of "Primijeni", as during a real session, with G keys pressed between.
        for round in 0..3 {
            let mut base = read(&bus);
            edit::with_live(&mut base, Some(hw.read().unwrap()));
            let mut edited = base.clone();
            for _ in 0..1 + r.below(8) {
                random_edit(&mut edited, &mut r);
            }
            // The key can be pressed after the window read the mouse, too.
            let on: Vec<u32> = {
                let p = bus.real_now().0 as usize;
                base.profiles[p].resolutions.iter().filter(|x| !x.disabled).map(|x| x.index).collect()
            };
            let level = on[r.below(on.len())];
            bus.press_g_key(|s| s.level = level);
            let before = bus.real_now();

            let ops = edit::diff(&base, &edited);
            if ops.is_empty() {
                continue;
            }
            let writes = bus.writes().len();
            let ok = edit::validate(&base, &edited).is_empty();
            let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &edited, Timing::TEST);
            let what = format!("seed {seed}, round {round}: {ops:?}");
            if !ok {
                refused += 1;
                assert!(!out.ok() && !out.wrote, "{what}: refused");
                assert_eq!(bus.writes().len(), writes, "{what}: nothing sent");
                continue;
            }
            written += 1;
            assert!(out.ok(), "{what}: {:?} {:?}", out.error, out.mismatches);
            let now = bus.committed.borrow().clone();
            assert!(edit::diff(&now, &edited).is_empty(), "{what}: on the mouse as edited");
            for p in &now.profiles {
                assert!(p.buttons.iter().any(|b| b.mapping == Mapping::Button(1)), "{what}: left click");
                assert!(p.resolutions.iter().any(|x| x.default && !x.disabled), "{what}: default level usable");
            }
            // Same profile and level, unless that level was just switched off.
            let off = now.profiles[before.0 as usize].resolutions[before.1 as usize].disabled;
            if off {
                assert_eq!(bus.real_now().0, before.0, "{what}: same profile");
            } else {
                assert_eq!(bus.real_now(), before, "{what}: same profile and level");
            }
        }
        if dir.exists() {
            let before = bus.real_now();
            let was = bus.committed.borrow().clone();
            let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST);
            assert!(out.ok(), "seed {seed}: restore {:?} {:?}", out.error, out.mismatches);
            let left = edit::diff(&bus.committed.borrow(), &sample_g502());
            for op in &left {
                if let WriteOp::ResolutionDefault { profile, .. } = op {
                    let name = format!("Profil {} · Zadana DPI razina: ostaje razina ", profile + 1);
                    assert!(out.not_restored.iter().any(|l| l.starts_with(&name)), "seed {seed}: {name} not said: {:?}", out.not_restored);
                    continue;
                }
                let (profile, level) = match op {
                    WriteOp::ResolutionDpi { profile, res, .. } => (profile, res),
                    WriteOp::ResolutionEnabled { profile, res, .. } => (profile, res),
                    other => panic!("seed {seed}: not back: {other:?}"),
                };
                let name = format!("Profil {} · DPI razina {}:", profile + 1, level + 1);
                assert!(out.not_restored.iter().any(|l| l.starts_with(&name)), "seed {seed}: {name} not said: {:?}", out.not_restored);
            }
            for p in &bus.committed.borrow().profiles {
                for (x, w) in p.resolutions.iter().zip(&was.profiles[p.index as usize].resolutions) {
                    assert!(x.disabled || !w.disabled || x.dpi != Dpi::Single(100), "seed {seed}: no level is switched on at 100 DPI");
                }
            }
            assert_eq!(bus.real_now().0, before.0, "seed {seed}: restore keeps the profile");
        }
        let _ = std::fs::remove_dir_all(&dir);
        // Only reading and switching functions, never the memory ones.
        let bad: Vec<u8> = bus.real.borrow().functions().into_iter().filter(|f| ![2, 3, 4, 11, 12].contains(f)).collect();
        assert!(bad.is_empty(), "seed {seed}: forbidden functions {bad:?}");
    }
    assert!(written > 500 && refused > 20, "both paths are tried: {written} written, {refused} refused");
}

/// A write that stopped half-way leaves its first part in ratbagd's memory. The next "Primijeni"
/// (something else) must not store that part in the mouse without showing it.
#[test]
fn stopped_write_is_not_stored_by_the_next_one() {
    let dir = temp_dir("stopped");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].report_rate = Some(500);
    e.profiles[1].leds[0].color = (1, 2, 3);
    bus.faults.borrow_mut().fail_set = Some("Color".into());
    assert!(!edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST).ok());
    assert_eq!(bus.committed.borrow().profiles[1].report_rate, Some(1000), "nothing is on the mouse");
    bus.faults.borrow_mut().fail_set = None;

    // The window now reads ratbagd again and the person changes only the DPI of profile 3.
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[2].resolutions[0].dpi = Dpi::Single(2000);
    let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST);
    assert!(!out.ok() && !out.wrote, "refused while ratbagd holds the first part");
    assert!(!out.first_copy_created);
    bus.replug();
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[2].resolutions[0].dpi = Dpi::Single(2000);
    let shown = edit::change_list(&base, &e).len();
    let before = bus.committed.borrow().clone();
    assert!(edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST).ok());
    let stored = edit::diff(&before, &bus.committed.borrow());
    assert_eq!(stored.len(), shown, "only what the confirmation showed is stored: {stored:?}");
}

/// When the mouse itself cannot be read, Commit would select the profile ratbagd remembers.
#[test]
fn write_without_live_reading_keeps_the_profile() {
    let dir = temp_dir("no-live");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[2].report_rate = Some(1000);
    let out = edit::apply_changes(&bus, None, &dir, &base, &e, Timing::TEST);
    assert_eq!(bus.real_now(), (3, 1), "wrote: {}, {:?}", out.wrote, out.notes);
}

/// Values another program left unwritten must not become the first copy.
#[test]
fn first_copy_is_not_made_from_unwritten_values() {
    let dir = temp_dir("foreign");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    bus.working.borrow_mut().profiles[1].report_rate = Some(125);
    bus.dirty.borrow_mut().insert(1);
    let base = read(&bus);
    assert_eq!(base.unwritten, [1]);
    let mut e = base.clone();
    e.profiles[2].report_rate = Some(1000);
    let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST);
    assert!(!out.ok() && !out.wrote);
    assert!(bus.writes().is_empty() && !dir.exists(), "nothing sent, nothing saved");
}
