//! What the confirmation window lists, without GTK: rows, values, warnings and both restore
//! sheets. The window itself is checked in src/ui_tests.rs.

use lhub::art::{self, Look};
use lhub::confirm::{self, Device, Val};
use lhub::edit::{self, WriteOp};
use lhub::fake::sample_g502;
use lhub::fake_g733::FakeG733;
use lhub::g733::{self, EFFECT_BREATHE, EFFECT_STATIC};
use lhub::hidpp::Hidpp;
use lhub::labels;
use lhub::levels;
use lhub::mouse::{Dpi, LedMode, MacroEvent, Mapping, Mouse};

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

/// Nothing that is written is missing from the list; one row per write, grouped by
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
        ("Razina 4: iz 6400 DPI u 7000 DPI. Nema povratka na 6400", true),
        ("G6: iz ", true),
        ("Crtice, efekt: iz Izmjena boja u Disanje", true),
        ("Logo: iz #FFDC00 u #E01B24", true),
        ("Razina 2: iz uključeno u isključeno. Nema povratka na 2950", true),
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
    assert_eq!(confirm::mouse_restore_sheet(&e, &base, Some(3)).rows().count(), ops.len());
}

/// How each value is shown.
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

/// The orange texts.
#[test]
fn warnings_are_text() {
    let (base, e) = mixed();
    let sheet = confirm::write_sheet(&base, &e, Some(3));
    // The profile in use is written too, so the warning says when the others are felt.
    assert_eq!(sheet.warning.as_deref(), Some("Miš koristi profil 4. Promjene u profilima 1 i 2 osjetit ćeš kad ih uključiš."));
    let warns: Vec<String> = sheet.rows().filter_map(|r| r.warn.clone()).collect();
    assert_eq!(warns, ["Nema povratka na 6400", "Nema povratka na 2950"]);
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

/// The same sheet for "Vrati prvu kopiju", mouse and headset.
#[test]
fn restore_sheets() {
    let copy = sample_g502();
    let mut now = copy.clone();
    now.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    now.profiles[1].leds[0].color = (255, 120, 0);
    let s = confirm::mouse_restore_sheet(&now, &copy, Some(3));
    assert!(s.restoring && s.device == Device::Mouse && s.warning.is_none());
    assert_eq!(s.sentences(), ["Logo: iz #FF7800 u #00DCFF"]);
    assert_eq!(s.notes.len(), 1);
    assert!(s.notes[0].contains("2950") && s.notes[0].contains("ostaje 3000"));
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

const CTRL: u32 = 29;
const SHIFT: u32 = 42;
const KEY_T: u32 = 20;

fn ctrl_shift_t() -> Mapping {
    Mapping::Macro(vec![
        MacroEvent::Press(CTRL),
        MacroEvent::Press(SHIFT),
        MacroEvent::Press(KEY_T),
        MacroEvent::Release(KEY_T),
        MacroEvent::Release(SHIFT),
        MacroEvent::Release(CTRL),
    ])
}

/// A shortcut is "Ctrl+Shift+T" in the confirmation; a real macro stays as it was.
#[test]
fn shortcut_is_named_as_a_shortcut() {
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[1].buttons[3].mapping = ctrl_shift_t();
    let sheet = confirm::write_sheet(&base, &e, Some(1));
    let row = sheet.rows().next().unwrap();
    assert_eq!(row.new, Val::Text("Ctrl+Shift+T".into()));
    assert_eq!(row.new_tip, "Ctrl+Shift+T");
    assert!(row.sentence.ends_with("u Ctrl+Shift+T"), "{}", row.sentence);
    assert!(!row.sentence.contains("Makro"), "{}", row.sentence);
    // A real macro (not one shortcut) keeps its macro text.
    let real = Mapping::Macro(vec![MacroEvent::Press(30), MacroEvent::Release(30), MacroEvent::Press(48), MacroEvent::Release(48)]);
    assert_eq!(confirm::action_text(&real), labels::mapping_text(&real));
    assert!(confirm::action_text(&real).starts_with("Makro"), "{}", confirm::action_text(&real));
    // On a tile it breaks only after "+", and long parts get smaller letters.
    assert_eq!(art::break_after_plus("Ctrl+Shift+T"), "Ctrl+\u{200B}Shift+\u{200B}T");
    assert_eq!(art::tile_text_size("Ctrl+Shift+T"), "");
    assert_eq!(art::tile_text_size("PrintScreen"), "small");
    assert_eq!(art::tile_text_size("Ctrl+KbdIllumToggle"), "tiny");
}

/// Writing also into the profile in use says when the others are felt.
#[test]
fn several_profiles_with_the_one_in_use() {
    assert_eq!(
        labels::write_target_note(&[1, 3], Some(3)).as_deref(),
        Some("Miš koristi profil 4. Promjene u profilu 2 osjetit ćeš kad ga uključiš.")
    );
    assert_eq!(
        labels::write_target_note(&[3, 1, 4], Some(3)).as_deref(),
        Some("Miš koristi profil 4. Promjene u profilima 2 i 5 osjetit ćeš kad ih uključiš.")
    );
    // Not into the profile in use: as before.
    assert_eq!(labels::write_target_note(&[0], Some(3)).as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profil 1."));
    assert_eq!(labels::write_target_note(&[3], Some(3)), None);
    // And so in the confirmation.
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[1].report_rate = Some(500);
    e.profiles[3].report_rate = Some(500);
    let s = confirm::write_sheet(&base, &e, Some(3));
    assert_eq!(s.warning.as_deref(), Some("Miš koristi profil 4. Promjene u profilu 2 osjetit ćeš kad ga uključiš."));
    assert!(!s.warning.unwrap().contains("profile 2 i 4"));
    let _ = edit::diff(&base, &e);
}

fn headset() -> g733::G733State {
    let mut f = FakeG733::new();
    f.eq = [7, 6, 4, 2, 0, 0, 0, 0, 0, 0];
    g733::read_state(&mut Hidpp::new(f)).unwrap()
}

/// The equalizer as a chart (numbers in the tooltip), effects as icons, and every
/// other part of the lighting that is sent and differs.
#[test]
fn headset_restore_shows_chart_icons_and_the_rest() {
    let now = headset();
    let mut copy = now.clone();
    copy.eq = Some(vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    // Zone 1: static → breathing, another colour, brightness and speed.
    let (z0, l0) = copy.lights[0].clone();
    let breathe = g733::build_light(EFFECT_BREATHE, (224, 27, 36), 60, 3000);
    copy.lights[0] = (z0, breathe.clone());
    let s = confirm::headset_restore_sheet(&now, &copy);
    let eq = s.rows().find(|r| r.name == "Ekvilizator").expect("eq row");
    assert_eq!(eq.old, Val::Eq(vec![7, 6, 4, 2, 0, 0, 0, 0, 0, 0]));
    assert_eq!(eq.new, Val::Eq(vec![0; 10]));
    assert_eq!(eq.old_tip, "+7 +6 +4 +2 0 0 0 0 0 0", "numbers in the tooltip");
    let zone = now.zone(z0).map(g733::zone_name).unwrap();
    assert_eq!(zone, "Donje ledice");
    // The headset has no lit logo: no row carries the logo icon.
    assert!(s.rows().all(|r| r.icon != "logo"));
    let rows: Vec<_> = s.rows().filter(|r| r.name.starts_with(&zone)).cloned().collect();
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    let effect = rows.iter().find(|r| r.name.ends_with("efekt")).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(effect.old, Val::Icon(confirm::effect_icon(l0.effect)));
    assert_eq!(effect.new, Val::Icon("wave"));
    assert!(matches!(effect.old, Val::Icon(_)), "no 'Stalno' as text");
    let colour = rows.iter().find(|r| r.name == zone).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(colour.new, Val::Look(Look::Color((224, 27, 36))));
    assert_eq!(colour.new_tip, "#E01B24");
    let bright = rows.iter().find(|r| r.name.ends_with("svjetlina")).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(bright.new, Val::Text("60%".into()));
    let speed = rows.iter().find(|r| r.name.ends_with("brzina")).unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(speed.new, Val::Text("3,0 s".into()));
    // Nothing in the list is text like "Stalno" or "Disanje".
    for r in s.rows() {
        for v in [&r.old, &r.new] {
            if let Val::Text(t) = v {
                assert!(!["Stalno", "Disanje", "Izmjena boja", "Isključeno"].contains(&t.as_str()), "{}: {t}", r.name);
            }
        }
    }
    // Only the effect differs (same colour): one row with icons.
    let mut copy = now.clone();
    let l = copy.lights[0].1.clone();
    assert_eq!(l.effect, EFFECT_STATIC, "sample starts static");
    copy.lights[0].1 = g733::build_light(EFFECT_BREATHE, l.color(), 100, 4000);
    let s = confirm::headset_restore_sheet(&now, &copy);
    assert!(s.rows().any(|r| r.new == Val::Icon("wave")));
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

/// The corner mark: the profile the mouse uses, "other" when anything goes elsewhere or it is
/// not known; also when restoring.
#[test]
fn sheet_says_which_profile_the_mouse_uses() {
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[0].report_rate = Some(500);
    let used = |u| confirm::write_sheet(&base, &e, u).used.expect("mouse sheet");
    let other = used(Some(3));
    assert!(other.other);
    assert_eq!(other.profile.map(|p| p.0), Some(3));
    assert!(!used(Some(0)).other, "writing the profile in use");
    let unknown = used(None);
    assert!(unknown.other && unknown.profile.is_none(), "not known is never shown as fine");
    let back = confirm::mouse_restore_sheet(&e, &base, Some(3));
    assert!(back.used.is_some_and(|u| u.other && u.profile.map(|p| p.0) == Some(3)));
}

/// Tiles carry a short tag and keep the full name for the tooltip.
#[test]
fn tiles_have_short_tags_and_full_names() {
    let base = sample_g502();
    let mut e = base.clone();
    e.profiles[1].resolutions[3].dpi = Dpi::Single(2500);
    let _ = lhub::levels::make_default(&mut e.profiles[1], 3);
    e.profiles[1].buttons[5].mapping = Mapping::Special((1 << 30) + 13);
    let sheet = confirm::write_sheet(&base, &e, Some(3));
    let mut got: Vec<(&str, &str, &str)> = sheet.rows().map(|r| (r.icon, r.tag.as_str(), r.name.as_str())).collect();
    got.sort();
    assert_eq!(got, [("", "G6", "G6"), ("gauge", "R4", "Razina 4"), ("star", "", "Zadana razina")]);
}
