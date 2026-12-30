//! Step 4i tests without GTK: the confirmation's texts (points 8 and 12) and the headset's
//! restore list (point 14). The window checks are in src/ui_tests.rs.

use lhub::art;
use lhub::art::Look;
use lhub::confirm::{self, Val};
use lhub::edit;
use lhub::fake::sample_g502;
use lhub::fake_g733::FakeG733;
use lhub::g733::{self, EFFECT_BREATHE, EFFECT_STATIC};
use lhub::hidpp::Hidpp;
use lhub::labels;
use lhub::mouse::{MacroEvent, Mapping};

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

/// Point 8: a shortcut is "Ctrl+Shift+T" in the confirmation; a real macro stays as it was.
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

/// Point 12: writing also into the profile in use says when the others are felt.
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

/// Point 14: the equalizer as a chart (numbers in the tooltip), effects as icons, and every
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
