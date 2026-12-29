//! Step 4h tests: what the new confirmation window lists (without GTK). The window itself is
//! checked in src/ui_tests.rs.

use moji_uredjaji::art::Look;
use moji_uredjaji::confirm::{self, Device, Val};
use moji_uredjaji::edit::{self, WriteOp};
use moji_uredjaji::fake::sample_g502;
use moji_uredjaji::fake_g733::FakeG733;
use moji_uredjaji::g733;
use moji_uredjaji::hidpp::Hidpp;
use moji_uredjaji::levels;
use moji_uredjaji::mouse::{Dpi, LedMode, Mapping, Mouse};

fn mixed() -> (Mouse, Mouse) {
    let base = sample_g502();
    let mut e = base.clone();
    {
        let p = &mut e.profiles[0];
        p.report_rate = Some(500);
        p.resolutions[3].dpi = Dpi::Single(7000);
        p.buttons[5].mapping = Mapping::Special((1 << 30) + 13);
        p.buttons[3].mapping = Mapping::Key(30);
        edit::set_led_mode(&mut p.leds[1], LedMode::Breathing);
        p.leds[1].color = (97, 214, 255);
        p.leds[0].brightness = 128;
        p.leds[0].duration_ms = 2500;
    }
    {
        let p = &mut e.profiles[3];
        p.leds[0].color = (224, 27, 36);
        levels::set_enabled(p, 1, false).unwrap();
        let _ = levels::make_default(p, 2);
    }
    {
        let p = &mut e.profiles[1];
        levels::set_enabled(p, 4, true).unwrap();
        p.resolutions[4].dpi = Dpi::Single(800);
    }
    (base, e)
}

/// Point 2: nothing that is written is missing from the list; one row per write, grouped by
/// profile in the order written.
#[test]
fn every_written_change_has_its_row() {
    let (base, e) = mixed();
    let ops = edit::diff(&base, &e);
    let sheet = confirm::write_sheet(&base, &e, Some(3));
    assert_eq!(sheet.rows().count(), ops.len(), "{ops:?}");
    let profiles: Vec<u32> = sheet.groups.iter().filter_map(|g| g.profile).collect();
    assert_eq!(profiles, edit::written_profiles(&ops));
    for g in &sheet.groups {
        let n = ops.iter().filter(|o| Some(o.profile()) == g.profile).count();
        assert_eq!(g.rows.len(), n, "profile {:?}", g.profile);
    }
    // Every kind of write has a row of its own kind.
    let kinds = [
        ("Brzina javljanja: iz 1000 Hz u 500 Hz", true),
        ("Razina 4: iz 6400 DPI u 7000 DPI. 6400 se poslije ne može vratiti.", true),
        ("G6: iz ", true),
        ("Crtice, efekt: iz Izmjena boja u Disanje", true),
        ("Logo: iz #FFDC00 u #E01B24", true),
        ("Razina 2: iz uključeno u isključeno. 2950 se poslije ne može vratiti.", true),
        ("Razina 5: iz isključeno u uključeno", true),
        ("Zadana razina: iz razina 1 (1050 DPI) u razina 3 (4750 DPI)", true),
    ];
    let s = sheet.sentences();
    for (k, _) in kinds {
        assert!(s.iter().any(|x| x.starts_with(k)), "missing {k}: {s:#?}");
    }
    // Every sentence is distinct (screen readers can tell rows apart).
    let mut u = s.clone();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), s.len(), "{s:#?}");
    // Restore: the rows are exactly what is written back.
    let (ops, _) = edit::restore_plan(&e, &base);
    assert_eq!(confirm::mouse_restore_sheet(&e, &base).rows().count(), ops.len());
}

/// Point 2: how each value is shown.
#[test]
fn values_are_numbers_circles_and_icons() {
    let (base, e) = mixed();
    let sheet = confirm::write_sheet(&base, &e, Some(3));
    let row = |start: &str| sheet.rows().find(|r| r.sentence.starts_with(start)).unwrap_or_else(|| panic!("{start}")).clone();
    let dpi = row("Razina 4: iz 6400");
    assert_eq!((dpi.old, dpi.new), (Val::Num("6400".into()), Val::Num("7000".into())));
    assert_eq!(dpi.icon, "gauge");
    let rate = row("Brzina javljanja");
    assert_eq!((rate.old, rate.new, rate.icon), (Val::Num("1000".into()), Val::Num("500".into()), "bolt"));
    let colour = row("Logo: iz #FFDC00");
    assert_eq!(colour.new, Val::Look(Look::Color((224, 27, 36))));
    assert_eq!((colour.old_tip.as_str(), colour.new_tip.as_str(), colour.icon), ("#FFDC00", "#E01B24", "logo"));
    assert_eq!(colour.name, "Logo");
    let effect = row("Crtice, efekt");
    assert_eq!((effect.old, effect.new, effect.icon), (Val::Icon("cyc"), Val::Icon("wave"), "crtice"));
    let bright = row("Logo, svjetlina");
    assert_eq!(bright.new, Val::Text("50%".into()));
    let off = row("Razina 2: iz uključeno");
    assert_eq!((off.old, off.new), (Val::Icon("check"), Val::Icon("off")));
    let g6 = row("G6:");
    assert_eq!(g6.new, Val::Icon("next"));
    let g4 = row("G4:");
    assert_eq!(g4.new, Val::Text("A".into()), "a key without an icon is short text");
    let time = row("Logo, trajanje");
    assert_eq!(time.new, Val::Text("2,5 s".into()));
}

/// Point 3: the orange texts.
#[test]
fn warnings_are_text() {
    let (base, e) = mixed();
    let sheet = confirm::write_sheet(&base, &e, Some(3));
    // 4i point 12: the profile in use is written too, so the warning says when the others are felt.
    assert_eq!(sheet.warning.as_deref(), Some("Miš koristi profil 4. Promjene u profilima 1 i 2 osjetit ćeš kad ih uključiš."));
    let warns: Vec<String> = sheet.rows().filter_map(|r| r.warn.clone()).collect();
    assert_eq!(warns, ["6400 se poslije ne može vratiti.", "2950 se poslije ne može vratiti."]);
    let mut one = base.clone();
    one.profiles[0].resolutions[3].dpi = Dpi::Single(7000);
    let s = confirm::write_sheet(&base, &one, Some(3));
    assert_eq!(s.warning.as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profil 1."));
    let mut same = base.clone();
    same.profiles[3].leds[0].color = (1, 2, 3);
    assert_eq!(confirm::write_sheet(&base, &same, Some(3)).warning, None, "the profile in use: no warning");
    // A listed value warns about nothing.
    let mut plain = base.clone();
    plain.profiles[1].resolutions[3].dpi = Dpi::Single(2500);
    assert!(confirm::write_sheet(&base, &plain, Some(1)).rows().all(|r| r.warn.is_none()));
}

/// Point 5: the same sheet for "Vrati prvu kopiju", mouse and headset.
#[test]
fn restore_sheets() {
    let copy = sample_g502();
    let mut now = copy.clone();
    now.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    now.profiles[1].leds[0].color = (255, 120, 0);
    let s = confirm::mouse_restore_sheet(&now, &copy);
    assert!(s.restoring && s.device == Device::Mouse && s.warning.is_none());
    assert_eq!(s.sentences(), ["Logo: iz #FF7800 u #00DCFF"]);
    assert_eq!(s.notes.len(), 1);
    assert!(s.notes[0].contains("2950") && s.notes[0].contains("Ostaje 3000"));
    assert!(matches!(edit::restore_plan(&now, &copy).0[..], [WriteOp::LedColor { .. }]));

    let mut f = FakeG733::new();
    f.eq = [-4, -3, -2, -1, 0, 2, 4, 5, 4, 2];
    let cur = g733::read_state(&mut Hidpp::new(f)).unwrap();
    let mut saved = cur.clone();
    saved.sidetone = Some(cur.sidetone.unwrap() + 10);
    saved.auto_off = Some(if cur.auto_off == Some(0) { 30 } else { 0 });
    if let Some(eq) = saved.eq.as_mut() {
        eq[0] += 2;
    }
    let s = confirm::headset_restore_sheet(&cur, &saved);
    assert!(s.restoring && s.device == Device::Headset);
    assert_eq!(s.device.icon(), "head");
    let names: Vec<&str> = s.rows().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Ekvilizator", "Vlastiti glas", "Gašenje"]);
    assert_eq!(confirm::headset_restore_sheet(&cur, &cur).rows().count(), 0);
}
