use super::*;

use lhub::art::{self, Look};
use lhub::confirm;
use lhub::fake::{g502_supported_dpi, FakeRatbag};
use lhub::mouse;
use lhub::onboard::{HidppMouse, LiveMouse};

/// Giving a button a keyboard key tells how it is sent (now in the tile's tooltip) without
/// changing the size of the buttons part.
pub(super) fn key_action_does_not_move_the_layout() {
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

/// A list has a checkmark right before the current choice, in the app font.
pub(super) fn dropdown_check_follows_choice() {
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

/// The success line may wrap, but is never cut with "…".
pub(super) fn toast_wraps_without_cutting() {
    let t = view::Toast::new();
    assert!(t.label.wraps());
    assert_eq!(t.label.ellipsize(), gtk::pango::EllipsizeMode::None);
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

// ---------------------------------------------------------------------------
// The profile and level the mouse really uses
// ---------------------------------------------------------------------------

/// G8 pressed on the mouse: the marks move; unwritten changes, the controls and the open list stay.
pub(super) fn g_key_moves_only_the_marks() {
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
pub(super) fn shows_profile_4_when_ratbagd_says_2() {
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
    assert_eq!(ui.mouse.banner_text(), "Uređuješ profil 2, a miš koristi profil 4. Promjenu ćeš osjetiti kad prebaciš miš na profil 2.");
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
pub(super) fn colour_in_another_profile_names_both() {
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
pub(super) fn unknown_live_marks_nothing() {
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

/// DPI value, "zadana" and switching a level on change the existing controls.
pub(super) fn dpi_controls_change_in_place() {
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
pub(super) fn dpi_value_stays_put_and_lists_open_on_the_value(w: i32) {
    let (window, ui) = shown_mouse_ui(w, 1000, LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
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
    let lv = widgets(popover.upcast_ref()).into_iter().find_map(|w| w.downcast::<gtk::ListView>().ok()).unwrap();
    let adj = lv.vadjustment().unwrap();
    let n = list.model().unwrap().n_items();
    let want = view::centred(list.selected(), n, adj.upper(), adj.page_size());
    assert!((adj.value() - want).abs() < 2.0, "{w} px: centred on 2400 ({} vs {want})", adj.value());
    popover.popdown();
    close_window(&window);
}

// ---------------------------------------------------------------------------
// The pictures' look
// ---------------------------------------------------------------------------

/// The edited profile (white ring) and the one the mouse uses (blue dot) are told
/// apart; the circles take the profiles' lighting colours; a click only opens the profile.
pub(super) fn profile_circles_mark_edited_and_used() {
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
pub(super) fn dpi_scale_offers_only_mouse_values() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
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
pub(super) fn apply_and_discard_only_with_changes() {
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

/// Widest child allocation vs. the visible width: nothing may stick out on the right.
fn sticks_out(scroll: &gtk::ScrolledWindow) -> f64 {
    let adj = scroll.hadjustment();
    adj.upper() - adj.page_size()
}

/// The pictures' layout from 1000 px, a grid of icons without the drawing below it,
/// nothing cut at 400 px, and the drawing smaller in a low window.
pub(super) fn layout_follows_window_size() {
    let mut scales = Vec::new();
    for (w, h, wide) in [(1265, 691, true), (1265, 1392, true), (1010, 800, true), (999, 800, false), (400, 860, false)] {
        let window = sized_window(w, h);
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
        assert_eq!(
            (b.x(), b.y(), b.width(), b.height()),
            (0.0, 0.0, window.width() as f32, window.height() as f32),
            "{w}x{h}: panel fills the window"
        );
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
pub(super) fn icons_are_named() {
    let ui = mouse_ui(LiveState::Known(Live { profile: 1, level: 1 }), Some(1));
    assert_eq!(tip(&mouse_named(&ui, "k-btn-6")), "Tipka G7: DPI dolje");
    assert_eq!(tip(&mouse_named(&ui, "k-btn-0")), "Lijeva tipka: Lijevi klik");
    assert_eq!(tip(ui.rail_head.upcast_ref()), "Slušalice G733");
    assert!(tip(ui.restore.upcast_ref()).starts_with("Vrati prvu kopiju miša"));
    for key in ["k-led-mode-off", "k-led-mode-sun", "k-led-mode-wave", "k-led-mode-cyc", "k-lvl-def", "k-lvl-off", "k-rate"] {
        assert!(!tip(&mouse_named(&ui, key)).is_empty(), "{key} has a tooltip");
    }
}

/// Profile 4, level 2 (2950, not on libratbag's list) is marked, cannot be
/// dragged, typed or switched off until "Otključaj" in its row; after that it can.
pub(super) fn special_value_is_locked_until_unlocked() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 1, level: 1 }), Some(3));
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

/// Started a second time, the application shows the window it has and opens no other.
pub(super) fn second_start_shows_the_open_window() {
    let app =
        adw::Application::builder().application_id("io.github.damirleko.LHubTest").flags(gtk::gio::ApplicationFlags::NON_UNIQUE).build();
    app.register(gtk::gio::Cancellable::NONE).unwrap();
    assert!(!crate::show_open_window(&app), "nothing open yet");
    let window = adw::ApplicationWindow::builder().application(&app).build();
    assert!(crate::show_open_window(&app));
    assert_eq!(app.windows().len(), 1);
    close_window(&window);
}

/// What `lhub --tab slusalice` asks of a window that is already open.
pub(super) fn second_start_opens_the_asked_tab() {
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
pub(super) fn unwritten_values_are_said_and_stop_writing() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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

fn place(ui: &Rc<Ui>, key: &str) -> (i32, i32, i32, i32) {
    let b = mouse_named(ui, key).compute_bounds(&ui.window).unwrap();
    (b.x().round() as i32, b.y().round() as i32, b.width().round() as i32, b.height().round() as i32)
}

/// The warning about another profile comes and goes without moving anything.
pub(super) fn profile_warning_moves_nothing() {
    for w in [1265, 400] {
        let (window, ui) = shown_mouse_ui(w, 860, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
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
pub(super) fn apply_buttons_keep_their_place() {
    for w in [1265, 400] {
        let (window, ui) = shown_mouse_ui(w, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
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
pub(super) fn picked_zone_opens_the_colour_picker() {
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

/// The scroll bar, also in its wide form under the pointer, never lies over the check mark.
pub(super) fn scrollbar_stays_off_the_buttons(w: i32, h: i32) {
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

/// A level switched on here but not written yet cannot be made the one in use.
pub(super) fn level_not_on_the_mouse_cannot_be_used() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 2, level: 0 }), Some(2));
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        lhub::levels::set_enabled(&mut m.profiles[2], 1, true).unwrap();
    }
    ui.open_level.set(Some(1));
    mouse_card::refresh(&ui);
    check(!mouse_named(&ui, "k-set-active").is_sensitive(), "može se postaviti kao aktivna")
}

/// When nothing was sent, the collected changes stay; after a tried write they go.
pub(super) fn changes_stay_when_nothing_was_sent() -> Result<(), String> {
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
pub(super) fn warning_comes_when_the_first_live_read_failed() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Unknown("proba".into()), None);
    mouse_card::set_live(&ui, LiveState::Known(Live { profile: 3, level: 1 }));
    spin();
    check(ui.mouse.banner_visible(), "nema trake o drugom profilu")
}

/// Unwritten changes wait while the mouse is away and come back with it.
pub(super) fn changes_wait_for_an_unplugged_mouse() -> Result<(), String> {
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
pub(super) fn new_device_path_keeps_changes() -> Result<(), String> {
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

pub(super) fn controls_wait_while_the_mouse_is_written() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.busy.set(true);
    mouse_card::refresh(&ui);
    let open: Vec<&str> = ["k-rate", "k-dpi-scale", "k-dpi-value", "k-lvl-def", "k-lvl-off", "k-led-mode-sun", "k-led-zone-0", "k-btn-6"]
        .into_iter()
        .filter(|k| mouse_named(&ui, k).is_sensitive())
        .collect();
    check(open.is_empty(), format!("i dok zapis traje može se mijenjati: {open:?}"))
}

pub(super) fn g_key_then_f5_keeps_changes() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    ui.edited.borrow_mut().as_mut().unwrap().profiles[3].report_rate = Some(500);
    *ui.live.borrow_mut() = LiveState::Known(Live { profile: 3, level: 2 });
    mouse_card::set_mouse_status(&ui, MouseStatus::Ready(sample_g502()), false);
    check(ui.has_changes(), "nezapisana izmjena nestane")
}
