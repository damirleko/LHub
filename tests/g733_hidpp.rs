//! Step 4 tests: G733 over HID++ 2.0 with a fake headset only (never the real one).

mod common;

use std::path::PathBuf;

use lhub::fake_g733::FakeG733;
use lhub::g733::{self, Change, ReadError, EFFECT_BREATHE, EFFECT_CYCLE, EFFECT_OFF, EFFECT_STATIC};
use lhub::hidpp::{Hidpp, HidppError, FEATURE_EQUALIZER, FEATURE_LEDS, FEATURE_SIDETONE};

use common::temp_dir;

fn session(f: FakeG733) -> Hidpp<FakeG733> {
    Hidpp::new(f)
}

#[test]
fn reads_the_real_state_of_the_headset() {
    let mut h = session(FakeG733::new());
    let s = g733::read_state(&mut h).unwrap();
    let info = s.eq_info.clone().unwrap();
    assert_eq!(info.bands_hz, vec![32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]);
    assert_eq!((info.min_db, info.max_db), (-12, 12));
    assert_eq!(s.eq, Some(vec![0; 10]));
    assert_eq!(s.sidetone, Some(0));
    assert_eq!(s.auto_off, Some(30));
    assert_eq!(s.zones.len(), 2);
    assert_eq!(g733::zone_name(&s.zones[0]), "Donje ledice");
    assert_eq!(g733::zone_name(&s.zones[1]), "Gornje ledice");
    assert_eq!(s.light(0).unwrap().effect, EFFECT_STATIC);
    let strips = s.light(1).unwrap();
    assert_eq!(strips.effect, EFFECT_BREATHE);
    assert_eq!(strips.brightness(), Some(100));
    assert_eq!(strips.period_ms(), 4000);
    assert!(s.complete());
    assert!(s.notes.is_empty(), "{:?}", s.notes);
}

#[test]
fn feature_index_is_asked_not_hard_coded() {
    let mut f = FakeG733::new();
    // Move the sidetone feature somewhere else: the app must still find it.
    for e in &mut f.table {
        if e.0 == 0x8300 {
            e.1 = 13;
        }
    }
    let mut h = session(f);
    assert_eq!(g733::read_sidetone(&mut h).unwrap(), 0);
    assert_eq!(h.transport.lookups_of(FEATURE_SIDETONE), 1);
    let first = &h.transport.sent[0];
    assert_eq!(&first[..6], &[0x11, 0xFF, 0x00, first[3], 0x83, 0x00]);
    assert_eq!(first[3] >> 4, 0, "root function 0");
    // A new connection asks again.
    let mut h2 = session(FakeG733::new());
    g733::read_sidetone(&mut h2).unwrap();
    assert_eq!(h2.transport.lookups_of(FEATURE_SIDETONE), 1);
}

#[test]
fn messages_are_20_bytes_with_random_swid() {
    let mut h = session(FakeG733::new());
    g733::read_state(&mut h).unwrap();
    let swids: std::collections::BTreeSet<u8> = h.transport.sent.iter().map(|m| m[3] & 0x0F).collect();
    assert!(h.transport.sent.iter().all(|m| m.len() == 20 && m[0] == 0x11 && m[1] == 0xFF));
    assert!(swids.iter().all(|s| (1..=15).contains(s)));
    assert!(swids.len() > 3, "swid should vary: {swids:?}");
}

#[test]
fn wrong_reply_is_ignored_and_times_out() {
    let mut f = FakeG733::new();
    f.faults.wrong_reply = true;
    let mut h = session(f);
    assert_eq!(g733::read_sidetone(&mut h), Err(HidppError::Timeout));
    assert!(matches!(g733::read_state(&mut session({
        let mut f = FakeG733::new();
        f.faults.wrong_reply = true;
        f
    })), Err(ReadError::Offline(_))));
}

#[test]
fn timeout_when_nothing_answers() {
    let mut f = FakeG733::new();
    f.faults.silent = true;
    let mut h = session(f);
    let err = g733::read_state(&mut h).unwrap_err();
    assert!(matches!(err, ReadError::Offline(_)), "{err:?}");
    // Gives up after the first unanswered request instead of trying everything.
    assert_eq!(h.transport.sent.len(), 1);
}

#[test]
fn switched_off_headset_shows_no_values_and_gets_no_writes() {
    let d = temp_dir("off");
    let mut f = FakeG733::new();
    f.faults.off = true;
    let mut h = session(f);
    let err = g733::read_state(&mut h).unwrap_err();
    assert!(err.text().contains("ugašene"), "{}", err.text());
    let out = g733::apply(&mut h, &d, &Change::Sidetone(40));
    assert!(!out.ok());
    assert!(out.offline);
    assert!(out.state.is_none());
    assert!(h.transport.calls_to(FEATURE_SIDETONE).iter().all(|(f, _)| *f != 1), "no write to an off headset");
    assert!(!g733::first_copy_path(&d).exists());
}

#[test]
fn device_error_reply_is_reported() {
    let mut f = FakeG733::new();
    f.faults.error_on = vec![0x8310];
    let mut h = session(f);
    // The rest still reads; the equalizer gets a note instead of invented values.
    let s = g733::read_state(&mut h).unwrap();
    assert_eq!(s.eq, None);
    assert!(s.notes.iter().any(|n| n.contains("Ekvilizator")), "{:?}", s.notes);
    assert_eq!(s.sidetone, Some(0));
}

#[test]
fn negative_db_are_read_and_written_as_int8() {
    let d = temp_dir("negative");
    let mut f = FakeG733::new();
    f.eq = [-4, -3, -2, -1, 0, 2, 4, 5, 4, 2];
    let mut h = session(f);
    let s = g733::read_state(&mut h).unwrap();
    assert_eq!(s.eq, Some(vec![-4, -3, -2, -1, 0, 2, 4, 5, 4, 2]));
    let info = s.eq_info.unwrap();
    assert_eq!(g733::matching_preset(s.eq.as_ref().unwrap(), &info), Some(2)); // Koraci

    let curve = vec![-12, -7, -1, 0, 3, 12, 6, -6, 1, -12];
    let out = g733::apply(&mut h, &d, &Change::Eq(curve.clone()));
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    let writes: Vec<_> = h.transport.calls_to(FEATURE_EQUALIZER).into_iter().filter(|(f, _)| *f == 3).collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1[0], 0x02);
    assert_eq!(writes[0].1[1], 0xF4); // -12
    assert_eq!(writes[0].1[2], 0xF9); // -7
    assert_eq!(writes[0].1[3], 0xFF); // -1
    assert_eq!(h.transport.eq.to_vec(), curve);
    // Out-of-range values are clamped to ±12.
    let out = g733::apply(&mut h, &d, &Change::Eq(vec![-20, 20, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert!(out.ok());
    assert_eq!(h.transport.eq[0], -12);
    assert_eq!(h.transport.eq[1], 12);
}

#[test]
fn first_copy_is_saved_before_writing_and_never_overwritten() {
    let d = temp_dir("first-copy");
    let mut h = session(FakeG733::new());
    let out = g733::apply(&mut h, &d, &Change::Sidetone(25));
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert_eq!(out.first_copy_created, Some(g733::first_copy_path(&d)));
    let saved = g733::load_first_copy(&d).unwrap().unwrap();
    assert_eq!(saved.state.sidetone, Some(0));
    assert_eq!(saved.state.auto_off, Some(30));
    let text = std::fs::read_to_string(g733::first_copy_path(&d)).unwrap();

    let out = g733::apply(&mut h, &d, &Change::AutoOff(5));
    assert!(out.ok());
    assert_eq!(out.first_copy_created, None);
    assert_eq!(std::fs::read_to_string(g733::first_copy_path(&d)).unwrap(), text);
}

#[test]
fn no_write_when_first_copy_cannot_be_saved() {
    let d = temp_dir("blocked");
    std::fs::write(&d, "a file, not a folder").unwrap();
    let mut h = session(FakeG733::new());
    let out = g733::apply(&mut h, &d, &Change::Sidetone(25));
    assert!(out.error.is_some());
    assert_eq!(h.transport.sidetone, 0);
    assert!(h.transport.calls_to(FEATURE_SIDETONE).iter().all(|(f, _)| *f == 0));
}

#[test]
fn write_is_read_back_and_compared() {
    let d = temp_dir("verify");
    let mut f = FakeG733::new();
    f.faults.writes_ignored = true;
    let mut h = session(f);
    let out = g733::apply(&mut h, &d, &Change::Sidetone(60));
    assert!(!out.ok());
    assert_eq!(out.mismatches, vec!["Vlastiti glas: trebalo je 60, slušalice javljaju 0".to_string()]);
}

#[test]
fn sidetone_range_is_0_to_100() {
    let d = temp_dir("sidetone");
    let mut h = session(FakeG733::new());
    assert!(g733::apply(&mut h, &d, &Change::Sidetone(100)).ok());
    let out = g733::apply(&mut h, &d, &Change::Sidetone(101));
    assert!(out.error.is_some());
    assert_eq!(h.transport.sidetone, 100);
}

#[test]
fn lights_are_temporary_unless_saved_to_headset() {
    let d = temp_dir("lights");
    let mut h = session(FakeG733::new());
    let s = g733::read_state(&mut h).unwrap();
    let strips = s.light(1).unwrap().with_color((0xD8, 0x9B, 0x6A)).with_brightness(60);
    let out = g733::apply(&mut h, &d, &Change::Light { zone: 1, light: strips.clone(), persist: false });
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    let w: Vec<_> = h.transport.calls_to(FEATURE_LEDS).into_iter().filter(|(f, _)| *f == 3).collect();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].1[0], 1); // zone
    assert_eq!(w[0].1[1], 2); // slot of "breathe"
    assert_eq!(&w[0].1[2..5], &[0xD8, 0x9B, 0x6A]);
    assert_eq!(w[0].1[8], 60); // brightness
    assert_eq!(w[0].1[12], 0, "not permanent");
    assert_eq!(h.transport.persisted[1], None);

    let out = g733::apply(&mut h, &d, &Change::Light { zone: 1, light: strips, persist: true });
    assert!(out.ok());
    let w: Vec<_> = h.transport.calls_to(FEATURE_LEDS).into_iter().filter(|(f, _)| *f == 3).collect();
    assert_eq!(w.last().unwrap().1[12], 1, "permanent only on Spremi u slušalice");
    assert!(h.transport.persisted[1].is_some());
}

#[test]
fn light_effects_encode_like_g733_control() {
    let l = g733::build_light(EFFECT_STATIC, (1, 2, 3), 50, 0);
    assert_eq!(l.params, [1, 2, 3, 0, 0, 0, 0, 0, 0, 0]);
    let l = g733::build_light(EFFECT_BREATHE, (1, 2, 3), 80, 0);
    assert_eq!(l.params, [1, 2, 3, 0x0F, 0xA0, 0, 80, 0, 0, 0]);
    let l = g733::build_light(EFFECT_CYCLE, (1, 2, 3), 70, 0);
    assert_eq!(l.params, [0, 0, 0, 0, 0, 0x27, 0x10, 70, 0, 0]);
    let off = g733::build_light(EFFECT_OFF, (9, 9, 9), 100, 0);
    assert_eq!(off.params, [0; 10]);
}

#[test]
fn restore_brings_back_the_first_copy() {
    let d = temp_dir("restore");
    let mut h = session(FakeG733::new());
    let s = g733::read_state(&mut h).unwrap();
    assert!(g733::apply(&mut h, &d, &Change::Eq(vec![7, 6, 4, 2, 0, 0, 0, 0, 0, 0])).ok());
    assert!(g733::apply(&mut h, &d, &Change::Sidetone(40)).ok());
    assert!(g733::apply(&mut h, &d, &Change::AutoOff(0)).ok());
    let off = s.light(0).unwrap().with_effect(EFFECT_OFF);
    assert!(g733::apply(&mut h, &d, &Change::Light { zone: 0, light: off, persist: false }).ok());

    let out = g733::restore(&mut h, &d);
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    let after = out.state.unwrap();
    assert_eq!(after.eq, s.eq);
    assert_eq!(after.sidetone, Some(0));
    assert_eq!(after.auto_off, Some(30));
    assert!(after.light(0).unwrap().same_as(s.light(0).unwrap()));
    // Restoring never stores lighting permanently.
    let w: Vec<_> = h.transport.calls_to(FEATURE_LEDS).into_iter().filter(|(f, _)| *f == 3).collect();
    assert!(w.iter().all(|(_, p)| p[12] == 0));
}

#[test]
fn restore_without_copy_writes_nothing() {
    let mut h = session(FakeG733::new());
    let out = g733::restore(&mut h, &temp_dir("no-copy"));
    assert!(out.error.is_some());
    assert!(h.transport.sent.is_empty());
}

#[test]
fn only_allowed_features_are_used() {
    let mut h = session(FakeG733::new());
    // G-keys (0x8010) and firmware (0x0003) are refused before anything is sent.
    assert_eq!(h.call(0x8010, 0, &[]), Err(HidppError::NotAllowed(0x8010)));
    assert_eq!(h.call(0x0003, 0, &[]), Err(HidppError::NotAllowed(0x0003)));
    assert!(h.transport.sent.is_empty());
    // A full read + every kind of write touches only the allowed features.
    let d = temp_dir("allowed");
    let s = g733::read_state(&mut h).unwrap();
    let _ = g733::apply(&mut h, &d, &Change::Eq(vec![1; 10]));
    let _ = g733::apply(&mut h, &d, &Change::Sidetone(3));
    let _ = g733::apply(&mut h, &d, &Change::AutoOff(15));
    let _ = g733::apply(&mut h, &d, &Change::Light { zone: 0, light: s.light(0).unwrap().clone(), persist: false });
    let allowed_idx = [0u8, 3, 5, 8, 9];
    for m in &h.transport.sent {
        assert!(allowed_idx.contains(&m[2]), "used feature index {}", m[2]);
        if m[2] == 0 {
            let id = u16::from_be_bytes([m[4], m[5]]);
            assert!([0x8310, 0x8300, 0x1F20, 0x8070].contains(&id), "looked up 0x{id:04X}");
        }
    }
}

#[test]
fn presets_fit_the_band_count() {
    let info = g733::EqInfo { bands_hz: vec![32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000], min_db: -12, max_db: 12 };
    let names: Vec<_> = g733::PRESETS.iter().map(|p| p.0).collect();
    assert_eq!(names, vec!["Ravno", "Bas", "Koraci", "Film"]);
    assert_eq!(g733::preset_gains(&g733::PRESETS[1].1, &info), vec![7, 6, 4, 2, 0, 0, 0, 0, 0, 0]);
    let narrow = g733::EqInfo { min_db: -3, max_db: 3, ..info.clone() };
    assert_eq!(g733::preset_gains(&g733::PRESETS[1].1, &narrow)[0], 3);
    assert_eq!(g733::matching_preset(&[0; 10], &info), Some(0));
    assert_eq!(g733::band_label(16000), "16k");
}

#[test]
fn finds_the_hidraw_node_from_sysfs() {
    let sys = temp_dir("sysfs");
    for (n, id) in [("hidraw0", "0003:0000046D:0000C08B"), ("hidraw3", "0003:0000046D:00000AB5")] {
        let p = sys.join(n).join("device");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("uevent"), format!("DRIVER=hid-generic\nHID_ID={id}\nHID_NAME=x\n")).unwrap();
    }
    let found = lhub::hidpp::find_hidraw_in(&sys, 0x046D, 0x0AB5);
    assert_eq!(found, vec![PathBuf::from("/dev/hidraw3")]);
}

#[test]
fn changing_colour_keeps_bytes_read_from_the_headset() {
    // The real headset reported breathing with waveform byte 6 and period 8000 ms.
    let read = g733::Light { effect: EFFECT_BREATHE, params: [0, 0, 0, 0x1F, 0x40, 6, 100, 0, 0, 0] };
    let c = read.with_color((0x61, 0xD6, 0xFF));
    assert_eq!(c.params, [0x61, 0xD6, 0xFF, 0x1F, 0x40, 6, 100, 0, 0, 0]);
    let b = c.with_brightness(60);
    assert_eq!(b.params, [0x61, 0xD6, 0xFF, 0x1F, 0x40, 6, 60, 0, 0, 0]);
    assert_eq!(b.period_ms(), 8000);
}

#[test]
fn switched_off_via_hidpp10_error_is_offline_too() {
    let mut f = FakeG733::new();
    f.faults.off_hidpp10 = true;
    let mut h = session(f);
    assert!(matches!(g733::read_state(&mut h), Err(ReadError::Offline(_))));
    assert_eq!(h.transport.sent.len(), 1, "stops after the first refused request");
}

#[test]
fn the_charge_state_is_read_with_the_measurement_function_only() {
    use lhub::g733::Charge;
    for (flag, want) in [
        (0x01, Some(Charge::Discharging)),
        (0x03, Some(Charge::Charging)),
        (0x07, Some(Charge::Full)),
        (0x0F, None),
    ] {
        let mut f = FakeG733::new();
        f.power = [0x10, 0x04, flag];
        let mut h = Hidpp::new(f);
        assert_eq!(g733::read_charge(&mut h).unwrap(), want, "flag 0x{flag:02X}");
        let calls = h.transport.calls_to(0x1F20);
        assert!(calls.len() == 1 && calls[0].0 == 0, "{calls:?}");
    }
}

/// The headset reports power changes by itself with software ID 0: that is not our reply.
#[test]
fn a_power_event_is_not_taken_for_the_reply() {
    let mut f = FakeG733::new();
    f.faults.power_event = Some([0x10, 0x68, 0x07]);
    let mut h = Hidpp::new(f);
    assert_eq!(g733::read_charge(&mut h).unwrap(), Some(g733::Charge::Discharging));
}

#[test]
fn an_effect_the_zone_does_not_have_makes_the_copy_incomplete() {
    let d = temp_dir("unknown-effect");
    let mut h = Hidpp::new(FakeG733::new());
    let mut odd = g733::read_state(&mut h).unwrap();
    odd.lights[0].1.effect = 0xFFFF;
    assert!(!odd.complete());
    assert!(g733::ensure_first_copy(&d, &odd).is_err());
    assert!(!g733::first_copy_path(&d).exists());
}

#[test]
fn a_first_copy_of_another_format_is_refused() {
    let d = temp_dir("format");
    let mut h = Hidpp::new(FakeG733::new());
    assert!(g733::apply(&mut h, &d, &Change::Sidetone(25)).ok());
    let p = g733::first_copy_path(&d);
    let t = std::fs::read_to_string(&p).unwrap().replace("\"format\": 1", "\"format\": 99");
    std::fs::write(&p, t).unwrap();
    assert!(g733::load_first_copy(&d).is_err());
    let out = g733::apply(&mut h, &d, &Change::Sidetone(30));
    assert!(!out.ok() && h.transport.sidetone == 25, "{out:?}");
}

/// Lighting that could not be read must not become an incomplete first copy: that copy is never
/// made again, so the original lighting would be lost.
#[test]
fn first_copy_is_not_saved_without_lighting() {
    let dir = temp_dir("copy");
    let mut f = FakeG733::new();
    f.faults.error_on = vec![FEATURE_LEDS];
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
    f.faults.error_on = vec![FEATURE_EQUALIZER];
    let mut h = Hidpp::new(f);
    let out = g733::restore(&mut h, &dir);
    let now = g733::read_state(&mut h).unwrap();
    assert_eq!(now.sidetone, Some(0), "sidetone is back ({:?})", out.error);
}

/// "Checked" may be said only when the value was really read back.
#[test]
fn equalizer_not_read_back_is_not_checked() {
    let mut after = g733::read_state(&mut Hidpp::new(FakeG733::new())).unwrap();
    after.eq = None;
    after.eq_info = None;
    assert!(g733::compare(&Change::Eq(vec![1; 10]), &after).is_some());
}
