use super::*;

/// After a headset write the page is rebuilt; focus and scroll position stay.
pub(super) fn headset_keeps_focus_and_position() {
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
pub(super) fn success_line_goes_when_headset_is_off() {
    let ui = new_ui("slusalice");
    ui.hs_toast.show("Zapisano i provjereno: slušalice javljaju isto.");
    assert!(ui.hs_toast.visible_text().is_some());
    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    assert_eq!(ui.hs_toast.visible_text(), None);
}

/// In a low window (real size, real layout), changing a colour, the sidetone
/// slider or auto power-off keeps the page where it was, and the controls are not rebuilt.
pub(super) fn headset_stays_put_in_low_window(w: i32, h: i32) {
    // Not resizable: Hyprland then floats it at exactly this size (as for screenshots).
    let window = sized_window(w, h);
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

/// A successful write removes an old red error.
pub(super) fn success_clears_old_error() {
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

/// The disk button only after a lighting change that is not stored yet.
pub(super) fn save_only_after_light_change() {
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
pub(super) fn headset_off_is_grey_and_disabled() {
    let ui = new_ui("slusalice");
    *ui.headset.borrow_mut() =
        Some(HeadsetStatus::Ready(Headset { capabilities: vec![], battery: Battery::Level { percent: 77, charging: false } }));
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
    bytes.as_chunks::<4>().0.iter().filter(|p| p[0].abs_diff(0x61) < 8 && p[1].abs_diff(0xD6) < 8 && p[2] > 0xF7 && p[3] > 0xF7).count()
}

/// The equalizer's bars are drawn by the app, not by the theme: they must fade with the rest.
pub(super) fn headset_off_greys_the_equalizer() {
    let (window, ui) = headset_window();
    assert!(blue_pixels(&window, &named(&ui, "hs-eq")) > 0, "on: blue bars");
    *ui.g733.borrow_mut() = Some(Err(ReadError::Offline("ne odgovaraju".into())));
    headset_card::render(&ui);
    settle_layout(&window);
    assert_eq!(blue_pixels(&window, &named(&ui, "hs-eq")), 0, "off: no bright blue left");
    close_window(&window);
}

/// The other sliders of the page keep the focus while their value is being written.
pub(super) fn other_headset_sliders_keep_focus_while_writing() {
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
pub(super) fn my_eq_that_cannot_be_saved_is_said() {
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

/// A read slow enough that a slider can be grabbed while it runs.
fn read_on_slowly() -> (HeadsetStatus, Result<g733::G733State, ReadError>) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    read_on()
}

/// The quiet check greys the page when the headset goes off, loads the settings when
/// it is back, and never reads during a write, a drag or while another page is open.
pub(super) fn headset_check_sees_off_and_on() {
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
pub(super) fn headset_check_leaves_a_held_slider() {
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
pub(super) fn headset_check_loses_no_request() {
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
pub(super) fn headset_off_keeps_the_last_values() {
    let (window, ui) = headset_window();
    assert!(headset_card::poll_with(&ui, read_on));
    headset_done(&ui);
    assert!(headset_card::poll_with(&ui, read_off));
    headset_done(&ui);
    assert_eq!(headset_card::look(), (true, false));
    assert_eq!(named(&ui, "k-sidetone").downcast::<gtk::Scale>().unwrap().value(), 40.0);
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

pub(super) fn colour_then_effect_keeps_both() -> Result<(), String> {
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
    if sent.ends_with(&format!("{last}]")) {
        Ok(())
    } else {
        Err(format!("zadnje poslano nije crvena s novim efektom:\n  poslano {sent}\n  treba {last}"))
    }
}

pub(super) fn back_to_the_old_value_is_sent() -> Result<(), String> {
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
    if sent.is_empty() || sent.ends_with("AutoOff(30)]") {
        Ok(())
    } else {
        Err(format!("slušalice ostaju na 15 umjesto 30, poslano {sent}"))
    }
}

pub(super) fn end_of_a_write_leaves_a_held_slider() -> Result<(), String> {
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

pub(super) fn restore_error_stays_when_back_on() -> Result<(), String> {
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

pub(super) fn off_and_on_keeps_the_colour() -> Result<(), String> {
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
pub(super) fn save_stays_when_a_zone_failed() -> Result<(), String> {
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
pub(super) fn one_band_keeps_the_curve_being_written() -> Result<(), String> {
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
    check(
        sent == "[Eq([7, 6, 4, 2, 0, 3, 0, 0, 0, 0])]" && after == "[Eq([1, -3, -2, -1, 0, 2, 4, 5, 4, 2])]",
        format!("poslano {sent}, poslije {after}"),
    )
}

/// The disk button during "Vrati" stores what the copy brings back, not the old lighting.
pub(super) fn storing_during_a_restore_stores_the_copy() -> Result<(), String> {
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
    check(
        sent.len() == 2
            && sent[0] == "vraćanje"
            && sent[1].matches("params: [0, 255, 0, ").count() == 2
            && sent[1].matches("persist: true").count() == 2,
        format!("{sent:?}"),
    )
}

pub(super) fn earlier_error_stays_behind_what_waited() -> Result<(), String> {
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
    check(
        both.contains("stalo") && both.contains("ugašene") && kept.contains("stalo") && gone && off_gone,
        format!("{both} / {kept} / {gone} / {off_gone}"),
    )
}

/// Started again while the closed window waits for a write: the window is back and stays.
pub(super) fn started_again_while_closing_stays_open() -> Result<(), String> {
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

pub(super) fn wheel_does_not_move_headset_sliders() -> Result<(), String> {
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
pub(super) fn closing_waits_for_the_write() -> Result<(), String> {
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
    check(
        hidden && !early && !open() && sent == ["[Sidetone(77)]"],
        format!("skriven: {hidden}, prerano: {early}, zatvoren: {}, poslano: {sent:?}", !open()),
    )
}
