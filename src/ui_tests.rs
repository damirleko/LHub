//! Window tests: focus and position kept over rebuilds, the profile and level the mouse uses,
//! the layout at different window sizes, the confirmation, the headset checks and the clean
//! microphone. They build the real window, with the fake mouse and the fake G733, so nothing is
//! read from or written to a device. GTK allows only one thread, so everything runs in one test;
//! tools/testovi.sh shares the checks out over several processes. Without a display they are skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib};

use lhub::art::{self, Look};
use lhub::confirm;
use lhub::fake::{g502_supported_dpi, sample_g502, FakeRatbag};
use lhub::fake_g733::FakeG733;
use lhub::g733::{self, ReadError};
use lhub::headset::{Battery, Headset, HeadsetStatus};
use lhub::hidpp::Hidpp;
use lhub::edit;
use lhub::labels;
use lhub::mic::{self, MicStatus};
use lhub::mouse::{self, Dpi, LedMode, Mapping, MouseStatus};
use lhub::onboard::{HidppMouse, Live, LiveMouse};

use crate::headset_card::MicOp;
use crate::mouse_card::LiveState;

use crate::{build_ui, confirm_view, headset_card, mouse_card, view, Ui};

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

/// After a headset write the page is rebuilt; focus and scroll position stay.
fn headset_keeps_focus_and_position() {
    let ui = new_ui("slusalice");
    let state = fake_state();
    *ui.g733.borrow_mut() = Some(Ok(state.clone()));
    headset_card::render(&ui);
    spin();

    for key in ["k-eq-3", "k-sidetone", "k-hs-effect-1-0", "k-autooff-15"] {
        let w = view::find_named(ui.hs_page.upcast_ref(), key).unwrap_or_else(|| panic!("{key} exists"));
        w.grab_focus();
        assert_eq!(focused_key(&ui).as_deref(), Some(key), "focus could be set on {key}");
        let adj = ui.hs_scroll.vadjustment();
        adj.configure(250.0, 0.0, 3000.0, 1.0, 10.0, 500.0);

        // As after a write: new state read back, page rebuilt, an error message shown.
        *ui.g733.borrow_mut() = Some(Ok(state.clone()));
        headset_card::render(&ui);
        spin();
        assert_eq!(focused_key(&ui).as_deref(), Some(key), "focus stays on {key} after the rebuild");
        assert_eq!(adj.value(), 250.0, "scroll position stays ({key})");
    }
}

/// When the headset is switched off, the green "Zapisano" line goes away.
fn success_line_goes_when_headset_is_off() {
    let ui = new_ui("slusalice");
    ui.hs_toast.show("Zapisano i provjereno: slušalice javljaju isto.");
    assert!(ui.hs_toast.visible_text().is_some());
    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    assert_eq!(ui.hs_toast.visible_text(), None);
}

/// Giving a button a keyboard key tells how it is sent (now in the tile's tooltip) without
/// changing the size of the buttons part.
fn key_action_does_not_move_the_layout() {
    let ui = new_ui("mis");
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), true);
    ui.shown_profile.set(Some(0));
    for wide in [true, false] {
        ui.wide.set(wide);
        mouse_card::render_mouse(&ui);
        spin();
        let area = ui.mouse.buttons_area().expect("buttons part");
        let before = area.measure(gtk::Orientation::Vertical, 600);
        let tip = || tip(&mouse_named(&ui, "k-btn-6"));
        assert!(!tip().contains("kratki makro"), "Profil 1 has no keyboard key");

        if let Some(m) = ui.edited.borrow_mut().as_mut() {
            m.profiles[0].buttons[6].mapping = Mapping::Key(20);
        }
        let builds = mouse_card::builds();
        mouse_card::refresh(&ui);
        spin();
        let area = ui.mouse.buttons_area().unwrap();
        let after = area.measure(gtk::Orientation::Vertical, 600);
        assert!(tip().starts_with("Tipka G7: Tipkovnica: T"), "{}", tip());
        assert!(tip().contains("kratki makro"), "how a key is sent is said");
        assert_eq!(before, after, "the buttons part keeps its size (wide={wide})");
        assert_eq!(mouse_card::builds(), builds, "nothing rebuilt");

        // Back for the next round.
        if let Some(m) = ui.edited.borrow_mut().as_mut() {
            m.profiles[0].buttons[6].mapping = sample_g502().profiles[0].buttons[6].mapping.clone();
        }
    }
    ui.wide.set(true);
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
    let mut all = Vec::new();
    all_widgets(root, &mut all);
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

/// In a low window (real size, real layout), changing a colour, the sidetone
/// slider or auto power-off keeps the page where it was, and the controls are not rebuilt.
fn headset_stays_put_in_low_window(w: i32, h: i32) {
    // Not resizable: Hyprland then floats it at exactly this size (as for screenshots).
    let window = adw::ApplicationWindow::builder().default_width(w).default_height(h).resizable(false).build();
    window.set_focus_visible(false);
    let ui = build_ui(window.clone(), "slusalice", true, false);
    let base = g733::read_state(&mut Hidpp::new(FakeG733::new())).expect("fake G733 reads");
    *ui.g733.borrow_mut() = Some(Ok(base.clone()));
    headset_card::render(&ui);
    window.present();
    wait_for("the asked size", || (window.width(), window.height()) == (w, h));
    settle_layout(&window);
    assert_eq!((window.width(), window.height()), (w, h), "window has the asked size");

    let adj = ui.hs_scroll.vadjustment();
    let bottom = adj.upper() - adj.page_size();
    assert!(bottom > 30.0, "the page scrolls in {w}x{h} (upper {}, page {})", adj.upper(), adj.page_size());
    // All the way down: the last place that can jump (to the top or because the page shrinks).
    adj.set_value(bottom);
    settle_layout(&window);
    let pos = adj.value();
    assert!(pos > 30.0, "scrolled down ({pos})");
    let builds = headset_card::builds();
    let sidetone = named(&ui, "k-sidetone");

    let zone = base.lights[0].0;
    let green = (0x86, 0xD9, 0x93);
    let mut s = base.clone();
    type Edit = Box<dyn Fn(&mut g733::G733State)>;
    let steps: Vec<(&str, Edit)> = vec![
        (
            "boja",
            Box::new(move |s| {
                let l = s.lights.iter_mut().find(|(z, _)| *z == zone).unwrap();
                l.1 = l.1.with_effect(g733::EFFECT_STATIC).with_color(green);
            }),
        ),
        ("klizač", Box::new(|s| s.sidetone = Some(60))),
        ("gašenje", Box::new(|s| s.auto_off = Some(15))),
    ];
    for (what, change) in steps {
        change(&mut s);
        // As after a write: the state read back from the headset, then render.
        *ui.g733.borrow_mut() = Some(Ok(s.clone()));
        headset_card::render(&ui);
        // A jump or a rebuild would come with the layout (or an idle callback right after it),
        // so waiting for the layout to rest is long enough to see it.
        settle_layout(&window);
        assert_eq!(adj.value(), pos, "{w}x{h}: page stays where it was after „{what}”");
        assert_eq!(headset_card::builds(), builds, "{w}x{h}: „{what}” does not rebuild the page");
        assert!(named(&ui, "k-sidetone") == sidetone, "{w}x{h}: same slider after „{what}”");
    }
    // The controls show the new values.
    let st = sidetone.downcast_ref::<gtk::Scale>().unwrap();
    assert_eq!(st.value(), 60.0);
    assert!(named(&ui, "k-autooff-15").has_css_class("on"));
    assert!(!named(&ui, "k-autooff-30").has_css_class("on"));
    assert!(view::find_named(ui.hs_page.upcast_ref(), &format!("k-hs-picker-{zone}")).is_some());
    assert_eq!(headset_card::picker_color(zone), Some((0x86, 0xD9, 0x93)));
    close_window(&window);
}

/// A list has a checkmark right before the current choice, in the app font.
fn dropdown_check_follows_choice() {
    let window = gtk::Window::builder().default_width(420).default_height(200).resizable(false).build();
    window.add_css_class("moji");
    let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
    shell.add_css_class("shell");
    let items: Vec<String> = ["Lijevi klik", "Desni klik", "Srednji klik", "Natrag"].iter().map(|s| s.to_string()).collect();
    let d = view::dropdown(&items, 2, true);
    shell.append(&d);
    window.set_child(Some(&shell));
    window.present();
    settle_layout(&window);
    d.activate();
    let popover = view::find_popover(&d).expect("dropdown has a list");
    wait_for("the list to be shown", || popover.is_visible() && popover.opacity() == 1.0);
    settle_layout(&window);

    fn rows(w: &gtk::Widget, out: &mut Vec<(String, f64, String)>) {
        if w.css_name() == "row" {
            if let Some(b) = w.first_child() {
                if let (Some(img), Some(l)) = (b.first_child(), b.last_child().and_downcast::<gtk::Label>()) {
                    let font = l.pango_context().font_description().and_then(|f| f.family()).map(|f| f.to_string()).unwrap_or_default();
                    out.push((l.text().to_string(), img.opacity(), font));
                }
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            rows(&x, out);
            c = x.next_sibling();
        }
    }
    let mut r = Vec::new();
    rows(popover.upcast_ref(), &mut r);
    assert_eq!(r.len(), 4, "four rows in the list");
    let checked: Vec<&str> = r.iter().filter(|x| x.1 == 1.0).map(|x| x.0.as_str()).collect();
    assert_eq!(checked, ["Srednji klik"], "checkmark next to the current action");
    assert!(r.iter().all(|x| x.2.contains("MonaspiceNe")), "list in the app font: {r:?}");

    d.set_selected(0);
    settle_layout(&window);
    let mut r = Vec::new();
    rows(popover.upcast_ref(), &mut r);
    let checked: Vec<&str> = r.iter().filter(|x| x.1 == 1.0).map(|x| x.0.as_str()).collect();
    assert_eq!(checked, ["Lijevi klik"], "checkmark moves with the choice");
    popover.popdown();
    close_window(&window);
}

/// A successful write removes an old red error.
fn success_clears_old_error() {
    let ui = new_ui("slusalice");
    headset_card::show_test_error(&ui, "Stara greška");
    assert!(ui.hs_result.get_visible());
    headset_card::show_test_success(&ui);
    assert!(!ui.hs_result.get_visible(), "old headset error is gone after a success");
    assert!(ui.hs_toast.visible_text().is_some());

    mouse_card::show_test_error(&ui, "Stara greška");
    assert!(ui.result.get_visible());
    mouse_card::show_test_success(&ui);
    assert!(!ui.result.get_visible(), "old mouse error is gone after a success");
}

/// The success line may wrap, but is never cut with "…".
fn toast_wraps_without_cutting() {
    let t = view::Toast::new();
    assert!(t.label.wraps());
    assert_eq!(t.label.ellipsize(), gtk::pango::EllipsizeMode::None);
}

// ---------------------------------------------------------------------------
// The profile and level the mouse really uses
// ---------------------------------------------------------------------------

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

fn label_text(w: &gtk::Widget) -> String {
    w.downcast_ref::<gtk::Label>().map(|l| l.text().to_string()).unwrap_or_default()
}

/// The DPI scale's dots: (level, dpi, default).
fn dots(ui: &Rc<Ui>) -> Vec<(u32, u32, bool)> {
    mouse_card::dpi_scale(ui).map(|d| d.0.dots).unwrap_or_default()
}

fn live_dot(ui: &Rc<Ui>) -> Option<u32> {
    mouse_card::dpi_scale(ui).and_then(|d| d.0.live)
}

fn dot(ui: &Rc<Ui>, level: u32) -> Option<(u32, bool)> {
    dots(ui).into_iter().find(|d| d.0 == level).map(|d| (d.1, d.2))
}

/// G8 pressed on the mouse: the marks move; unwritten changes, the controls and the open list stay.
fn g_key_moves_only_the_marks() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[1].report_rate = Some(500);
    }
    mouse_card::update_actions(&ui);
    assert!(ui.has_changes());
    let builds = mouse_card::builds();
    let value = mouse_named(&ui, "k-dpi-value");
    assert_eq!(live_dot(&ui), Some(1));
    assert_eq!(tip(&mouse_named(&ui, "k-mouse-now")), "Miš sada: profil 2, 800 DPI");

    mouse_card::set_live(&ui, LiveState::Known(Live { profile: 1, level: 2 }));
    spin();
    assert!(ui.has_changes(), "unwritten changes stay");
    assert_eq!(ui.edited.borrow().as_ref().unwrap().profiles[1].report_rate, Some(500));
    assert_eq!(mouse_card::builds(), builds, "nothing is rebuilt");
    assert!(mouse_named(&ui, "k-dpi-value") == value, "the same DPI field");
    assert_eq!(live_dot(&ui), Some(2), "the big blue dot moved");
    assert_eq!(dot(&ui, 2), Some((1600, true)), "level 3 is now the one in use and still the default");
    assert_eq!(tip(&mouse_named(&ui, "k-mouse-now")), "Miš sada: profil 2, 1600 DPI");
}

/// The mouse on profile 4 while ratbagd says 2: the app shows 4; editing 2 shows the banner.
fn shows_profile_4_when_ratbagd_says_2() {
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let live = HidppMouse::new(bus.hw()).read().unwrap();
    let MouseStatus::Ready(m) = mouse::read_mouse(&bus) else { panic!() };
    assert_eq!(m.active_profile().map(|p| p.index), Some(1), "ratbagd says profile 2");
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(1070).build();
    let ui = build_ui(window, "mis", true, false);
    *ui.live.borrow_mut() = LiveState::Known(live);
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(m), true);
    spin();
    assert_eq!(ui.shown_profile.get(), Some(3), "opens on the profile the mouse uses");
    assert_eq!(tip(&mouse_named(&ui, "k-mouse-now")), "Miš sada: profil 4, 2950 DPI");
    assert!(!ui.mouse.banner_visible());
    ui.shown_profile.set(Some(1));
    mouse_card::render_mouse(&ui);
    spin();
    assert!(ui.mouse.banner_visible());
    assert_eq!(
        ui.mouse.banner_text(),
        "Uređuješ profil 2, a miš koristi profil 4. Promjenu ćeš osjetiti kad prebaciš miš na profil 2."
    );
    let switch = mouse_named(&ui, "k-switch-profile");
    assert!(switch.get_visible() && has_icon(&switch, "mouse"));
    assert_eq!(tip(&switch), "Prebaci miš na profil 2", "the picture button has its full name");
    assert_eq!(badge(&mouse_named(&ui, "k-uses")), "4", "the circle shows the profile in use");
    assert_eq!(badge(&switch), "2", "the button's circle shows where it switches to");
    let c = mouse_card::circles(&ui);
    assert!(c[3].live && !c[3].editing, "profile 4 has the blue dot");
    assert!(c[1].editing && !c[1].live, "profile 2 has the white ring");
    // A level of profile 2 cannot be set active while the mouse uses profile 4.
    assert!(!mouse_named(&ui, "k-set-active").is_sensitive());
}

/// A colour change while the mouse uses another profile: the banner and the confirmation name
/// both profiles.
fn colour_in_another_profile_names_both() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(4));
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[4].leds[0].color = (237, 51, 59);
    }
    mouse_card::update_actions(&ui);
    assert!(ui.mouse.banner_visible(), "banner over the whole Miš tab");
    assert!(ui.mouse.banner_text().starts_with("Uređuješ profil 5, a miš koristi profil 4."));
    assert_eq!(write_sheet(&ui).warning.as_deref(), Some("Miš koristi profil 4, a ovo se zapisuje u profil 5."));
}

/// What "Primijeni" would ask for now.
fn write_sheet(ui: &Rc<Ui>) -> confirm::Sheet {
    let used = ui.live.borrow().live().map(|l| l.profile);
    confirm::write_sheet(ui.base.borrow().as_ref().unwrap(), ui.edited.borrow().as_ref().unwrap(), used)
}

/// The mouse cannot be read directly: say so, mark no level and no profile as in use.
fn unknown_live_marks_nothing() {
    let ui = mouse_ui(LiveState::Unknown("HID++ sučelje miša nije pronađeno".into()), Some(1));
    assert!(tip(&mouse_named(&ui, "k-mouse-now")).starts_with("Aktivni profil i razina nisu poznati"));
    assert!(page_text(ui.mouse_page.upcast_ref()).contains(labels::LIVE_UNKNOWN), "said as text");
    assert_eq!(live_dot(&ui), None, "no level marked as in use");
    assert!(mouse_card::circles(&ui).iter().all(|c| !c.live), "no profile marked as in use");
    assert!(!ui.mouse.banner_visible());
    assert!(!mouse_named(&ui, "k-set-active").is_sensitive());
    assert!(view::find_named(ui.mouse_page.upcast_ref(), "k-mouse-now").is_some());
    // No orange note about the mouse's buttons any more.
    assert!(!page_text(ui.mouse_page.upcast_ref()).contains("Promjene tipkama na mišu"));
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

/// DPI value, "zadana" and switching a level on change the existing controls.
fn dpi_controls_change_in_place() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    ui.open_level.set(Some(3));
    mouse_card::refresh(&ui);
    spin();
    let builds = mouse_card::builds();
    let value = mouse_named(&ui, "k-dpi-value").downcast::<gtk::SpinButton>().unwrap();
    assert_eq!(value.value(), 2400.0, "the open level's value");
    value.set_value(3200.0);
    spin();
    assert_eq!(dot(&ui, 3).map(|d| d.0), Some(3200));
    mouse_named(&ui, "k-lvl-def").downcast::<gtk::Button>().unwrap().emit_clicked();
    spin();
    assert_eq!(dot(&ui, 3), Some((3200, true)));
    assert_eq!(dot(&ui, 2).map(|d| d.1), Some(false), "old default lost it");
    assert_eq!(mouse_card::builds(), builds, "no rebuild for the DPI value and zadana");
    assert!(mouse_named(&ui, "k-dpi-value") == value.clone().upcast::<gtk::Widget>());

    // "+" switches on the disabled Razina 5 and starts it at 800, not 100.
    assert_eq!(dot(&ui, 4), None, "Razina 5 is off, so it has no dot");
    let plus = mouse_named(&ui, "k-lvl-add");
    assert!(plus.get_visible());
    plus.downcast::<gtk::Button>().unwrap().emit_clicked();
    spin();
    assert_eq!(mouse_card::builds(), builds, "no rebuild for switching a level on");
    assert_eq!(dot(&ui, 4), Some((800, false)));
    assert_eq!(ui.open_level.get(), Some(4), "the new level is open");
    assert_eq!(value.value(), 800.0);
    assert!(value.is_sensitive());
    assert!(!mouse_named(&ui, "k-lvl-add").get_visible(), "no level left to switch on");
}

/// The DPI value field is in the same place for an active and a non-active level,
/// and a long list (e.g. DPI values) opens on the current value without showing anything first.
fn dpi_value_stays_put_and_lists_open_on_the_value(w: i32) {
    let window = adw::ApplicationWindow::builder().default_width(w).default_height(1000).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    let card = mouse_named(&ui, "dpi");
    let place = |ui: &Rc<Ui>| {
        let d = mouse_named(ui, "k-dpi-value");
        let b = d.compute_bounds(&card).unwrap();
        (b.x().round() as i32, b.width().round() as i32)
    };
    ui.open_level.set(Some(1)); // the active level
    mouse_card::refresh(&ui);
    settle_layout(&window);
    let active = place(&ui);
    ui.open_level.set(Some(3)); // not active
    mouse_card::refresh(&ui);
    settle_layout(&window);
    let other = place(&ui);
    assert_eq!(active, other, "{w} px: the DPI field stays in the same place");
    close_window(&window);

    let window = gtk::Window::builder().default_width(w.min(420)).default_height(500).resizable(false).build();
    window.add_css_class("moji");
    let values = g502_supported_dpi();
    let items: Vec<String> = values.iter().map(|v| v.to_string()).collect();
    let sel = values.iter().position(|v| *v == 2400).unwrap();
    let list = view::dropdown(&items, sel, false);
    window.set_child(Some(&list));
    window.present();
    settle_layout(&window);
    let popover = view::find_popover(&list).unwrap();
    // Opacity at the moment the list appears (runs right after the app's own handler).
    let at_map = Rc::new(std::cell::Cell::new(-1.0));
    let a = at_map.clone();
    popover.connect_map(move |p| a.set(p.opacity()));
    list.activate();
    wait_for("the list to be shown", || popover.is_visible() && popover.opacity() == 1.0);
    settle_layout(&window);
    assert!(popover.get_visible(), "{w} px: the list opened");
    assert_eq!(at_map.get(), 0.0, "{w} px: not shown before it is centred (it would be at the top)");
    assert_eq!(popover.opacity(), 1.0);
    let lv = find_list(popover.upcast_ref()).unwrap();
    let adj = lv.vadjustment().unwrap();
    let n = list.model().unwrap().n_items();
    let want = view::centred(list.selected(), n, adj.upper(), adj.page_size());
    assert!((adj.value() - want).abs() < 2.0, "{w} px: centred on 2400 ({} vs {want})", adj.value());
    popover.popdown();
    close_window(&window);
}

fn find_list(w: &gtk::Widget) -> Option<gtk::ListView> {
    if let Some(l) = w.downcast_ref::<gtk::ListView>() {
        return Some(l.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = find_list(&x) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

// ---------------------------------------------------------------------------
// The pictures' look
// ---------------------------------------------------------------------------

/// The edited profile (white ring) and the one the mouse uses (blue dot) are told
/// apart; the circles take the profiles' lighting colours; a click only opens the profile.
fn profile_circles_mark_edited_and_used() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    let c = mouse_card::circles(&ui);
    assert_eq!(c.len(), 5);
    let marks: Vec<(bool, bool)> = c.iter().map(|c| (c.editing, c.live)).collect();
    assert_eq!(marks, [(false, false), (true, false), (false, false), (false, true), (false, false)]);
    assert_eq!(c[0].looks, [Look::Rainbow], "colour cycling = rainbow");
    assert_eq!(c[2].looks, [Look::Color((255, 255, 255))]);
    assert_eq!(c[3].looks, [Look::Color((255, 220, 0))]);

    // Zones that differ: two colours; all off: grey.
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[4].leds[1].color = (237, 51, 59);
        for l in &mut m.profiles[0].leds {
            l.mode = LedMode::Off;
        }
    }
    let builds = mouse_card::builds();
    mouse_card::refresh(&ui);
    let c = mouse_card::circles(&ui);
    assert_eq!(c[4].looks, [Look::Color((128, 0, 255)), Look::Color((237, 51, 59))]);
    assert_eq!(c[0].looks, [Look::Off]);
    assert_eq!(mouse_card::builds(), builds, "colours change in place");
    assert!(tip(&mouse_named(&ui, "k-prof-3")).contains("miš ga sada koristi"));

    // A click on profile 4 only opens it: the mouse keeps what it uses, nothing is switched.
    mouse_named(&ui, "k-prof-3").downcast::<gtk::Button>().unwrap().emit_clicked();
    spin();
    assert_eq!(ui.shown_profile.get(), Some(3));
    assert_eq!(ui.live.borrow().live(), Some(Live { profile: 3, level: 1 }));
    assert!(!ui.busy.get(), "no switch was started");
    assert_eq!(ui.mouse_toast.visible_text(), None, "not even the demo's 'nothing is switched' note");
    let c = mouse_card::circles(&ui);
    assert!(c[3].editing && c[3].live);
    assert!(!c[1].editing);
}

/// Dragging stops only on values the mouse offers; close dots stay apart (numbers do
/// not overlap) and each one can still be picked.
fn dpi_scale_offers_only_mouse_values() {
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(1000).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    let offered = g502_supported_dpi();
    let (_, xs, w) = mouse_card::dpi_scale(&ui).expect("DPI scale");
    assert!(w > 300.0, "scale has its real width ({w})");
    let builds = mouse_card::builds();
    // Drag the last dot (2400) to many places: always a value from the mouse's list.
    let start = xs[3];
    let mut seen = Vec::new();
    for dx in [-300.0, -123.0, -37.0, -5.0, 11.0, 58.0, 141.0, 333.0, 2000.0, -2000.0] {
        let x = mouse_card::dpi_scale(&ui).unwrap().1[3];
        mouse_card::press_and_drag_dpi(&ui, x, start + dx);
        let (v, _) = dot(&ui, 3).unwrap();
        assert!(offered.contains(&v), "{v} DPI is offered by the mouse (drag {dx})");
        seen.push(v);
    }
    assert!(seen.contains(&25500) && seen.contains(&100), "the ends of the scale are reached: {seen:?}");
    assert_eq!(mouse_card::builds(), builds, "dragging does not rebuild anything");

    // Close dots: 1000 and 1050 (and 1100) are kept apart and each can be opened.
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        for (i, d) in [(0, 1000), (1, 1050), (2, 1100), (3, 1150)] {
            m.profiles[1].resolutions[i].dpi = Dpi::Single(d);
        }
    }
    mouse_card::refresh(&ui);
    settle_layout(&window);
    let (m, xs, _) = mouse_card::dpi_scale(&ui).unwrap();
    let mut sorted = xs.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for p in sorted.windows(2) {
        assert!(p[1] - p[0] >= mouse_card::DPI_GAP - 0.5, "dots (and their numbers) apart: {xs:?}");
    }
    for (i, x) in xs.iter().enumerate() {
        mouse_card::press_and_drag_dpi(&ui, *x, *x);
        assert_eq!(ui.open_level.get(), Some(m.dots[i].0), "dot {i} can be picked");
    }
    // Nothing moved by just picking.
    assert_eq!(dots(&ui).iter().map(|d| d.1).collect::<Vec<_>>(), [1000, 1050, 1100, 1150]);
    // The pure helpers: snapping and keeping apart.
    assert_eq!(art::dpi_at(0.0, &offered), Some(100));
    assert_eq!(art::dpi_at(1.0, &offered), Some(25500));
    close_window(&window);
}

/// The cross and the check mark show only with changes, with their number.
fn apply_and_discard_only_with_changes() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    let builds = mouse_card::builds();
    assert!(!ui.mouse.actions.get_visible(), "no changes: no cross and check mark");
    let rate = mouse_named(&ui, "k-rate").downcast::<gtk::DropDown>().unwrap();
    rate.set_selected(1); // 250 Hz
    spin();
    assert!(ui.mouse.actions.get_visible());
    assert_eq!(ui.mouse.apply_count.text(), "1");
    assert!(ui.mouse.apply.is_sensitive());
    mouse_named(&ui, "k-lvl-def").downcast::<gtk::Button>().unwrap().emit_clicked();
    spin();
    assert_eq!(ui.mouse.apply_count.text(), "2");
    assert_eq!(tip(ui.mouse.apply.upcast_ref()), "Primijeni 2 promjene");
    ui.mouse.discard.emit_clicked();
    spin();
    assert!(!ui.has_changes());
    assert!(!ui.mouse.actions.get_visible(), "discarded: hidden again");
    assert_eq!(rate.selected(), 3, "back to 1000 Hz in the same control");
    assert_eq!(mouse_card::builds(), builds, "nothing rebuilt");
}

/// The disk button only after a lighting change that is not stored yet.
fn save_only_after_light_change() {
    let ui = new_ui("slusalice");
    *ui.g733.borrow_mut() = Some(Ok(fake_state()));
    headset_card::render(&ui);
    headset_card::light_write_done(&ui, true); // start as stored
    assert!(!headset_card::save_visible(), "nothing to store");
    headset_card::light_write_done(&ui, false);
    assert!(headset_card::save_visible(), "a temporary lighting change: the disk button");
    // A re-read (same controls) keeps it.
    *ui.g733.borrow_mut() = Some(Ok(fake_state()));
    headset_card::render(&ui);
    assert!(headset_card::save_visible());
    headset_card::light_write_done(&ui, true);
    assert!(!headset_card::save_visible(), "stored: gone again");
}

/// Switched off, the drawing is grey, controls are off, the text says so, no battery.
fn headset_off_is_grey_and_disabled() {
    let ui = new_ui("slusalice");
    *ui.headset.borrow_mut() = Some(HeadsetStatus::Ready(Headset {
        capabilities: vec![],
        battery: Battery::Level { percent: 77, charging: false },
    }));
    *ui.g733.borrow_mut() = Some(Ok(fake_state()));
    headset_card::render(&ui);
    spin();
    assert_eq!(headset_card::look(), (false, true), "on: coloured, battery shown");
    assert!(named(&ui, "k-sidetone").is_sensitive());
    assert!(page_text(ui.hs_page.upcast_ref()).contains("77"));

    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    spin();
    assert_eq!(headset_card::look(), (true, false), "off: grey, no battery");
    let text = page_text(ui.hs_page.upcast_ref());
    assert!(text.contains("Slušalice su ugašene"), "{text}");
    assert!(!text.contains("77"), "no battery percentage: {text}");
    for key in ["k-sidetone", "k-eq-0", "k-autooff-30", "k-hs-effect-0-1", "k-eq-preset-1"] {
        assert!(!named(&ui, key).is_sensitive(), "{key} is off");
    }
}

/// How many pixels of `w`, as drawn on the screen, have the app's full blue (#61D6FF).
fn blue_pixels(window: &adw::ApplicationWindow, w: &gtk::Widget) -> usize {
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(w)).snapshot(&snapshot, w.width() as f64, w.height() as f64);
    let node = snapshot.to_node().expect("something drawn");
    let texture = window.renderer().expect("renderer").render_texture(&node, None);
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, _) = downloader.download_bytes();
    bytes.chunks_exact(4).filter(|p| p[0].abs_diff(0x61) < 8 && p[1].abs_diff(0xD6) < 8 && p[2] > 0xF7 && p[3] > 0xF7).count()
}

/// The equalizer's bars are drawn by the app, not by the theme: they must fade with the rest.
fn headset_off_greys_the_equalizer() {
    let (window, ui) = headset_window();
    assert!(blue_pixels(&window, &named(&ui, "hs-eq")) > 0, "on: blue bars");
    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    settle_layout(&window);
    assert_eq!(blue_pixels(&window, &named(&ui, "hs-eq")), 0, "off: no bright blue left");
    close_window(&window);
}

/// Widest child allocation vs. the visible width: nothing may stick out on the right.
fn sticks_out(scroll: &gtk::ScrolledWindow) -> f64 {
    let adj = scroll.hadjustment();
    adj.upper() - adj.page_size()
}

/// The pictures' layout from 1000 px, a grid of icons without the drawing below it,
/// nothing cut at 400 px, and the drawing smaller in a low window.
fn layout_follows_window_size() {
    let mut scales = Vec::new();
    for (w, h, wide) in [(1265, 691, true), (1265, 1392, true), (1010, 800, true), (999, 800, false), (400, 860, false)] {
        let window = adw::ApplicationWindow::builder().default_width(w).default_height(h).resizable(false).build();
        window.set_focus_visible(false);
        let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
        *ui.g733.borrow_mut() = Some(Ok(fake_state()));
        headset_card::render(&ui);
        window.present();
        wait_for("the asked size and layout", || window.width() == w && ui.wide.get() == wide);
        settle_layout(&window);
        assert_eq!(window.width(), w);
        assert_eq!(ui.wide.get(), wide, "{w}x{h}");
        // The compositor draws the window's border: the dark panel leaves no see-through strip inside it.
        let b = ui.shell.compute_bounds(&window).expect("panel bounds");
        assert_eq!((b.x(), b.y(), b.width(), b.height()), (0.0, 0.0, window.width() as f32, window.height() as f32), "{w}x{h}: panel fills the window");
        let rail = ui.rail.orientation();
        assert_eq!(rail, if wide { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, "{w}x{h}: bar");
        let buttons = ui.mouse.buttons_area().expect("buttons");
        if wide {
            assert!(buttons.is::<gtk::Overlay>(), "{w}x{h}: drawing with tiles");
            scales.push(((w, h), mouse_card::stage_scale(&ui).expect("drawing")));
        } else {
            assert!(buttons.is::<gtk::FlowBox>(), "{w}x{h}: grid of icons");
            assert_eq!(mouse_card::stage_scale(&ui), None, "{w}x{h}: no drawing");
            assert!(view::find_named(ui.hs_page.upcast_ref(), "hs-stage").is_none(), "{w}x{h}: no headset drawing");
        }
        assert!(sticks_out(&ui.mouse_scroll) <= 1.0, "{w}x{h}: Miš not cut on the right ({})", sticks_out(&ui.mouse_scroll));
        ui.rail_head.set_active(true);
        settle_layout(&window);
        assert!(sticks_out(&ui.hs_scroll) <= 1.0, "{w}x{h}: Slušalice not cut on the right ({})", sticks_out(&ui.hs_scroll));
        // Every tile of the mouse is inside the window.
        ui.rail_mouse.set_active(true);
        settle_layout(&window);
        for i in 0..11 {
            let t = mouse_named(&ui, &format!("k-btn-{i}"));
            let b = t.compute_bounds(&ui.window).unwrap();
            assert!(b.x() >= 0.0 && b.x() + b.width() <= w as f32, "{w}x{h}: tile {i} inside ({:?})", (b.x(), b.width()));
        }
        close_window(&window);
    }
    let low = scales.iter().find(|s| s.0 == (1265, 691)).unwrap().1;
    let tall = scales.iter().find(|s| s.0 == (1265, 1392)).unwrap().1;
    assert!(low < tall, "a low window shows a smaller drawing ({low} vs {tall})");
}

/// Icons have Croatian tooltips and accessible names.
fn icons_are_named() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    assert_eq!(tip(&mouse_named(&ui, "k-btn-6")), "Tipka G7: DPI dolje");
    assert_eq!(tip(&mouse_named(&ui, "k-btn-0")), "Lijeva tipka: Lijevi klik");
    assert_eq!(tip(ui.rail_head.upcast_ref()), "Slušalice G733");
    assert!(tip(ui.restore.upcast_ref()).starts_with("Vrati prvu kopiju miša"));
    for key in ["k-led-mode-off", "k-led-mode-sun", "k-led-mode-wave", "k-led-mode-cyc", "k-lvl-def", "k-lvl-off", "k-rate"] {
        assert!(!tip(&mouse_named(&ui, key)).is_empty(), "{key} has a tooltip");
    }
}

// ---------------------------------------------------------------------------
// Čisti mikrofon (the sound system is a fake: `fake_mic` is all a test build can call)
// ---------------------------------------------------------------------------

struct FakeMic {
    status: MicStatus,
    fail: Option<&'static str>,
    calls: Vec<MicOp>,
    /// A change or read started while another one was still running.
    overlapped: bool,
}

static FAKE_MIC: Mutex<FakeMic> = Mutex::new(FakeMic {
    status: MicStatus { on: false, present: false, problem: None, threshold: 50, available: true },
    fail: None,
    calls: Vec::new(),
    overlapped: false,
});

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn fake_mic(op: MicOp) -> (Result<(), String>, MicStatus) {
    let overlapped = RUNNING.swap(true, Ordering::SeqCst);
    // Slow enough for a second click to come while this one runs.
    std::thread::sleep(std::time::Duration::from_millis(60));
    let mut f = FAKE_MIC.lock().unwrap();
    RUNNING.store(false, Ordering::SeqCst);
    f.overlapped |= overlapped;
    if op != MicOp::Read {
        f.calls.push(op);
        if let Some(why) = f.fail.take() {
            return (Err(why.into()), f.status);
        }
    }
    match op {
        MicOp::Read => {}
        MicOp::On(v) => (f.status.on, f.status.present, f.status.threshold) = (true, true, v),
        // Nothing is stored when off.
        MicOp::Off => (f.status.on, f.status.present, f.status.problem, f.status.threshold) = (false, false, None, 50),
        MicOp::Level(v) => f.status.threshold = v,
    }
    (Ok(()), f.status)
}

/// Waits until the fake sound system has had nothing running or waiting for a while. A change
/// that should not be made starts at once and takes 60 ms, so it is seen within this.
fn mic_quiet() {
    const MIC_QUIET: Duration = Duration::from_millis(150);
    let mut since = Instant::now();
    wait_until("the microphone to be done", || {
        if RUNNING.load(Ordering::SeqCst) || headset_card::waiting() {
            since = Instant::now();
        }
        since.elapsed() >= MIC_QUIET
    });
}

fn mic_ui(available: bool, headset: Option<Result<g733::G733State, ReadError>>) -> (Rc<Ui>, gtk::Switch, gtk::Scale) {
    mic_quiet(); // nothing left over from the check before
    headset_card::forget_mic();
    *FAKE_MIC.lock().unwrap() =
        FakeMic {
        status: MicStatus { on: false, present: false, problem: None, threshold: 50, available },
        fail: None,
        calls: Vec::new(),
        overlapped: false,
    };
    let ui = new_ui("slusalice");
    *ui.g733.borrow_mut() = headset;
    headset_card::render(&ui);
    headset_card::mic_run(&ui, MicOp::Read);
    mic_quiet();
    let (sw, sc) = mic_controls(&ui);
    (ui, sw, sc)
}

fn mic_controls(ui: &Rc<Ui>) -> (gtk::Switch, gtk::Scale) {
    (named(ui, "k-mic-switch").downcast().unwrap(), named(ui, "k-mic-level").downcast().unwrap())
}

fn mic_calls() -> Vec<MicOp> {
    std::mem::take(&mut FAKE_MIC.lock().unwrap().calls)
}

fn clean_mic_switches_once() {
    let (_ui, sw, sc) = mic_ui(true, Some(Ok(fake_state())));
    assert!(!sw.is_active() && sw.is_sensitive(), "off the first time");
    assert_eq!(sc.value(), 50.0);
    assert!(mic_calls().is_empty(), "reading changes nothing");
    sw.set_active(true);
    assert!(!sw.is_sensitive() && !sc.is_sensitive(), "locked while it runs");
    assert!(headset_card::waiting(), "closing the window waits");
    // A second click before the first is done.
    sw.set_active(false);
    assert!(sw.is_active(), "still shows what was asked");
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::On(50)]);
    assert!(sw.is_active() && sw.is_sensitive() && !headset_card::waiting());
    sw.set_active(false);
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::Off]);
    assert!(!sw.is_active());
}

fn clean_mic_slider() {
    let (ui, sw, sc) = mic_ui(true, Some(Ok(fake_state())));
    headset_card::mic_level(&ui, 30);
    mic_quiet();
    assert!(mic_calls().is_empty(), "off: nothing is written");
    sw.set_active(true);
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::On(30)]);
    headset_card::mic_level(&ui, 80);
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::Level(80)]);
    assert_eq!(sc.value(), 80.0);
    sw.set_active(false);
    mic_quiet();
    assert_eq!(sc.value(), 80.0, "off keeps where it was put");
}

fn clean_mic_failure_shows_the_truth() {
    let (ui, sw, _) = mic_ui(true, Some(Ok(fake_state())));
    FAKE_MIC.lock().unwrap().fail = Some("Filter se nije pokrenuo.");
    sw.set_active(true);
    mic_quiet();
    assert!(!sw.is_active() && sw.is_sensitive(), "back to off");
    assert!(ui.hs_result.get_visible());
    assert!(page_text(ui.hs_result.upcast_ref()).contains("Filter se nije pokrenuo."));
    sw.set_active(true);
    mic_quiet();
    assert!(sw.is_active());
    assert!(!ui.hs_result.get_visible(), "the old error goes after a success");
}

fn clean_mic_works_with_the_headset_off() {
    for headset in [None, Some(Err(ReadError::Offline("ne odgovaraju".into())))] {
        let (_ui, sw, sc) = mic_ui(true, headset);
        assert!(sw.is_sensitive() && sc.is_sensitive());
        sw.set_active(true);
        mic_quiet();
        assert_eq!(mic_calls(), [MicOp::On(50)]);
    }
    // Read while on and then off: the rest greys out, this tile does not.
    let (ui, ..) = mic_ui(true, Some(Ok(fake_state())));
    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    spin();
    assert!(!named(&ui, "k-sidetone").is_sensitive());
    let (sw, sc) = mic_controls(&ui);
    assert!(sw.is_sensitive() && sc.is_sensitive());
}

/// What the fake listener says, and how many are listening.
static FAKE_MUTED: Mutex<Option<bool>> = Mutex::new(None);
static LISTENING: AtomicUsize = AtomicUsize::new(0);

pub fn fake_listen() -> headset_card::Feed {
    struct Listening;
    impl Drop for Listening {
        fn drop(&mut self) {
            LISTENING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    LISTENING.fetch_add(1, Ordering::SeqCst);
    let held = Listening;
    Box::new(move || {
        let _ = &held;
        *FAKE_MUTED.lock().unwrap()
    })
}

/// The red or green light and the sign under the drawn microphone, and nothing when unknown.
fn mic_light_shows_muted_live_and_nothing(w: i32, h: i32) {
    *FAKE_MUTED.lock().unwrap() = None;
    let window = sized_window(w, h);
    let ui = build_ui(window.clone(), "slusalice", true, false);
    *ui.g733.borrow_mut() = Some(Ok(fake_state()));
    headset_card::render(&ui);
    window.present();
    wait_for("the asked size", || (window.width(), window.height()) == (w, h));
    settle_layout(&window);
    let sign = view::find_named(ui.hs_page.upcast_ref(), "hs-mic-sign").expect("a place for the sign");
    assert!(!sign.is_visible(), "unknown: nothing");
    let presets = view::find_named(ui.hs_page.upcast_ref(), "hs-presets").unwrap();
    let before = presets.compute_bounds(&window).unwrap();
    for (muted, icon, text) in [(true, "micoff", "Mikrofon je ugašen"), (false, "mic", "Mikrofon je uključen")] {
        *FAKE_MUTED.lock().unwrap() = Some(muted);
        wait_until("the sign", || sign.is_visible() && tip(&sign) == text);
        settle_layout(&window);
        assert!(has_icon(&sign, icon), "{text}");
        let b = sign.compute_bounds(&window).unwrap();
        assert!(b.width() >= 22.0 && b.width() <= 35.0, "{b:?}");
        assert!(b.y() + b.height() <= presets.compute_bounds(&window).unwrap().y(), "{w}x{h}: above the presets");
        let stage = view::find_named(ui.hs_page.upcast_ref(), "hs-stage").unwrap();
        let mut tiles = Vec::new();
        all_widgets(&stage, &mut tiles);
        for t in tiles.iter().filter(|t| t.has_css_class("hstile")) {
            assert!(t.compute_bounds(&window).unwrap().intersection(&b).is_none(), "{w}x{h}: over a tile");
        }
        assert_eq!(presets.compute_bounds(&window).unwrap(), before, "nothing moves");
    }
    *FAKE_MUTED.lock().unwrap() = None;
    wait_until("unknown again", || !sign.is_visible());
    close_window(&window);
}

/// It listens only while the headset page can be seen and the headset is on.
fn mic_is_heard_only_while_the_page_is_seen() {
    *FAKE_MUTED.lock().unwrap() = Some(true);
    // Windows of the checks before are closed: nothing listens for them any more.
    wait_until("no listener", || LISTENING.load(Ordering::SeqCst) == 0);
    let (window, ui) = headset_window();
    let listening = |n: usize| {
        wait_until("listening to change", || LISTENING.load(Ordering::SeqCst) == n);
        // One that should not start would do so within this.
        settle(250);
        assert_eq!(LISTENING.load(Ordering::SeqCst), n);
    };
    let sign = || view::find_named(ui.hs_page.upcast_ref(), "hs-mic-sign").unwrap();
    listening(1);
    assert!(sign().is_visible());

    ui.rail_mouse.set_active(true);
    listening(0);
    ui.rail_head.set_active(true);
    listening(1);

    window.set_visible(false);
    assert_eq!(LISTENING.load(Ordering::SeqCst), 0, "at once");
    listening(0);
    window.set_visible(true);
    listening(1);

    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    listening(0);
    assert!(!sign().is_visible(), "headset off: nothing, though the sound said muted");
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    listening(1);
    wait_until("the sign", || sign().is_visible());

    close_window(&window);
    assert_eq!(LISTENING.load(Ordering::SeqCst), 0);
    *FAKE_MUTED.lock().unwrap() = None;
}

fn clean_mic_without_the_package() {
    let (ui, sw, sc) = mic_ui(false, Some(Ok(fake_state())));
    assert!(!sw.is_sensitive() && !sc.is_sensitive());
    assert!(page_text(ui.hs_page.upcast_ref()).contains("Nedostaje paket za čišćenje šuma"));
    assert!(mic_calls().is_empty());
}

/// A mic tile in a window on screen, with the filter on: focus moves as it does for the person.
fn shown_mic_ui() -> (adw::ApplicationWindow, Rc<Ui>, gtk::Switch, gtk::Scale) {
    mic_quiet();
    headset_card::forget_mic();
    *FAKE_MIC.lock().unwrap() = FakeMic {
        status: MicStatus { on: true, present: true, problem: None, threshold: 50, available: true },
        fail: None,
        calls: Vec::new(),
        overlapped: false,
    };
    let (window, ui) = headset_window();
    headset_card::mic_run(&ui, MicOp::Read);
    mic_quiet();
    let (sw, sc) = mic_controls(&ui);
    (window, ui, sw, sc)
}

fn close(window: &adw::ApplicationWindow) {
    mic_quiet();
    assert!(!FAKE_MIC.lock().unwrap().overlapped, "one change at a time");
    close_window(window);
}

/// An arrow key on the slider must not lose the focus to another slider.
fn clean_mic_slider_keeps_focus_while_writing() {
    let (window, ui, _sw, sc) = shown_mic_ui();
    sc.grab_focus();
    headset_card::mic_level(&ui, 51);
    for v in [52, 53] {
        assert!(sc.is_sensitive(), "not locked while the level is written");
        assert_eq!(focused_key(&ui).as_deref(), Some("k-mic-level"));
        sc.set_value(v as f64);
        headset_card::mic_level(&ui, v);
    }
    mic_quiet();
    // The newest value goes after the running one; the ones in between are not needed.
    assert_eq!(mic_calls(), [MicOp::Level(51), MicOp::Level(53)]);
    assert_eq!(sc.value(), 53.0);
    assert_eq!(focused_key(&ui).as_deref(), Some("k-mic-level"));
    close(&window);
}

/// F5 while the slider is held: it is let go later, and the value is not lost.
fn clean_mic_slider_held_over_a_read() {
    let (window, ui, _sw, sc) = shown_mic_ui();
    headset_card::slider_event(&sc, gdk::EventType::ButtonPress);
    sc.set_value(80.0);
    headset_card::mic_run(&ui, MicOp::Read);
    assert!(sc.is_sensitive(), "a read locks nothing");
    mic_quiet();
    assert_eq!(sc.value(), 80.0, "what was read is old");
    headset_card::slider_event(&sc, gdk::EventType::ButtonRelease);
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::Level(80)]);
    assert!(!headset_card::is_dragging() && headset_card::poll_allowed(&ui));

    // Let go while the read still runs.
    headset_card::mic_run(&ui, MicOp::Read);
    headset_card::slider_event(&sc, gdk::EventType::ButtonPress);
    sc.set_value(20.0);
    headset_card::slider_event(&sc, gdk::EventType::ButtonRelease);
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::Level(20)]);
    assert_eq!(sc.value(), 20.0, "the read does not move it back");
    close(&window);
}

/// The slider that is locked or gone while held does not leave the headset checks stopped.
fn clean_mic_locked_while_held_lets_go() {
    let (window, ui, sw, sc) = shown_mic_ui();
    headset_card::slider_event(&sc, gdk::EventType::ButtonPress);
    sw.set_active(false);
    assert!(!headset_card::is_dragging(), "no release comes to a locked slider");
    mic_quiet();
    assert!(headset_card::poll_allowed(&ui));
    close(&window);
}

/// A switch used while the state is being read is done right after it.
fn clean_mic_switch_during_a_read() {
    let (window, ui, sw, _sc) = shown_mic_ui();
    headset_card::mic_run(&ui, MicOp::Read);
    assert!(sw.is_sensitive());
    sw.set_active(false);
    assert!(headset_card::waiting(), "closing the window waits");
    mic_quiet();
    assert_eq!(mic_calls(), [MicOp::Off]);
    assert!(!sw.is_active());
    close(&window);
}

/// While the filter is switched the controls are locked; the focus must not land on a slider.
fn clean_mic_switching_keeps_focus_off_sliders() {
    for from in ["k-mic-switch", "k-mic-level"] {
        let (window, ui, sw, _sc) = shown_mic_ui();
        named(&ui, from).grab_focus();
        sw.set_active(false);
        let focus = gtk::prelude::GtkWindowExt::focus(&ui.window);
        assert!(!focus.is_some_and(|f| f.is::<gtk::Scale>()), "{from}: {:?}", focused_key(&ui));
        mic_quiet();
        assert_eq!(focused_key(&ui).as_deref(), Some("k-mic-switch"), "{from}: back to the switch");
        close(&window);
    }
}

/// The open page looks now and then, without locking or moving anything.
fn clean_mic_is_checked_while_the_page_is_open() {
    let (window, ui, sw, sc) = shown_mic_ui();
    sc.grab_focus();
    {
        let s = &mut FAKE_MIC.lock().unwrap().status;
        (s.on, s.problem) = (false, Some(mic::BROKEN));
    }
    assert!(headset_card::poll_with(&ui, read_on));
    assert!(sw.is_sensitive() && sc.is_sensitive(), "a check locks nothing");
    headset_done(&ui);
    mic_quiet();
    assert!(page_text(ui.hs_page.upcast_ref()).contains(mic::BROKEN));
    assert_eq!(focused_key(&ui).as_deref(), Some("k-mic-level"));
    assert!(mic_calls().is_empty(), "only a read");
    close(&window);
}

/// A filter that is switched on but dead can always be switched off, also without the package.
fn clean_mic_broken_can_be_switched_off() {
    for (available, text) in [(true, mic::BROKEN), (false, mic::MISSING_PACKAGE)] {
        let (window, ui, sw, sc) = shown_mic_ui();
        FAKE_MIC.lock().unwrap().status =
            MicStatus { on: false, present: true, problem: available.then_some(mic::BROKEN), threshold: 50, available };
        headset_card::mic_run(&ui, MicOp::Read);
        mic_quiet();
        assert!(sw.is_active() && sw.is_sensitive(), "{text}");
        assert_eq!(sc.is_sensitive(), available);
        assert!(page_text(ui.hs_page.upcast_ref()).contains(text), "{text}");
        sw.set_active(false);
        mic_quiet();
        assert_eq!(mic_calls(), [MicOp::Off]);
        assert!(!sw.is_active() && !page_text(ui.hs_page.upcast_ref()).contains(mic::BROKEN));
        close(&window);
    }
}

fn clean_mic_says_what_is_wrong_with_the_sound() {
    for text in [mic::NO_HEADSET, mic::OTHER_DEFAULT] {
        let (window, ui, sw, _sc) = shown_mic_ui();
        FAKE_MIC.lock().unwrap().status.problem = Some(text);
        headset_card::mic_run(&ui, MicOp::Read);
        mic_quiet();
        assert!(page_text(ui.hs_page.upcast_ref()).contains(text), "{text}");
        assert!(sw.is_active());
        close(&window);
    }
}

/// The focus moved away by Tab before the arrow key was let go: the value still goes out.
fn arrow_then_tab_still_sends() {
    let (window, ui, _sw, sc) = shown_mic_ui();
    headset_card::take_sent();
    let sidetone = named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap();
    for (slider, v) in [(&sc, 70.0), (&sidetone, 77.0)] {
        slider.grab_focus();
        headset_card::slider_event(slider, gdk::EventType::KeyPress);
        slider.set_value(v);
        named(&ui, "k-mic-switch").grab_focus();
        assert!(!headset_card::is_dragging());
        // Also covers the idle callback that sends the headset's own slider.
        mic_quiet();
    }
    assert_eq!(mic_calls(), [MicOp::Level(70)]);
    assert_eq!(headset_card::take_sent(), ["[Sidetone(77)]"]);
    close(&window);
}

/// The other sliders of the page keep the focus while their value is being written.
fn other_headset_sliders_keep_focus_while_writing() {
    let (window, ui) = headset_window();
    for key in ["k-sidetone", "k-eq-0", "k-hs-bright-0"] {
        let slider = named(&ui, key);
        if !slider.is_visible() {
            continue;
        }
        slider.grab_focus();
        headset_card::hold_sending(&ui, vec![g733::Change::Sidetone(30)]);
        headset_card::render(&ui);
        assert!(slider.is_sensitive(), "{key}");
        assert_eq!(focused_key(&ui).as_deref(), Some(key));
        headset_card::finish(&ui, true);
        assert_eq!(focused_key(&ui).as_deref(), Some(key));
    }
    close_window(&window);
}

/// "Moj" that could not be saved is said, and stays said after the write itself succeeds.
fn my_eq_that_cannot_be_saved_is_said() {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    let dir = std::env::temp_dir().join(format!("lhub-moj-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let blocked = dir.join("file");
    std::fs::write(&blocked, "").unwrap();
    headset_card::set_band(&ui, Some(&blocked), 0, 3.0);
    let said = || page_text(ui.hs_page.upcast_ref()).contains("Krivulja „Moj” nije spremljena");
    assert!(said());
    headset_card::show_test_success(&ui);
    assert!(said(), "the successful write does not take it away");
    headset_card::set_band(&ui, Some(&dir), 0, 2.0);
    assert!(!said(), "saved now");
    assert!(dir.read_dir().unwrap().count() > 1);
    let _ = std::fs::remove_dir_all(&dir);
    close_window(&window);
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
    css.load_from_string(include_str!("style.css"));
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

fn all_widgets(w: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    out.push(w.clone());
    let mut c = w.first_child();
    while let Some(x) = c {
        all_widgets(&x, out);
        c = x.next_sibling();
    }
}

fn dialog_named(d: &adw::Dialog, key: &str) -> Option<gtk::Widget> {
    view::find_named(d.upcast_ref(), key)
}

/// The number drawn in the small profile circle inside `w`.
fn badge(w: &gtk::Widget) -> String {
    let mut v = Vec::new();
    all_widgets(w, &mut v);
    v.iter().find_map(|x| x.widget_name().strip_prefix("badge-").map(str::to_string)).unwrap_or_default()
}

fn has_icon(w: &gtk::Widget, name: &str) -> bool {
    let mut v = Vec::new();
    all_widgets(w, &mut v);
    v.iter().any(|x| x.widget_name() == format!("icon-{name}"))
}

fn inside(w: &gtk::Widget, window: &adw::ApplicationWindow) -> bool {
    let Some(b) = w.compute_bounds(window) else { return false };
    let (ww, wh) = (window.width() as f32, window.height() as f32);
    b.x() >= -0.5 && b.y() >= -0.5 && b.x() + b.width() <= ww + 0.5 && b.y() + b.height() <= wh + 0.5
}

fn close_last() {
    if let Some((d, _)) = confirm_view::last() {
        d.force_close();
        wait_for("the dialog to be closed", || !d.is_mapped());
    }
}

/// The window of izgled/potvrda.png (left): profile circle → mouse, one row
/// per change, colours as circles with their code in the tooltip, a cross and "Zapiši".
fn confirm_window_follows_the_picture(w: i32, h: i32) {
    let window = adw::ApplicationWindow::builder().default_width(w).default_height(h).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[3].leds[0].color = (0xE0, 0x1B, 0x24);
        m.profiles[3].leds[1].color = (0xC0, 0x1C, 0x28);
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().expect("the confirmation opened");
    assert_eq!(d.root().map(|r| r.upcast::<gtk::Widget>()), Some(window.clone().upcast()), "{w} px: inside the app window, not a window of its own");
    // Every change is one row, with the whole sentence for screen readers.
    let sentences: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
    assert_eq!(sentences, ["Logo: iz #FFDC00 u #E01B24", "Crtice: iz #FFDC00 u #C01C28"]);
    for (row, _) in &rows {
        assert!(row.is_ancestor(&d), "row is in the window");
    }
    let mut all = Vec::new();
    all_widgets(d.upcast_ref(), &mut all);
    let tips: Vec<String> = all.iter().filter_map(|x| x.tooltip_text().map(|t| t.to_string())).collect();
    assert!(tips.contains(&"#FFDC00".to_string()) && tips.contains(&"#E01B24".to_string()), "colour codes in tooltips: {tips:?}");
    // Circle → mouse on top; no title, explanation or file path.
    assert!(tips.contains(&"Profil 4".to_string()));
    let mark = dialog_named(&d, "k-confirm-uses").expect("the mouse's profile");
    assert!(has_icon(&mark, "mouse") && page_text(&mark).contains("Miš koristi"));
    let text = page_text(d.upcast_ref());
    for gone in ["Zapisati", "Prva kopija", "moji-uredjaji", "Staro", ".json"] {
        assert!(!text.contains(gone), "{w} px: no '{gone}' in the window: {text}");
    }
    assert!(!mark.has_css_class("other"), "same profile: grey, no warning");
    assert_eq!(tip(&mark), "Miš koristi profil 4");
    // A cross (Odustani, focused at first) and a wide blue "Zapiši" with a check mark.
    let cancel = dialog_named(&d, "k-confirm-cancel").unwrap();
    let ok = dialog_named(&d, "k-confirm-ok").unwrap();
    assert!(has_icon(&cancel, "x") && tip(&cancel) == "Odustani");
    assert!(has_icon(&ok, "check") && page_text(&ok).contains("Zapiši"));
    assert!(ok.width() > 2 * cancel.width(), "{w} px: Zapiši is wide");
    assert_eq!(d.focus(), Some(cancel.clone()), "{w} px: Odustani has the focus at first");
    assert!(d.can_close(), "Esc closes it");
    // At most 480 px, inside a 400 px window.
    let b = d.compute_bounds(&window).unwrap();
    let sheet = dialog_named(&d, "k-confirm-list").unwrap();
    let sb = sheet.compute_bounds(&window).unwrap();
    assert!(sb.width() <= 480.0 - 40.0, "{w} px: list inside a window of at most 480 ({})", sb.width());
    assert!(inside(&ok, &window) && inside(&cancel, &window), "{w} px: buttons visible ({:?})", b);
    // Odustani (as Esc) writes nothing.
    cancel.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
    // A write would start with the click or when the dialog is closed; both are over then.
    wait_for("the dialog to be closed", || !d.is_mapped());
    settle_layout(&window);
    assert!(!ui.busy.get(), "nothing written");
    assert!(ui.has_changes(), "the changes stay collected");
    assert!(!d.is_mapped(), "closed");
    close_window(&window);
}

/// Mixed changes in profile 1 while the mouse uses profile 4 (right of the
/// picture): the orange profile warning, and under 6400 → 7000 that 6400 cannot come back.
fn confirm_shows_warnings() {
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(900).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(0));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        let p = &mut m.profiles[0];
        p.resolutions[3].dpi = Dpi::Single(7000);
        p.buttons[5].mapping = Mapping::Special((1 << 30) + 13);
        p.report_rate = Some(500);
        lhub::edit::set_led_mode(&mut p.leds[1], LedMode::Breathing);
        p.leds[0].brightness = 128;
    }
    let (base, edited) = (ui.base.borrow().clone().unwrap(), ui.edited.borrow().clone().unwrap());
    let ops = edit::diff(&base, &edited);
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().expect("opened");
    assert_eq!(rows.len(), ops.len(), "every change written has its row: {ops:?}");
    let warn = dialog_named(&d, "k-confirm-uses").expect("profile warning");
    assert_eq!(page_text(&warn).trim(), "Miš koristi");
    assert!(warn.has_css_class("other"), "orange");
    assert_eq!(badge(&warn), "4", "the circle shows the profile in use");
    assert_eq!(tip(&warn), "Miš koristi profil 4, a ovo se zapisuje u profil 1.");
    let mut all = Vec::new();
    all_widgets(d.upcast_ref(), &mut all);
    assert!(all.iter().any(|x| x.has_css_class("cprofile") && x.tooltip_text().is_some_and(|t| t == "Profil 1")), "the written profile is named");
    let lost = dialog_named(&d, "k-confirm-lost").expect("warning under the change");
    assert_eq!(page_text(&lost).trim(), "Nema povratka na 6400");
    assert!(lost.is_visible() && lost.parent().is_some_and(|t| t.has_css_class("lost")), "in the orange tile");
    assert!(lost.has_css_class("cwarnline"));
    assert!(has_icon(&lost, "upozorenje"));
    // The G6 row shows action icons (old: the sniper, new: the cycle).
    let g6 = rows.iter().find(|r| r.1.starts_with("G6:")).expect("G6 row");
    assert!(has_icon(g6.0.upcast_ref(), "aim") && has_icon(g6.0.upcast_ref(), "next"), "{}", g6.1);
    assert!(rows.iter().any(|r| r.1 == "Logo, svjetlina: iz 100% u 50%"), "{:?}", rows.iter().map(|r| &r.1).collect::<Vec<_>>());
    close_last();
    // A failed write is text in the same style, with "Vrati" when a first copy exists.
    mouse_card::show_test_failed_write(&ui, "ratbagd je prekinuo zapisivanje.");
    settle_layout(&window);
    let (d, _) = confirm_view::last().unwrap();
    let t = page_text(d.upcast_ref());
    assert!(t.contains("Nije sve zapisano") && t.contains("ratbagd je prekinuo"), "{t}");
    assert!(dialog_named(&d, "k-confirm-message").unwrap().has_css_class("bad"));
    assert!(dialog_named(&d, "k-confirm-cancel").is_some());
    close_last();
    close_window(&window);
}

/// "Vrati prvu kopiju" uses the same window for the mouse and the headset: the
/// device on top and "Vrati" with the hist icon.
fn restore_uses_the_same_window() {
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(860).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    let copy = sample_g502();
    let mut now = copy.clone();
    now.profiles[3].resolutions[1].dpi = Dpi::Single(3000);
    now.profiles[1].report_rate = Some(500);
    let sheet = lhub::confirm::mouse_restore_sheet(&now, &copy, Some(3));
    let done = Rc::new(std::cell::Cell::new(false));
    let d2 = done.clone();
    confirm_view::show(&ui.window, &sheet, move || d2.set(true));
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), 1, "rate comes back; 2950 cannot");
    let mark = dialog_named(&d, "k-confirm-uses").unwrap();
    assert!(has_icon(&mark, "mouse") && mark.has_css_class("other"), "profile 2 is written, the mouse uses 4");
    let ok = dialog_named(&d, "k-confirm-ok").unwrap();
    assert!(has_icon(&ok, "hist") && page_text(&ok).contains("Vrati"));
    assert!(!page_text(d.upcast_ref()).contains("Zapiši"));
    let notes = dialog_named(&d, "k-confirm-notes").expect("what cannot come back");
    assert!(page_text(&notes).contains("Profil 4 · R2: 2950 se ne vraća, ostaje 3000"), "{}", page_text(&notes));
    ok.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
    wait_for("the restore to run", || done.get());
    settle_layout(&window);
    assert!(done.get(), "Vrati runs the restore");
    // Headset.
    let cur = fake_state();
    let mut saved = cur.clone();
    saved.sidetone = Some(cur.sidetone.unwrap_or(0).wrapping_add(20) % 100);
    let sheet = lhub::confirm::headset_restore_sheet(&cur, &saved);
    confirm_view::show(&ui.window, &sheet, || {});
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.starts_with("Vlastiti glas: iz "), "{}", rows[0].1);
    assert!(has_icon(&dialog_named(&d, "k-confirm-device").unwrap(), "head"));
    assert!(has_icon(&dialog_named(&d, "k-confirm-ok").unwrap(), "hist"));
    close_last();
    close_window(&window);
}

/// With many changes only the list scrolls; the buttons and the profile warning stay
/// visible, also in a 400 px window.
fn long_list_scrolls_buttons_stay(w: i32, h: i32) {
    let window = adw::ApplicationWindow::builder().default_width(w).default_height(h).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        for pi in [1usize, 4] {
            let p = &mut m.profiles[pi];
            p.report_rate = Some(500);
            for b in 3..p.buttons.len().min(9) {
                p.buttons[b].mapping = Mapping::Key(30 + b as u32);
            }
            p.leds[0].color = (10, 200, 100);
        }
    }
    let n = edit::diff(ui.base.borrow().as_ref().unwrap(), ui.edited.borrow().as_ref().unwrap()).len();
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), n, "{w}x{h}: every change has its row");
    let scroll = dialog_named(&d, "k-confirm-list").unwrap().downcast::<gtk::ScrolledWindow>().unwrap();
    let adj = scroll.vadjustment();
    assert!(adj.upper() > adj.page_size() + 10.0, "{w}x{h}: the list scrolls ({} > {})", adj.upper(), adj.page_size());
    for key in ["k-confirm-ok", "k-confirm-cancel", "k-confirm-uses"] {
        let x = dialog_named(&d, key).unwrap();
        assert!(inside(&x, &window), "{w}x{h}: {key} visible");
    }
    // Two profiles: each has its own circle and list.
    let mut all = Vec::new();
    all_widgets(d.upcast_ref(), &mut all);
    assert_eq!(all.iter().filter(|x| x.has_css_class("cgrid")).count(), 2);
    let tips: Vec<String> = all.iter().filter_map(|x| x.tooltip_text().map(|t| t.to_string())).collect();
    assert!(tips.iter().any(|t| t == "Profil 2") && tips.iter().any(|t| t == "Profil 5"), "{tips:?}");
    // On top: the circle of the group being looked at, never another profile's.
    let top = dialog_named(&d, "k-confirm-profile").unwrap().downcast::<gtk::Stack>().unwrap();
    let shown = || top.visible_child().and_then(|c| c.tooltip_text()).unwrap_or_default();
    assert_eq!(shown(), "Profil 2", "{w}x{h}");
    adj.set_value(adj.upper() - adj.page_size());
    settle(100);
    // The second profile's own circle in the list, and whether it has started to leave at the top.
    let second = all.iter().find(|x| x.has_css_class("cgroup")).unwrap();
    let gone = second.compute_bounds(&scroll).unwrap().y() <= 0.0;
    assert!(gone || h > 500, "{w}x{h}: the low window scrolls past it");
    assert_eq!(shown(), if gone { "Profil 5" } else { "Profil 2" }, "{w}x{h}");
    adj.set_value(0.0);
    settle(100);
    assert_eq!(shown(), "Profil 2", "{w}x{h}: and back");
    close_last();
    close_window(&window);
}

/// Two tiles in a row; three for more than four changes, when the window has room.
fn confirm_tiles_in_a_row(w: i32, changes: usize, cols: usize) {
    let window = sized_window(w, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        for b in 0..changes {
            m.profiles[3].buttons[3 + b].mapping = Mapping::Key(30 + b as u32);
        }
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), changes);
    let mut xs: Vec<i32> = rows.iter().map(|r| r.0.compute_bounds(&window).unwrap().x().round() as i32).collect();
    xs.sort_unstable();
    xs.dedup();
    assert_eq!(xs.len(), cols, "{w} px, {changes} changes: {xs:?}");
    for (t, _) in &rows {
        assert!(!tip(t.upcast_ref()).is_empty(), "the tile names what it changes");
    }
    assert!(inside(&dialog_named(&d, "k-confirm-ok").unwrap(), &window));
    close_last();
    close_window(&window);
}

/// The window's content fits `w` and nothing of its tiles or buttons sticks out.
fn assert_fits(d: &adw::Dialog, window: &adw::ApplicationWindow, tiles: &[(gtk::Box, String)]) {
    let (w, h) = (window.width(), window.height());
    let need = d.child().unwrap().measure(gtk::Orientation::Horizontal, -1).0;
    assert!(need <= w.min(confirm_view::MAX_W), "{w}x{h}: the window's content needs {need} px");
    for key in ["k-confirm-ok", "k-confirm-cancel"] {
        assert!(inside(&dialog_named(d, key).unwrap(), window), "{w}x{h}: {key} inside");
    }
    for (t, sentence) in tiles {
        let b = t.compute_bounds(window).unwrap();
        assert!(b.x() >= 0.0 && b.x() + b.width() <= w as f32, "{w}x{h}: tile inside: {sentence}");
    }
}

/// Long shortcuts break into lines instead of widening the window; nothing of them is cut.
fn long_shortcuts_stay_inside(w: i32, h: i32) {
    use lhub::keys::combo_macro;
    let (ctrl, shift, alt) = (29, 42, 56);
    for changes in [2, 5] {
        let window = sized_window(w, h);
        let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
        window.present();
        settle_layout(&window);
        let pairs = [
            (combo_macro(&[ctrl, shift], 20), combo_macro(&[ctrl, shift], 63)),
            (combo_macro(&[ctrl, shift, alt], 111), combo_macro(&[ctrl, alt], 110)),
        ];
        for i in 0..changes {
            let (old, new) = pairs[i % 2].clone();
            ui.base.borrow_mut().as_mut().unwrap().profiles[3].buttons[3 + i].mapping = old;
            ui.edited.borrow_mut().as_mut().unwrap().profiles[3].buttons[3 + i].mapping = new;
        }
        mouse_card::on_apply(&ui);
        settle_layout(&window);
        let (d, rows) = confirm_view::last().unwrap();
        assert_eq!(rows.len(), changes);
        assert_fits(&d, &window, &rows);
        let mut all = Vec::new();
        all_widgets(d.upcast_ref(), &mut all);
        let shortcuts: Vec<gtk::Label> = all.iter().filter_map(|x| x.downcast_ref::<gtk::Label>()).filter(|l| l.has_css_class("ctext")).cloned().collect();
        assert_eq!(shortcuts.len(), 2 * changes);
        for l in shortcuts {
            assert!(l.text().starts_with("Ctrl+") && !l.layout().is_ellipsized(), "whole: {}", l.text());
            // Lines break only between keys, never inside a key's name.
            let text = l.text();
            for line in l.layout().lines_readonly() {
                let at = line.start_index() as usize;
                assert!(at == 0 || text[at..].starts_with('+') || text[..at].ends_with('+'), "{w} px: {text} broken before '{}'", &text[at..]);
            }
            let (text_w, text_h) = l.layout().pixel_size();
            assert!(text_w <= l.width() && text_h <= l.height(), "{w} px: {} is cut ({text_w}x{text_h} in {}x{})", l.text(), l.width(), l.height());
        }
        close_last();
        close_window(&window);
    }
}

/// The confirmation for one button of profile 4 going from `old` to `new`.
fn confirm_one_button(w: i32, h: i32, old: Mapping, new: Mapping) -> (adw::ApplicationWindow, adw::Dialog, Vec<(gtk::Box, String)>) {
    let window = sized_window(w, h);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    window.present();
    settle_layout(&window);
    ui.base.borrow_mut().as_mut().unwrap().profiles[3].buttons[3].mapping = old;
    ui.edited.borrow_mut().as_mut().unwrap().profiles[3].buttons[3].mapping = new;
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), 1);
    (window, d, rows)
}

/// An icon above or under a long shortcut keeps its own small box, not the shortcut's width.
fn icon_beside_a_long_shortcut_keeps_its_box() {
    let shortcut = lhub::keys::combo_macro(&[29, 42], 20);
    for (old, new) in [(Mapping::None, shortcut.clone()), (shortcut.clone(), Mapping::None)] {
        let (window, d, _) = confirm_one_button(1265, 1000, old, new);
        let mut all = Vec::new();
        all_widgets(d.upcast_ref(), &mut all);
        let icon = all.iter().find(|x| x.has_css_class("cval")).expect("one side is an icon");
        assert!(icon.width() <= 50, "the icon's box is {} px wide", icon.width());
        close_last();
        close_window(&window);
    }
}

/// Two texts of eight characters ("PageDown" and "Ctrl+F12") fit a narrow window too.
fn two_middling_texts_stay_inside() {
    let (window, d, rows) = confirm_one_button(400, 860, Mapping::Key(109), lhub::keys::combo_macro(&[29], 88));
    assert!(rows[0].1.contains("PageDown") && rows[0].1.contains("Ctrl+F12"), "{}", rows[0].1);
    assert_fits(&d, &window, &rows);
    close_last();
    close_window(&window);
}

/// Five-digit values do not fit three tiles in a row: two then.
fn wide_values_take_two_columns() {
    let window = sized_window(1265, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    window.present();
    settle_layout(&window);
    ui.base.borrow_mut().as_mut().unwrap().profiles[3].resolutions[0].dpi = Dpi::Single(12000);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[3].resolutions[0].dpi = Dpi::Single(11500);
        for (key, b) in (30..).zip(&mut m.profiles[3].buttons[3..7]) {
            b.mapping = Mapping::Key(key);
        }
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), 5);
    assert_fits(&d, &window, &rows);
    let mut xs: Vec<i32> = rows.iter().map(|r| r.0.compute_bounds(&window).unwrap().x().round() as i32).collect();
    xs.sort_unstable();
    xs.dedup();
    assert_eq!(xs.len(), 2, "{xs:?}");
    close_last();
    close_window(&window);
}

/// The circle on top is the right one also after the window changes size under a scrolled list
/// (the tiles move, the scroll position does not).
fn top_circle_follows_a_resize() {
    let window = sized_window(1265, 420);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        for pi in [1usize, 4] {
            for (key, b) in (30..).zip(&mut m.profiles[pi].buttons[3..9]) {
                b.mapping = Mapping::Key(key);
            }
        }
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, _) = confirm_view::last().unwrap();
    let scroll = dialog_named(&d, "k-confirm-list").unwrap().downcast::<gtk::ScrolledWindow>().unwrap();
    let adj = scroll.vadjustment();
    let top = dialog_named(&d, "k-confirm-profile").unwrap().downcast::<gtk::Stack>().unwrap();
    let shown = || top.visible_child().and_then(|c| c.tooltip_text()).unwrap_or_default();
    let mut all = Vec::new();
    all_widgets(d.upcast_ref(), &mut all);
    let second = all.iter().find(|x| x.has_css_class("cgroup")).unwrap().clone();
    let mark_y = || f64::from(second.compute_bounds(&second.parent().unwrap()).unwrap().y());
    let resize = |w: i32| {
        window.set_default_size(w, 420);
        wait_for("the asked size", || window.width() == w);
        settle_layout(&window);
    };
    let wide_y = mark_y();
    resize(430);
    let narrow_y = mark_y();
    assert!(narrow_y > wide_y + 20.0, "two columns push the second profile down: {wide_y} {narrow_y}");
    resize(1265);
    // Past the second profile's circle when wide, before it when narrow.
    let at = ((wide_y + narrow_y) / 2.0).round();
    adj.set_value(at);
    settle_layout(&window);
    assert_eq!((adj.value(), shown().as_str()), (at, "Profil 5"));
    resize(430);
    assert_eq!((adj.value(), shown().as_str()), (at, "Profil 2"), "narrowed");
    resize(1265);
    assert_eq!((adj.value(), shown().as_str()), (at, "Profil 5"), "widened");
    close_last();
    close_window(&window);
}

/// The mouse cannot say which profile it uses: the page and the confirmation write that.
fn unknown_profile_is_said() {
    let window = sized_window(1265, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Unknown("nema odgovora".into()), Some(1));
    window.present();
    settle_layout(&window);
    let page = mouse_named(&ui, "k-uses");
    assert!(page_text(&page).contains("Profil miša nije poznat") && page.has_css_class("other"), "{}", page_text(&page));
    assert_eq!(badge(&page), "?");
    assert!(!mouse_named(&ui, "k-switch-profile").get_visible());
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, _) = confirm_view::last().unwrap();
    let mark = dialog_named(&d, "k-confirm-uses").unwrap();
    assert!(page_text(&mark).contains("Profil miša nije poznat") && mark.has_css_class("other"));
    assert_eq!(badge(&mark), "?");
    assert!(tip(&mark).contains("zapisuje u profil 2") && tip(&mark).contains(labels::LIVE_UNKNOWN), "{}", tip(&mark));
    close_last();
    close_window(&window);
}

/// Profile 4, level 2 (2950, not on libratbag's list) is marked, cannot be
/// dragged, typed or switched off until "Otključaj" in its row; after that it can.
fn special_value_is_locked_until_unlocked() {
    let window = adw::ApplicationWindow::builder().default_width(1265).default_height(1000).resizable(false).build();
    window.set_focus_visible(false);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 1, level: 1 }), Some(3));
    window.present();
    settle_layout(&window);
    ui.open_level.set(Some(1));
    mouse_card::refresh(&ui);
    settle(150);
    let (m, xs, _) = mouse_card::dpi_scale(&ui).expect("DPI scale");
    assert_eq!(m.special, [0, 1, 2, 3], "1050, 2950, 4750 and 7050 are marked");
    assert!(m.locked.contains(&1));
    let off = mouse_named(&ui, "k-lvl-off");
    let spin = mouse_named(&ui, "k-dpi-value");
    let unlock = mouse_named(&ui, "k-lvl-unlock");
    let want = "2950 je posebna vrijednost. Ako je promijeniš, više je nećeš moći vratiti.";
    assert!(tip(&spin).contains(want), "{}", tip(&spin));
    assert!(tip(&mouse_named(&ui, "k-dpi-scale")).contains(want));
    assert!(!off.is_sensitive(), "switching off is locked too");
    assert!(tip(&off).contains(want), "{}", tip(&off));
    assert!(!spin.is_sensitive());
    assert!(unlock.is_visible(), "unlock button in the level's row");
    // Dragging and typing do nothing while locked.
    let x = xs[1];
    mouse_card::press_and_drag_dpi(&ui, x, x + 200.0);
    assert_eq!(dot(&ui, 1).unwrap().0, 2950, "locked dot does not move");
    assert_eq!(ui.open_level.get(), Some(1));
    spin.downcast_ref::<gtk::SpinButton>().unwrap().set_value(3000.0);
    settle(50);
    assert_eq!(dot(&ui, 1).unwrap().0, 2950, "typing does not change it");
    assert!(!ui.has_changes());

    // Unlock in its row: now it can be changed, and it can be chosen again (in its place).
    unlock.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
    settle(50);
    assert!(!unlock.is_visible());
    assert!(off.is_sensitive());
    assert!(spin.is_sensitive());
    let x = mouse_card::dpi_scale(&ui).unwrap().1[1];
    mouse_card::press_and_drag_dpi(&ui, x, x + 40.0);
    let v = dot(&ui, 1).unwrap().0;
    assert_ne!(v, 2950, "unlocked dot moves");
    let lines = write_sheet(&ui).sentences();
    assert!(lines.contains(&format!("Razina 2: iz 2950 DPI u {v} DPI. Nema povratka na 2950")), "{lines:?}");
    // Discard: locked again.
    mouse_card::on_discard(&ui);
    settle(50);
    assert!(mouse_named(&ui, "k-lvl-unlock").is_visible());
    assert!(!mouse_named(&ui, "k-lvl-off").is_sensitive());
    // An ordinary level (profile 2) has no lock.
    mouse_named(&ui, "k-prof-1").downcast::<gtk::Button>().unwrap().emit_clicked();
    settle(100);
    assert_eq!(ui.shown_profile.get(), Some(1));
    ui.open_level.set(Some(3));
    mouse_card::refresh(&ui);
    settle(100);
    assert!(!mouse_named(&ui, "k-lvl-unlock").is_visible());
    assert!(mouse_named(&ui, "k-lvl-off").is_sensitive());
    close_window(&window);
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
    HeadsetStatus::Ready(Headset {
        capabilities: vec![],
        battery: Battery::Level { percent, charging: false },
    })
}

fn read_off() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    (with_battery(50), Err(ReadError::Offline("ne odgovaraju".into())))
}

fn read_on() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    let mut s = fake_state();
    s.sidetone = Some(40);
    (with_battery(41), Ok(s))
}

/// A read slow enough that a slider can be grabbed while it runs.
fn read_on_slowly() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    read_on()
}

/// The quiet check greys the page when the headset goes off, loads the settings when
/// it is back, and never reads during a write, a drag or while another page is open.
fn headset_check_sees_off_and_on() {
    let (window, ui) = headset_window();
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert_eq!(headset_card::look(), (true, false), "off: grey, no battery");
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    assert_eq!(headset_card::look(), (false, true), "back on");
    assert!(page_text(ui.hs_page.upcast_ref()).contains("41"), "battery read again");
    assert_eq!(named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap().value(), 40.0, "settings loaded again");

    let polls = headset_card::polls();
    ui.headset_busy.set(true);
    assert!(!headset_card::poll_with(&ui, read_on), "not while writing");
    ui.headset_busy.set(false);
    headset_card::set_dragging(true);
    assert!(!headset_card::poll_with(&ui, read_on), "not while dragging");
    headset_card::set_dragging(false);
    ui.rail_mouse.set_active(true);
    assert!(!headset_card::poll_with(&ui, read_on), "not on the other page");
    assert_eq!(headset_card::polls(), polls);
    close_window(&window);
}

/// A slider grabbed while a quiet check is already reading stays under the pointer.
fn headset_check_leaves_a_held_slider() {
    let (window, ui) = headset_window();
    let slider = named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap();
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    headset_card::set_dragging(true);
    slider.set_value(77.0);
    headset_done(&ui);
    // The read is over; anything it left for later would run within this.
    settle(100);
    assert_eq!(slider.value(), 77.0, "the value under the pointer stays");
    assert!(!ui.headset_busy.get(), "the check ended");
    headset_card::set_dragging(false);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    assert_eq!(slider.value(), 40.0, "the next check shows the headset's value");
    close_window(&window);
}

/// A slider moved, or "Vrati" confirmed, while a quiet check is reading: both are sent right after
/// it, once, and the old values just read do not move the slider back.
fn headset_check_loses_no_request() {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    let slider = named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap();
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    slider.set_value(77.0);
    headset_card::run(&ui, vec![g733::Change::Sidetone(77)]);
    assert!(headset_card::take_sent().is_empty(), "nothing goes out during the read");
    headset_done(&ui);
    assert_eq!(slider.value(), 77.0);
    assert_eq!(headset_card::take_sent(), ["[Sidetone(77)]"]);

    // "Vrati" replaces what waited before it; what was changed after it goes out after it.
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    headset_card::run(&ui, vec![g733::Change::Sidetone(10)]);
    headset_card::restore(&ui, first_copy());
    headset_card::run(&ui, vec![g733::Change::Sidetone(33)]);
    headset_done(&ui);
    // What waits must not go out yet; a wrong send would come within this.
    settle(100);
    assert_eq!(headset_card::take_sent(), ["vraćanje"]);
    // The end of that request (here: of the next check) sends what still waits.
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    assert_eq!(headset_card::take_sent(), ["[Sidetone(33)]"]);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    // Nothing may be sent a second time; it would come within this.
    settle(100);
    assert!(headset_card::take_sent().is_empty(), "sent once");
    close_window(&window);
}

/// Switched off, the grey page shows what the headset had last, not what it had at the start.
fn headset_off_keeps_the_last_values() {
    let (window, ui) = headset_window();
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert_eq!(headset_card::look(), (true, false));
    assert_eq!(named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap().value(), 40.0);
    close_window(&window);
}

/// Started a second time, the application shows the window it has and opens no other.
fn second_start_shows_the_open_window() {
    let app = adw::Application::builder().application_id("io.github.damirleko.LHubTest").flags(gtk::gio::ApplicationFlags::NON_UNIQUE).build();
    app.register(gtk::gio::Cancellable::NONE).unwrap();
    assert!(!crate::show_open_window(&app), "nothing open yet");
    let window = adw::ApplicationWindow::builder().application(&app).build();
    assert!(crate::show_open_window(&app));
    assert_eq!(app.windows().len(), 1);
    close_window(&window);
}

/// What `lhub --tab slusalice` asks of a window that is already open.
fn second_start_opens_the_asked_tab() {
    let ui = new_ui("mis");
    let tab = crate::tab_action(&ui);
    for (asked, shown) in [("slusalice", "slusalice"), ("mis", "mis"), ("slusalice", "slusalice"), ("x", "slusalice")] {
        tab.activate(Some(&asked.to_variant()));
        spin();
        assert_eq!(ui.stack.visible_child_name().as_deref(), Some(shown), "{asked}");
        assert_eq!(ui.rail_head.is_active(), shown == "slusalice", "{asked}");
        assert_eq!(ui.hs_restore.get_visible(), shown == "slusalice", "{asked}");
    }
}

/// While ratbagd holds values that did not reach the mouse, the page says so and nothing can be
/// confirmed; after the mouse is read again, the message goes.
fn unwritten_values_are_said_and_stop_writing() {
    let window = sized_window(1265, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    let mut m = sample_g502();
    m.unwritten = vec![1];
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(m), true);
    assert!(page_text(ui.result.upcast_ref()).contains("Odspoji miš"));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert!(rows.is_empty() && dialog_named(&d, "k-confirm-ok").is_none(), "only a message, no way to write");
    assert!(page_text(d.upcast_ref()).contains("Odspoji miš"));
    close_last();
    // Plugged in again and read: that message goes, but the lost changes are said.
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), true);
    let text = page_text(ui.result.upcast_ref());
    assert!(ui.result.is_visible() && text.contains("odbačene") && !text.contains("Odspoji miš"), "{text}");

    // The other way round, with changes waiting: both are said.
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    let mut m = sample_g502();
    m.unwritten = vec![1];
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(m), true);
    let text = page_text(ui.result.upcast_ref());
    assert!(text.contains("odbačene") && text.contains("Odspoji miš"), "{text}");

    // Nothing was waiting: the message simply goes.
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), true);
    assert!(!ui.result.is_visible());
    close_window(&window);
}

/// "Vrati" with a copy of the state the tests start from, in green.
fn first_copy() -> headset_card::Restore {
    let mut s = fake_state();
    for (_, l) in &mut s.lights {
        *l = g733::build_light(g733::EFFECT_STATIC, (0, 255, 0), 0, 0);
    }
    headset_card::Restore { dir: std::path::PathBuf::new(), lights_back: true, copy: s.as_changes() }
}

fn place(ui: &Rc<Ui>, key: &str) -> (i32, i32, i32, i32) {
    let b = mouse_named(ui, key).compute_bounds(&ui.window).unwrap();
    (b.x().round() as i32, b.y().round() as i32, b.width().round() as i32, b.height().round() as i32)
}

/// The warning about another profile comes and goes without moving anything.
fn profile_warning_moves_nothing() {
    for w in [1265, 400] {
        let window = sized_window(w, 860);
        let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
        window.present();
        settle_layout(&window);
        assert!(!ui.mouse.banner_visible());
        let keys = ["k-prof-0", "k-prof-4", "k-btn-0", "k-btn-6"];
        let before = keys.map(|k| place(&ui, k));
        mouse_named(&ui, "k-prof-1").downcast::<gtk::Button>().unwrap().emit_clicked();
        // A move would come with this layout; wait until it rests.
        settle_layout(&window);
        assert!(ui.mouse.banner_visible());
        assert_eq!(keys.map(|k| place(&ui, k)), before, "{w} px: nothing moved");
        close_window(&window);
    }
}

/// The cross and the check mark stand at the same place for every effect, and their
/// coming moves nothing.
fn apply_buttons_keep_their_place() {
    for w in [1265, 400] {
        let window = sized_window(w, 1000);
        let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
        window.present();
        settle_layout(&window);
        let keys = ["k-prof-0", "k-btn-0", "k-btn-6", "k-led-zone-0", "k-actions-slot"];
        let before = keys.map(|k| place(&ui, k));
        ui.edited.borrow_mut().as_mut().unwrap().profiles[3].report_rate = Some(500);
        mouse_card::refresh(&ui);
        // Here and below a move would come with the layout; wait until it rests.
        settle_layout(&window);
        assert!(ui.mouse.actions.is_visible());
        assert_eq!(keys.map(|k| place(&ui, k)), before, "{w} px: nothing moved");
        let slot = place(&ui, "k-actions-slot");
        let apply = place(&ui, "k-apply");
        assert_eq!(apply.0 + apply.2, slot.0 + slot.2, "{w} px: at the right end");
        for effect in ["off", "sun", "wave", "cyc"] {
            mouse_named(&ui, &format!("k-led-mode-{effect}")).downcast::<gtk::Button>().unwrap().emit_clicked();
            settle_layout(&window);
            let now = place(&ui, "k-apply");
            assert_eq!(now.0 + now.2, apply.0 + apply.2, "{w} px, {effect}: same right edge");
            if w >= crate::WIDE_FROM {
                assert_eq!(now.1, apply.1, "{effect}: same height");
            }
        }
        close_window(&window);
    }
}

/// A click on the zone already picked opens the colour picker; the third circle is gone.
fn picked_zone_opens_the_colour_picker() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    let asked = Rc::new(std::cell::RefCell::new(Vec::new()));
    let answer = Rc::new(std::cell::Cell::new(None));
    let (a, ans) = (asked.clone(), answer.clone());
    view::set_pick_hook(Some(Box::new(move |title, initial| {
        a.borrow_mut().push((title.to_string(), initial));
        ans.get()
    })));
    assert!(view::find_named(ui.mouse_page.upcast_ref(), "k-led-color").is_none());
    let old = ui.edited.borrow().as_ref().unwrap().profiles[3].leds[1].color;
    let zone = |i: u32| mouse_named(&ui, &format!("k-led-zone-{i}")).downcast::<gtk::Button>().unwrap();
    zone(0).emit_clicked();
    asked.borrow_mut().clear();
    answer.set(Some((1, 2, 3)));
    zone(1).emit_clicked();
    assert!(asked.borrow().is_empty(), "the first click only picks the zone");
    zone(1).emit_clicked();
    assert_eq!(*asked.borrow(), [(format!("Boja: {}", labels::g502_led_name(1)), old)]);
    let leds = ui.edited.borrow().as_ref().unwrap().profiles[3].leds.clone();
    assert_eq!(leds[1].color, (1, 2, 3));
    assert_ne!(leds[0].color, (1, 2, 3), "only that zone");
    view::set_pick_hook(None);
}

/// The open confirmation follows the window: made lower, the list scrolls and the buttons stay
/// inside; made higher again, it is as before, without an empty gap.
fn confirm_follows_window_size() {
    let window = sized_window(1265, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        for pi in [1usize, 3] {
            m.profiles[pi].report_rate = Some(500);
            m.profiles[pi].leds[0].color = (10, 200, 100);
            for (key, b) in (30..).zip(&mut m.profiles[pi].buttons[3..9]) {
                b.mapping = Mapping::Key(key);
            }
        }
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, _) = confirm_view::last().unwrap();
    let list = dialog_named(&d, "k-confirm-list").unwrap().downcast::<gtk::ScrolledWindow>().unwrap();
    let scrolls = || list.vadjustment().upper() > list.vadjustment().page_size() + 1.0;
    let full = list.height();
    assert!(!scrolls(), "all of it fits at first");
    for (w, h, fits) in [(1265, 560, false), (1265, 1000, true), (400, 860, false), (1265, 1000, true)] {
        window.set_default_size(w, h);
        wait_for("the asked size", || (window.width(), window.height()) == (w, h));
        settle_layout(&window);
        assert_eq!((window.width(), window.height()), (w, h), "window has the asked size");
        for key in ["k-confirm-ok", "k-confirm-cancel", "k-confirm-uses"] {
            assert!(inside(&dialog_named(&d, key).unwrap(), &window), "{w}x{h}: {key} visible");
        }
        if h < 600 {
            assert!(scrolls(), "{w}x{h}: the list scrolls");
        }
        // The tiles follow the window's width: nothing sticks out of a narrow one.
        let width = d.child().unwrap().measure(gtk::Orientation::Horizontal, -1).0;
        assert!(width <= w, "{w}x{h}: the window's content needs {width} px");
        if fits {
            assert!(!scrolls(), "{w}x{h}: fits again");
            assert_eq!(list.height(), full, "{w}x{h}: no empty gap");
        }
    }
    close_last();
    close_window(&window);
}

/// The scroll bar, also in its wide form under the pointer, never lies over the check mark.
fn scrollbar_stays_off_the_buttons(w: i32, h: i32) {
    let window = sized_window(w, h);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[3].report_rate = Some(500);
    mouse_card::refresh(&ui);
    window.present();
    settle_layout(&window);
    let bar = ui.mouse_scroll.vscrollbar();
    bar.add_css_class("hovering");
    // The bar widens with an animation; the check mark must stay clear of it all the way, so
    // the whole of it is waited out.
    settle(400);
    let b = bar.compute_bounds(&window).unwrap();
    let apply = place(&ui, "k-apply");
    assert!((apply.0 + apply.2) as f32 <= b.x() + 0.5, "{w}x{h}: check mark ends at {}, scroll bar starts at {}", apply.0 + apply.2, b.x());
    close_window(&window);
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

fn colour_then_effect_keeps_both() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    let zone = 0;
    let old = fake_state().light(zone).unwrap().clone();
    let effect = if old.effect == g733::EFFECT_BREATHE { g733::EFFECT_STATIC } else { g733::EFFECT_BREATHE };
    let want = old.with_color((255, 0, 0)).with_effect(effect);
    view::set_pick_hook(Some(Box::new(|_, _| Some((255, 0, 0)))));
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    named(&ui, &format!("k-hs-picker-{zone}")).downcast::<gtk::Button>().unwrap().emit_clicked();
    named(&ui, &format!("k-hs-effect-{zone}-{effect}")).downcast::<gtk::Button>().unwrap().emit_clicked();
    headset_done(&ui);
    view::set_pick_hook(None);
    let sent = headset_card::take_sent().join(" ");
    close_window(&window);
    let last = format!("{:?}", g733::Change::Light { zone, light: want, persist: false });
    if sent.ends_with(&format!("{last}]")) { Ok(()) } else { Err(format!("zadnje poslano nije crvena s novim efektom:\n  poslano {sent}\n  treba {last}")) }
}

fn back_to_the_old_value_is_sent() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    for key in ["k-autooff-15", "k-autooff-30"] {
        named(&ui, key).downcast::<gtk::Button>().unwrap().emit_clicked();
    }
    headset_done(&ui);
    // "Nothing sent" also passes: give a wrong send time to show.
    settle(100);
    let sent = headset_card::take_sent().join(" ");
    close_window(&window);
    if sent.is_empty() || sent.ends_with("AutoOff(30)]") { Ok(()) } else { Err(format!("slušalice ostaju na 15 umjesto 30, poslano {sent}")) }
}

fn check(ok: bool, why: impl Into<String>) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn end_of_a_write_leaves_a_held_slider() -> Result<(), String> {
    let (window, ui) = headset_window();
    let slider = named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap();
    headset_card::set_dragging(true);
    slider.set_value(77.0);
    // What the end of a write does: the state read back is shown.
    headset_card::render(&ui);
    let v = slider.value();
    headset_card::set_dragging(false);
    close_window(&window);
    check(v == 77.0, format!("klizač pod pokazivačem skoči sa 77 na {v}"))
}

fn restore_error_stays_when_back_on() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::show_test_error(&ui, "Vraćanje je stalo.");
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    let text = page_text(ui.hs_page.upcast_ref());
    close_window(&window);
    check(text.contains("Vraćanje je stalo."), "poruka nestane bez klika")
}

fn off_and_on_keeps_the_colour() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    // The strips breathe in red at 40 % and 8 s; then off, steady and breathing again.
    let red = g733::build_light(g733::EFFECT_BREATHE, (255, 0, 0), 40, 8000);
    let mut s = fake_state();
    s.lights[0].1 = red.clone();
    let zone = s.lights[0].0;
    *ui.g733.borrow_mut() = Some(Ok(s));
    headset_card::render(&ui);
    ui.headset_busy.set(true);
    for e in [g733::EFFECT_OFF, g733::EFFECT_STATIC, g733::EFFECT_OFF, g733::EFFECT_BREATHE] {
        named(&ui, &format!("k-hs-effect-{zone}-{e}")).downcast::<gtk::Button>().unwrap().emit_clicked();
    }
    ui.headset_busy.set(false);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    let sent = headset_card::take_sent().join(" ");
    close_window(&window);
    let steady = format!("{:?}", g733::build_light(g733::EFFECT_STATIC, (255, 0, 0), 0, 0));
    check(sent.contains(&steady) && sent.ends_with(&format!("{:?}, persist: false }}]", red)), format!("poslano {sent}"))
}

/// The disk button stays when one of the zones was not stored.
fn save_stays_when_a_zone_failed() -> Result<(), String> {
    let (window, ui) = headset_window();
    let s = fake_state();
    let store: Vec<g733::Change> =
        s.lights.iter().map(|(z, l)| g733::Change::Light { zone: *z, light: l.clone(), persist: true }).collect();
    let good = g733::Outcome::default();
    let bad = g733::Outcome { error: Some("ne".into()), ..Default::default() };
    headset_card::lights_written(&ui, &store, &[good.clone(), bad]);
    let half = headset_card::save_visible();
    headset_card::lights_written(&ui, &store, std::slice::from_ref(&good));
    let gone = headset_card::save_visible();
    headset_card::lights_written(&ui, &store, &[good.clone(), good]);
    let all = headset_card::save_visible();
    // Changed and stored in one go: the last thing done to each zone counts.
    let mut mixed = store.clone();
    mixed.insert(0, g733::Change::Light { zone: s.lights[0].0, light: s.lights[0].1.clone(), persist: false });
    headset_card::lights_written(&ui, &mixed, &vec![g733::Outcome::default(); mixed.len()]);
    let all = all || headset_card::save_visible();
    close_window(&window);
    check(half && gone && !all, format!("druga zona nije uspjela: {half}, slušalice ugašene: {gone}, sve spremljeno: {all}"))
}

/// "Bas" is being written while another band is held: letting it go keeps "Bas", with that band.
fn one_band_keeps_the_curve_being_written() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    headset_card::hold_sending(&ui, vec![g733::Change::Eq(vec![7, 6, 4, 2, 0, 0, 0, 0, 0, 0])]);
    headset_card::set_band(&ui, None, 5, 3.0);
    // That write ends (here without a new state): what waited goes out, nothing stays behind.
    headset_card::finish(&ui, true);
    let sent = headset_card::take_sent().join(" ");
    headset_card::set_band(&ui, None, 0, 1.0);
    let after = headset_card::take_sent().join(" ");
    close_window(&window);
    check(sent == "[Eq([7, 6, 4, 2, 0, 3, 0, 0, 0, 0])]" && after == "[Eq([1, -3, -2, -1, 0, 2, 4, 5, 4, 2])]", format!("poslano {sent}, poslije {after}"))
}

/// The disk button during "Vrati" stores what the copy brings back, not the old lighting.
fn storing_during_a_restore_stores_the_copy() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    ui.headset_busy.set(true);
    headset_card::restore(&ui, first_copy());
    named(&ui, "k-hs-save").downcast::<gtk::Button>().unwrap().emit_clicked();
    ui.headset_busy.set(false);
    headset_card::finish(&ui, true); // sends "Vrati"
    headset_card::finish(&ui, true); // and then what waited
    let sent = headset_card::take_sent();
    close_window(&window);
    check(sent.len() == 2 && sent[0] == "vraćanje" && sent[1].matches("params: [0, 255, 0, ").count() == 2 && sent[1].matches("persist: true").count() == 2, format!("{sent:?}"))
}

fn earlier_error_stays_behind_what_waited() -> Result<(), String> {
    let (window, ui) = headset_window();
    let text = |ui: &Rc<Ui>| page_text(ui.hs_result.upcast_ref());
    let off = g733::Outcome { error: Some("Slušalice su ugašene.".into()), offline: true, ..Default::default() };
    headset_card::show_test_error(&ui, "Vraćanje je stalo.");
    headset_card::show_outcomes(&ui, std::slice::from_ref(&off), false, true);
    let both = text(&ui);
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    let kept = text(&ui);
    // Only "they are off": goes by itself. A success on its own takes the old error away.
    headset_card::show_test_success(&ui);
    let gone = !ui.hs_result.is_visible();
    headset_card::show_outcomes(&ui, &[off], false, false);
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    let off_gone = !ui.hs_result.is_visible();
    close_window(&window);
    check(both.contains("stalo") && both.contains("ugašene") && kept.contains("stalo") && gone && off_gone, format!("{both} / {kept} / {gone} / {off_gone}"))
}

/// Started again while the closed window waits for a write: the window is back and stays.
fn started_again_while_closing_stays_open() -> Result<(), String> {
    let (window, ui) = headset_window();
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    window.close();
    settle(30);
    let hidden = !window.is_visible();
    window.present();
    headset_done(&ui);
    // The window must stay: a wrong close comes from a 50 ms timer, so several of them pass.
    settle(200);
    let open = window.is_visible() && gtk::Window::list_toplevels().iter().any(|w| w == window.upcast_ref::<gtk::Widget>());
    close_window(&window);
    check(hidden && open, format!("skriven: {hidden}, opet otvoren: {open}"))
}

fn wheel_does_not_move_headset_sliders() -> Result<(), String> {
    let (window, ui) = headset_window();
    let mut with_wheel = Vec::new();
    for key in ["k-sidetone", "k-eq-0", "k-hs-bright-0"] {
        let all = named(&ui, key).observe_controllers();
        if (0..all.n_items()).any(|i| all.item(i).is_some_and(|c| c.is::<gtk::EventControllerScroll>())) {
            with_wheel.push(key);
        }
    }
    close_window(&window);
    check(with_wheel.is_empty(), format!("kotačić pomiče {with_wheel:?}"))
}

/// Closed during a write, the window goes at once, but is destroyed only when all is sent.
fn closing_waits_for_the_write() -> Result<(), String> {
    let (window, ui) = headset_window();
    headset_card::take_sent();
    let open = || gtk::Window::list_toplevels().iter().any(|w| w == window.upcast_ref::<gtk::Widget>());
    assert!(headset_card::poll_with(&ui, read_on_slowly));
    headset_card::run(&ui, vec![g733::Change::Sidetone(77)]);
    window.close();
    // Still there after the closing timer (50 ms) has had its turn.
    settle(50);
    let hidden = !window.is_visible() && open();
    let mut early = false;
    wait_for("the window to be destroyed", || {
        early |= !open() && ui.headset_busy.get();
        !open()
    });
    let sent = headset_card::take_sent();
    check(hidden && !early && !open() && sent == ["[Sidetone(77)]"], format!("skriven: {hidden}, prerano: {early}, zatvoren: {}, poslano: {sent:?}", !open()))
}

/// A level switched on here but not written yet cannot be made the one in use.
fn level_not_on_the_mouse_cannot_be_used() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 2, level: 0 }), Some(2));
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        lhub::levels::set_enabled(&mut m.profiles[2], 1, true).unwrap();
    }
    ui.open_level.set(Some(1));
    mouse_card::refresh(&ui);
    check(!mouse_named(&ui, "k-set-active").is_sensitive(), "može se postaviti kao aktivna")
}

/// When nothing was sent, the collected changes stay; after a tried write they go.
fn changes_stay_when_nothing_was_sent() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    let mut out = edit::Outcome { error: Some("Ništa nije zapisano.".into()), ..Default::default() };
    mouse_card::finish_job(&ui, &out, MouseStatus::Ready(sample_g502()));
    let kept = ui.has_changes();
    // The reason stays also when the mouse changed and the changes had to go.
    let mut other = sample_g502();
    other.profiles[2].report_rate = Some(125);
    mouse_card::finish_job(&ui, &out, MouseStatus::Ready(other));
    let text = page_text(ui.result.upcast_ref());
    check(text.contains("Ništa nije zapisano.") && text.contains("odbačene"), format!("razlog nestane: {text}"))?;
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    out.wrote = true;
    mouse_card::finish_job(&ui, &out, MouseStatus::Ready(sample_g502()));
    check(kept && !ui.has_changes(), format!("sačuvane: {kept}"))
}

/// The first direct read of the mouse fails, a later one works: the warning about the other
/// profile still comes.
fn warning_comes_when_the_first_live_read_failed() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Unknown("proba".into()), None);
    mouse_card::set_live(&ui, LiveState::Known(Live { profile: 3, level: 1 }));
    spin();
    check(ui.mouse.banner_visible(), "nema trake o drugom profilu")
}

/// Unwritten changes wait while the mouse is away and come back with it.
fn changes_wait_for_an_unplugged_mouse() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    mouse_card::set_mouse_status(&ui, MouseStatus::NotConnected, true);
    spin();
    let text = page_text(ui.result.upcast_ref());
    let offered = ui.mouse.actions.get_visible();
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), true);
    spin();
    let back = ui.has_changes() && ui.mouse.actions.get_visible() && !ui.result.get_visible();
    check(
        text.contains("Spoji miš, promjene čekaju") && !offered && back,
        format!("poruka {text:?}, gumbi bez miša: {offered}, vraćene: {back}"),
    )
}

/// The same mouse under another device path (another hidraw number) is not a changed mouse.
fn new_device_path_keeps_changes() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    let mut moved = sample_g502();
    moved.path = "/x/device/hidraw7".into();
    for p in &mut moved.profiles {
        p.path = format!("/x/profile/hidraw7/p{}", p.index);
    }
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(moved), true);
    let path = ui.edited.borrow().as_ref().map(|m| m.profiles[1].path.clone());
    check(ui.has_changes() && path.as_deref() == Some("/x/profile/hidraw7/p1"), format!("izmjene {}, putanja {path:?}", ui.has_changes()))
}

fn restore_dialog_text(ui: &Rc<Ui>) -> String {
    let before = confirm_view::last().map(|l| l.0);
    mouse_card::on_restore(ui);
    settle(100);
    let text = match confirm_view::last() {
        Some((d, _)) if Some(&d) != before.as_ref() => page_text(d.upcast_ref()),
        _ => String::new(),
    };
    close_last();
    text
}

/// "Vrati prvu kopiju" from an old message while a write runs, or with the mouse away, says so.
fn restore_says_why_it_cannot() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.busy.set(true);
    let busy = restore_dialog_text(&ui);
    ui.busy.set(false);
    mouse_card::set_mouse_status(&ui, MouseStatus::NotConnected, true);
    let gone = restore_dialog_text(&ui);
    check(busy.contains("Zauzeto") && gone.contains("Spoji miš"), format!("zauzet: {busy:?}, odspojen: {gone:?}"))
}

/// F5 under an open confirmation does not start a read, whose end would free a later write.
fn reading_again_waits_for_an_open_dialog() -> Result<(), String> {
    let window = sized_window(1265, 1000);
    let ui = mouse_ui_with(window.clone(), LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    window.present();
    settle_layout(&window);
    ui.edited.borrow_mut().as_mut().unwrap().profiles[1].report_rate = Some(500);
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    crate::reload_mouse(ui.clone());
    let started = ui.busy.get();
    // A read that did start is let finish.
    wait_for("the mouse to be read", || !ui.busy.get());
    close_last();
    close_window(&window);
    check(!started, "čitanje krene ispod otvorene potvrde")
}

fn controls_wait_while_the_mouse_is_written() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.busy.set(true);
    mouse_card::refresh(&ui);
    let open: Vec<&str> = ["k-rate", "k-dpi-scale", "k-dpi-value", "k-lvl-def", "k-lvl-off", "k-led-mode-sun", "k-led-zone-0", "k-btn-6"].into_iter().filter(|k| mouse_named(&ui, k).is_sensitive()).collect();
    check(open.is_empty(), format!("i dok zapis traje može se mijenjati: {open:?}"))
}

fn g_key_then_f5_keeps_changes() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[3].report_rate = Some(500);
    *ui.live.borrow_mut() = LiveState::Known(Live { profile: 3, level: 2 });
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), false);
    check(ui.has_changes(), "nezapisana izmjena nestane")
}
