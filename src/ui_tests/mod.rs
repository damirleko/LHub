//! Window tests: focus and position kept over rebuilds, the profile and level the mouse uses,
//! the layout at different window sizes, the confirmation, the headset checks and the clean
//! microphone. They build the real window, with the fake mouse and the fake G733, so nothing is
//! read from or written to a device. GTK allows only one thread, so everything runs in one test;
//! tools/testovi.sh shares the checks out over several processes. Without a display they are skipped.

mod confirm;
mod headset;
mod mic;
mod mouse;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib};

use lhub::fake::sample_g502;
use lhub::fake_g733::FakeG733;
use lhub::g733::{self, ReadError};
use lhub::headset::{Battery, Headset, HeadsetStatus};
use lhub::hidpp::Hidpp;
use lhub::mouse::{Dpi, LedMode, Mapping, MouseStatus};
use lhub::onboard::Live;
use lhub::{edit, labels};

use crate::mouse_card::LiveState;
use crate::{build_ui, confirm_view, headset_card, mouse_card, view, Ui};

use confirm::*;
use headset::*;
use mic::*;
use mouse::*;

pub(crate) use mic::{fake_listen, fake_mic};

fn spin() {
    let ctx = glib::MainContext::default();
    for _ in 0..200 {
        if !ctx.iteration(false) {
            break;
        }
    }
}

/// Name of the control that has the focus — only if it is still part of the page (a removed
/// control does not count).
fn focused_key(ui: &Rc<Ui>) -> Option<String> {
    let mut w = gtk::prelude::GtkWindowExt::focus(&ui.window);
    if let Some(x) = &w {
        if !(x.is_ancestor(&ui.hs_page) || x.is_ancestor(&ui.mouse_page)) {
            return None;
        }
    }
    while let Some(x) = w {
        let n = x.widget_name();
        if n.starts_with(view::KEY_PREFIX) {
            return Some(n.to_string());
        }
        w = x.parent();
    }
    None
}

fn new_ui(tab: &str) -> Rc<Ui> {
    let window = adw::ApplicationWindow::builder().default_width(1337).default_height(1070).build();
    build_ui(window, tab, true, false)
}

fn fake_state() -> g733::G733State {
    let mut f = FakeG733::new();
    f.eq = [-4, -3, -2, -1, 0, 2, 4, 5, 4, 2];
    g733::read_state(&mut Hidpp::new(f)).expect("fake G733 reads")
}

/// Lets GTK lay out and draw for `ms` milliseconds. Only where time itself is the point
/// (something must still not have happened after it); otherwise wait for what should happen.
fn settle(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        spin();
        std::thread::sleep(Duration::from_millis(10));
    }
    spin();
}

/// Longest wait for something that should happen (far longer than any of them takes).
const PATIENCE: Duration = Duration::from_secs(5);
/// How long, and for how many drawn frames, nothing may move before the layout counts as done.
const QUIET: Duration = Duration::from_millis(100);
const QUIET_FRAMES: u32 = 5;

/// Runs the main loop until `done` is true. When that does not happen in time it says so and
/// returns false; the assertion that follows then fails.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + PATIENCE;
    loop {
        spin();
        if done() {
            return true;
        }
        if Instant::now() >= end {
            eprintln!("waited {PATIENCE:?} in vain for {what}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `wait_for` where no assertion of its own follows.
fn wait_until(what: &str, done: impl FnMut() -> bool) {
    assert!(wait_for(what, done), "waited {PATIENCE:?} in vain for {what}");
}

/// Where everything in the window is (also during a dialog's or a list's opening animation).
fn picture(root: &gtk::Widget) -> Vec<f64> {
    let all = widgets(root);
    let mut out = Vec::new();
    for w in all.iter().filter(|w| w.is_mapped()) {
        if let Some(b) = w.parent().and_then(|p| w.compute_bounds(&p)) {
            out.extend([b.x(), b.y(), b.width(), b.height()].map(f64::from));
        }
        // A scroll bar fades out a second after it showed, which moves nothing.
        if !w.is::<gtk::Scrollbar>() {
            out.push(w.opacity());
        }
        if let Some(s) = w.downcast_ref::<gtk::ScrolledWindow>() {
            out.extend([s.vadjustment().value(), s.vadjustment().upper(), s.hadjustment().upper()]);
        }
    }
    out
}

/// Waits until the window has drawn several frames in a row with nothing in it moving, so what
/// was asked for (also from an idle callback after the layout) has been laid out.
fn settle_layout(window: &impl IsA<gtk::Window>) {
    let window = window.upcast_ref::<gtk::Window>();
    let frames = Rc::new(Cell::new(0u32));
    let f = frames.clone();
    let tick = window.add_tick_callback(move |w, _| {
        f.set(f.get() + 1);
        w.queue_draw();
        glib::ControlFlow::Continue
    });
    let (mut seen, mut same, mut since) = (0, 0, Instant::now());
    let mut last = Vec::new();
    wait_until("the layout to come to rest", || {
        if frames.get() != seen {
            seen = frames.get();
            let now = picture(window.upcast_ref());
            if now == last {
                same += 1;
            } else {
                (last, same, since) = (now, 0, Instant::now());
            }
        }
        same >= QUIET_FRAMES && since.elapsed() >= QUIET
    });
    tick.remove();
}

/// Closes the window and waits until it is gone (one with a write to finish only hides first).
fn close_window(window: &impl IsA<gtk::Window>) {
    window.close();
    let w = window.upcast_ref::<gtk::Window>().upcast_ref::<gtk::Widget>().clone();
    wait_for("the window to be gone", || !gtk::Window::list_toplevels().contains(&w));
}

/// Waits until the running read or write of the headset has ended.
fn headset_done(ui: &Rc<Ui>) {
    wait_for("the headset to be done", || !ui.headset_busy.get());
}

fn named(ui: &Rc<Ui>, key: &str) -> gtk::Widget {
    view::find_named(ui.hs_page.upcast_ref(), key).unwrap_or_else(|| panic!("{key} exists"))
}

fn tip(w: &gtk::Widget) -> String {
    w.tooltip_text().map(|t| t.to_string()).unwrap_or_default()
}

fn mouse_named(ui: &Rc<Ui>, key: &str) -> gtk::Widget {
    view::find_named(ui.mouse_page.upcast_ref(), key).unwrap_or_else(|| panic!("{key} exists"))
}

/// The Miš tab with the fake G502 and what "the mouse itself" reports.
fn mouse_ui_with(window: adw::ApplicationWindow, live: LiveState, shown: Option<u32>) -> Rc<Ui> {
    let ui = build_ui(window, "mis", true, false);
    *ui.live.borrow_mut() = live;
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), false);
    if shown.is_some() {
        ui.shown_profile.set(shown);
    }
    mouse_card::render_mouse(&ui);
    spin();
    ui
}

fn mouse_ui(live: LiveState, shown: Option<u32>) -> Rc<Ui> {
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(1070).build();
    mouse_ui_with(window, live, shown)
}

/// `mouse_ui_with` in a shown window of exactly this size, after its layout has come to rest.
fn shown_mouse_ui(w: i32, h: i32, live: LiveState, shown: Option<u32>) -> (adw::ApplicationWindow, Rc<Ui>) {
    let window = sized_window(w, h);
    let ui = mouse_ui_with(window.clone(), live, shown);
    window.present();
    settle_layout(&window);
    (window, ui)
}

fn label_text(w: &gtk::Widget) -> String {
    w.downcast_ref::<gtk::Label>().map(|l| l.text().to_string()).unwrap_or_default()
}

fn page_text(w: &gtk::Widget) -> String {
    let mut t = label_text(w);
    let mut c = w.first_child();
    while let Some(x) = c {
        if x.get_visible() {
            t.push('\n');
            t.push_str(&page_text(&x));
        }
        c = x.next_sibling();
    }
    t
}

/// The window checks by name, so tools/testovi.sh can share them out and see that each one ran.
macro_rules! checks {
    ($($name:ident($($arg:expr),*);)*) => {
        &[$((concat!(stringify!($name), "(", stringify!($($arg),*), ")"), || $name($($arg),*))),*]
    };
}

const CHECKS: &[(&str, fn())] = checks! {
    headset_keeps_focus_and_position();
    success_line_goes_when_headset_is_off();
    key_action_does_not_move_the_layout();
    success_clears_old_error();
    toast_wraps_without_cutting();
    // These open real (small, unfocused) windows for a moment, to get a real layout.
    headset_stays_put_in_low_window(440, 700);
    headset_stays_put_in_low_window(920, 700);
    dropdown_check_follows_choice();
    // The profile and level the mouse really uses.
    g_key_moves_only_the_marks();
    shows_profile_4_when_ratbagd_says_2();
    colour_in_another_profile_names_both();
    unknown_live_marks_nothing();
    dpi_controls_change_in_place();
    dpi_value_stays_put_and_lists_open_on_the_value(1265);
    dpi_value_stays_put_and_lists_open_on_the_value(440);
    // Circles, DPI scale, buttons, window sizes.
    profile_circles_mark_edited_and_used();
    dpi_scale_offers_only_mouse_values();
    apply_and_discard_only_with_changes();
    save_only_after_light_change();
    headset_off_is_grey_and_disabled();
    headset_off_greys_the_equalizer();
    layout_follows_window_size();
    icons_are_named();
    // DPI values that cannot be restored.
    special_value_is_locked_until_unlocked();
    // The confirmation.
    confirm_window_follows_the_picture(1265, 860);
    confirm_window_follows_the_picture(400, 860);
    confirm_shows_warnings();
    confirm_tiles_in_a_row(1265, 4, 2);
    confirm_tiles_in_a_row(1265, 7, 3);
    confirm_tiles_in_a_row(400, 7, 2);
    unknown_profile_is_said();
    restore_uses_the_same_window();
    long_list_scrolls_buttons_stay(1265, 600);
    long_list_scrolls_buttons_stay(400, 700);
    long_list_scrolls_buttons_stay(1265, 500);
    long_shortcuts_stay_inside(1265, 1000);
    long_shortcuts_stay_inside(400, 860);
    icon_beside_a_long_shortcut_keeps_its_box();
    two_middling_texts_stay_inside();
    wide_values_take_two_columns();
    top_circle_follows_a_resize();
    // Holes, headset checks, nothing moving.
    holes_stay_closed();
    headset_check_sees_off_and_on();
    headset_check_leaves_a_held_slider();
    headset_check_loses_no_request();
    headset_off_keeps_the_last_values();
    second_start_shows_the_open_window();
    second_start_opens_the_asked_tab();
    unwritten_values_are_said_and_stop_writing();
    profile_warning_moves_nothing();
    apply_buttons_keep_their_place();
    picked_zone_opens_the_colour_picker();
    confirm_follows_window_size();
    scrollbar_stays_off_the_buttons(1265, 620);
    scrollbar_stays_off_the_buttons(400, 700);
    // Čisti mikrofon.
    clean_mic_switches_once();
    clean_mic_slider();
    clean_mic_failure_shows_the_truth();
    clean_mic_works_with_the_headset_off();
    clean_mic_without_the_package();
    clean_mic_slider_keeps_focus_while_writing();
    clean_mic_slider_held_over_a_read();
    clean_mic_locked_while_held_lets_go();
    clean_mic_switch_during_a_read();
    clean_mic_switching_keeps_focus_off_sliders();
    clean_mic_is_checked_while_the_page_is_open();
    clean_mic_broken_can_be_switched_off();
    clean_mic_says_what_is_wrong_with_the_sound();
    arrow_then_tab_still_sends();
    other_headset_sliders_keep_focus_while_writing();
    my_eq_that_cannot_be_saved_is_said();
    // The light on the microphone.
    mic_light_shows_muted_live_and_nothing(1265, 1000);
    mic_light_shows_muted_live_and_nothing(1265, 600);
    mic_is_heard_only_while_the_page_is_seen();
};

/// `LHUB_TEST_PART=2/4`: only the second quarter of the checks (counted from 1); without it, all.
fn asked_part() -> (usize, usize) {
    let Ok(asked) = std::env::var("LHUB_TEST_PART") else { return (0, 1) };
    let part = asked.split_once('/').and_then(|(i, n)| Some((i.parse::<usize>().ok()?, n.parse::<usize>().ok()?)));
    match part {
        Some((i, n)) if (1..=n).contains(&i) => (i - 1, n),
        _ => panic!("LHUB_TEST_PART must look like 2/4, not {asked}"),
    }
}

#[test]
fn window_checks() {
    if gtk::init().is_err() || adw::init().is_err() || gdk::Display::default().is_none() {
        // Set by tools/testovi.sh: there a skipped check must not look like a passed one.
        assert!(std::env::var_os("LHUB_TEST_NEEDS_DISPLAY").is_none(), "no display for the window checks");
        eprintln!("Nema zaslona — provjere prozora preskočene.");
        return;
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("../style.css"));
    gtk::style_context_add_provider_for_display(&gdk::Display::default().unwrap(), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let (part, parts) = asked_part();
    for (i, (name, check)) in CHECKS.iter().enumerate() {
        if i % parts == part {
            let start = Instant::now();
            check();
            // Read by tools/testovi.sh, which counts that every check ran once.
            println!("check {}/{} {name} {} ms", i + 1, CHECKS.len(), start.elapsed().as_millis());
        }
    }
}

/// `w` and everything inside it.
fn widgets(w: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut all = vec![w.clone()];
    let mut c = w.first_child();
    while let Some(x) = c {
        all.extend(widgets(&x));
        c = x.next_sibling();
    }
    all
}

fn dialog_named(d: &adw::Dialog, key: &str) -> Option<gtk::Widget> {
    view::find_named(d.upcast_ref(), key)
}

/// The number drawn in the small profile circle inside `w`.
fn badge(w: &gtk::Widget) -> String {
    let v = widgets(w);
    v.iter().find_map(|x| x.widget_name().strip_prefix("badge-").map(str::to_string)).unwrap_or_default()
}

fn has_icon(w: &gtk::Widget, name: &str) -> bool {
    let v = widgets(w);
    v.iter().any(|x| x.widget_name() == format!("icon-{name}"))
}

fn close_last() {
    if let Some((d, _)) = confirm_view::last() {
        d.force_close();
        wait_for("the dialog to be closed", || !d.is_mapped());
    }
}

fn sized_window(w: i32, h: i32) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder().default_width(w).default_height(h).resizable(false).build();
    window.set_focus_visible(false);
    window
}

fn headset_window() -> (adw::ApplicationWindow, Rc<Ui>) {
    let window = sized_window(1265, 1000);
    let ui = build_ui(window.clone(), "slusalice", true, false);
    *ui.g733.borrow_mut() = Some(Ok(fake_state()));
    headset_card::render(&ui);
    window.present();
    settle_layout(&window);
    (window, ui)
}

fn with_battery(percent: u8) -> HeadsetStatus {
    HeadsetStatus::Ready(Headset { capabilities: vec![], battery: Battery::Level { percent, charging: false } })
}

fn read_off() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    (with_battery(50), Err(ReadError::Offline("ne odgovaraju".into())))
}

fn read_on() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    let mut s = fake_state();
    s.sidetone = Some(40);
    (with_battery(41), Ok(s))
}

/// Holes found on 2026-12-29 and closed since.
fn holes_stay_closed() {
    let mut failed = Vec::new();
    for (name, check) in [
        ("boja pa efekt", colour_then_effect_keeps_both as fn() -> Result<(), String>),
        ("vrijednost i natrag", back_to_the_old_value_is_sent),
        ("kraj zapisa i držani klizač", end_of_a_write_leaves_a_held_slider),
        ("poruka o prekinutom vraćanju", restore_error_stays_when_back_on),
        ("Isključeno pa Stalno", off_and_on_keeps_the_colour),
        ("izmjena za vrijeme zapisa", controls_wait_while_the_mouse_is_written),
        ("traka kad prvo čitanje ne uspije", warning_comes_when_the_first_live_read_failed),
        ("izmjene čekaju odspojen miš", changes_wait_for_an_unplugged_mouse),
        ("nova putanja uređaja", new_device_path_keeps_changes),
        ("vraćanje kad se ne može", restore_says_why_it_cannot),
        ("F5 uz potvrdu", reading_again_waits_for_an_open_dialog),
        ("G8 pa F5", g_key_then_f5_keeps_changes),
        ("spremanje rasvjete", save_stays_when_a_zone_failed),
        ("pojas ekvilizatora", one_band_keeps_the_curve_being_written),
        ("spremanje za vrijeme vraćanja", storing_during_a_restore_stores_the_copy),
        ("greška pa red", earlier_error_stays_behind_what_waited),
        ("skriven pa opet pokrenut", started_again_while_closing_stays_open),
        ("kotačić", wheel_does_not_move_headset_sliders),
        ("zatvaranje prozora", closing_waits_for_the_write),
        ("razina koja nije na mišu", level_not_on_the_mouse_cannot_be_used),
        ("ništa nije poslano", changes_stay_when_nothing_was_sent),
    ] {
        if let Err(e) = check() {
            failed.push(format!("{name}: {e}"));
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

fn check(ok: bool, why: impl Into<String>) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(why.into())
    }
}
