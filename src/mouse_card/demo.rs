//! `--demo-mis` and `--demo-potvrda`: the fake mouse for screenshots. Nothing here can write.

use std::cell::RefCell;
use std::rc::Rc;

use lhub::confirm;
use lhub::edit;
use lhub::levels;
use lhub::mouse::{self, Dpi, LedMode, Mapping, MouseStatus};
use lhub::onboard::Live;

use crate::confirm_view;
use crate::Ui;

use super::live::LiveState;
use super::write::on_apply;
use super::{profile_mut, render_mouse};

/// The fake G502 from the tests, for `--demo-mis` screenshots. Profil 5 gets two zone colours
/// (as in izgled/mis.png) so the two-colour circle can be seen.
pub fn demo_mouse() -> MouseStatus {
    let mut m = lhub::fake::sample_g502();
    if let Some(l) = m.profiles.get_mut(4).and_then(|p| p.leds.get_mut(1)) {
        l.color = (237, 51, 59);
    }
    MouseStatus::Ready(m)
}

/// Demo: the mouse uses profile 4, level 2 (as the person's mouse on 2026-12-29).
pub fn demo_live() -> LiveState {
    LiveState::Known(Live { profile: 3, level: 1 })
}

/// Demo: `LHUB_DEMO_ISTI=1` shows the profile the mouse uses, otherwise Profil 3.
pub fn demo_shown_profile() -> u32 {
    if std::env::var_os("LHUB_DEMO_ISTI").is_some() {
        3
    } else {
        2
    }
}

thread_local! {
    /// `--demo-potvrda <vrsta>`: boje, mijesano, dva, vrati (empty = the old sample).
    static DEMO_KIND: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn set_demo_kind(kind: &str) {
    DEMO_KIND.with(|k| *k.borrow_mut() = kind.to_string());
}

/// `--demo-potvrda`: a sample change on the fake mouse (Profil 2, razina 4: 2400 → 2500,
/// and default), then the confirmation. Nothing can be written in demo mode.
pub fn demo_confirmation(ui: &Rc<Ui>) {
    let kind = DEMO_KIND.with(|k| k.borrow().clone());
    let special = mouse::SPECIAL_BASE + 13;
    let mut shown = 1;
    let base = ui.base.borrow().clone();
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        match kind.as_str() {
            // izgled/potvrda.png, left: Profil 4, Logo and Crtice from yellow to red.
            "boje" => {
                shown = 3;
                *ui.live.borrow_mut() = LiveState::Known(Live { profile: 3, level: 1 });
                if let Some(p) = profile_mut(m, 3) {
                    p.leds[0].color = (224, 27, 36);
                    p.leds[1].color = (192, 28, 40);
                }
            }
            // Right: Profil 1 while the mouse uses profile 4; 6400 → 7000 (cannot come back), G6.
            "mijesano" => {
                shown = 0;
                if let Some(p) = profile_mut(m, 0) {
                    p.resolutions[3].dpi = Dpi::Single(7000);
                    p.buttons[5].mapping = Mapping::Special(special);
                    p.report_rate = Some(500);
                    edit::set_led_mode(&mut p.leds[1], LedMode::Breathing);
                    p.leds[1].color = (97, 214, 255);
                    p.leds[0].brightness = 128;
                    let _ = levels::set_enabled(p, 1, false);
                }
            }
            // Two profiles and many changes (the list scrolls, the buttons stay).
            "dva" => {
                shown = 1;
                if let Some(p) = profile_mut(m, 1) {
                    p.resolutions[0].dpi = Dpi::Single(450);
                    p.resolutions[1].dpi = Dpi::Single(1000);
                    p.resolutions[3].dpi = Dpi::Single(3000);
                    p.leds[0].color = (255, 120, 0);
                    p.leds[1].color = (255, 120, 0);
                    p.report_rate = Some(500);
                    p.buttons[3].mapping = Mapping::Key(30);
                    p.buttons[6].mapping = Mapping::Button(3);
                }
                if let Some(p) = profile_mut(m, 4) {
                    p.leds[0].color = (0, 200, 120);
                    p.buttons[7].mapping = Mapping::None;
                    p.buttons[8].mapping = Mapping::Special(special);
                }
            }
            _ => {
                if let Some(p) = profile_mut(m, 1) {
                    if let Some(r) = p.resolutions.iter_mut().find(|r| r.index == 3) {
                        r.dpi = Dpi::Single(2500);
                    }
                    let _ = levels::make_default(p, 3);
                }
            }
        }
    }
    ui.shown_profile.set(Some(shown));
    ui.open_level.set(Some(3));
    render_mouse(ui);
    if kind == "vrati" {
        // "Vrati prvu kopiju" with a sample copy: the mouse now has 3000 where the copy has 2950.
        let Some(copy) = base else { return };
        let mut now = copy.clone();
        now.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
        now.profiles[1].report_rate = Some(500);
        now.profiles[1].leds[0].color = (255, 120, 0);
        now.profiles[4].buttons[5].mapping = Mapping::Key(30);
        let sheet = confirm::mouse_restore_sheet(&now, &copy, ui.live.borrow().live().map(|l| l.profile));
        let u = ui.clone();
        confirm_view::show(&ui.window, &sheet, move || u.mouse_toast.show("Demo način: ništa se ne vraća."));
        return;
    }
    on_apply(ui);
}
