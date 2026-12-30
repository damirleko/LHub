//! Random writes to the fake G733 (fixed seeds): each value reads back as written, the others
//! stay, nothing is stored permanently by accident, and the first copy brings everything back.

mod common;

use lhub::fake_g733::FakeG733;
use lhub::g733::{self, Change};
use lhub::hidpp::Hidpp;

use common::{temp_dir, Rng};

#[test]
fn random_writes_read_back_and_restore() {
    for seed in 1..=300u64 {
        let mut r = Rng::seeded(seed);
        let dir = temp_dir(&format!("hs-{seed}"));
        let mut h = Hidpp::new(FakeG733::new());
        let first = g733::read_state(&mut h).unwrap();
        for step in 0..12 {
            let before = g733::read_state(&mut h).unwrap();
            let zone = r.below(2) as u8;
            let l = before.light(zone).unwrap().clone();
            let light = match r.below(3) {
                0 => l.with_effect([g733::EFFECT_OFF, g733::EFFECT_STATIC, g733::EFFECT_BREATHE, g733::EFFECT_CYCLE][r.below(4)]),
                1 => l.with_color((r.below(256) as u8, r.below(256) as u8, r.below(256) as u8)),
                _ => l.with_brightness(r.below(101) as u8),
            };
            let c = match r.below(4) {
                0 => Change::Eq((0..10).map(|_| r.below(25) as i8 - 12).collect()),
                1 => Change::Sidetone(r.below(101) as u8),
                2 => Change::AutoOff([0, 5, 15, 30, 60][r.below(5)]),
                _ => Change::Light { zone, light, persist: false },
            };
            let out = g733::apply(&mut h, &dir, &c);
            let what = format!("seed {seed}, step {step}: {c:?}");
            assert!(out.ok(), "{what}: {:?} {:?}", out.error, out.mismatches);
            let after = g733::read_state(&mut h).unwrap();
            assert_eq!(g733::compare(&c, &after), None, "{what}");
            // Everything else as before.
            assert!(matches!(c, Change::Eq(_)) || after.eq == before.eq, "{what}: equalizer");
            assert!(matches!(c, Change::Sidetone(_)) || after.sidetone == before.sidetone, "{what}: sidetone");
            assert!(matches!(c, Change::AutoOff(_)) || after.auto_off == before.auto_off, "{what}: auto-off");
            for (z, l) in &before.lights {
                let written = matches!(&c, Change::Light { zone, .. } if zone == z);
                assert!(written || after.light(*z).unwrap().same_as(l), "{what}: zone {z}");
            }
        }
        let out = g733::restore(&mut h, &dir);
        assert!(out.ok(), "seed {seed}: {:?} {:?}", out.error, out.mismatches);
        let end = g733::read_state(&mut h).unwrap();
        assert_eq!((&end.eq, end.sidetone, end.auto_off), (&first.eq, first.sidetone, first.auto_off), "seed {seed}");
        for (z, l) in &first.lights {
            assert!(end.light(*z).unwrap().same_as(l), "seed {seed}: zone {z}");
        }
    }
}
