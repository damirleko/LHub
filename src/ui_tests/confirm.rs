use super::*;

fn inside(w: &gtk::Widget, window: &adw::ApplicationWindow) -> bool {
    let Some(b) = w.compute_bounds(window) else { return false };
    let (ww, wh) = (window.width() as f32, window.height() as f32);
    b.x() >= -0.5 && b.y() >= -0.5 && b.x() + b.width() <= ww + 0.5 && b.y() + b.height() <= wh + 0.5
}

/// The window of izgled/potvrda.png (left): profile circle → mouse, one row
/// per change, colours as circles with their code in the tooltip, a cross and "Zapiši".
pub(super) fn confirm_window_follows_the_picture(w: i32, h: i32) {
    let (window, ui) = shown_mouse_ui(w, h, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    if let Some(m) = ui.edited.borrow_mut().as_mut() {
        m.profiles[3].leds[0].color = (0xE0, 0x1B, 0x24);
        m.profiles[3].leds[1].color = (0xC0, 0x1C, 0x28);
    }
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().expect("the confirmation opened");
    assert_eq!(
        d.root().map(|r| r.upcast::<gtk::Widget>()),
        Some(window.clone().upcast()),
        "{w} px: inside the app window, not a window of its own"
    );
    // Every change is one row, with the whole sentence for screen readers.
    let sentences: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
    assert_eq!(sentences, ["Logo: iz #FFDC00 u #E01B24", "Crtice: iz #FFDC00 u #C01C28"]);
    for (row, _) in &rows {
        assert!(row.is_ancestor(&d), "row is in the window");
    }
    let all = widgets(d.upcast_ref());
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
pub(super) fn confirm_shows_warnings() {
    let (window, ui) = shown_mouse_ui(1265, 900, LiveState::Known(Live { profile: 3, level: 1 }), Some(0));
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
    let all = widgets(d.upcast_ref());
    assert!(
        all.iter().any(|x| x.has_css_class("cprofile") && x.tooltip_text().is_some_and(|t| t == "Profil 1")),
        "the written profile is named"
    );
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
pub(super) fn restore_uses_the_same_window() {
    let (window, ui) = shown_mouse_ui(1265, 860, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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
pub(super) fn long_list_scrolls_buttons_stay(w: i32, h: i32) {
    let (window, ui) = shown_mouse_ui(w, h, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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
    let all = widgets(d.upcast_ref());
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
pub(super) fn confirm_tiles_in_a_row(w: i32, changes: usize, cols: usize) {
    let (window, ui) = shown_mouse_ui(w, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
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
pub(super) fn long_shortcuts_stay_inside(w: i32, h: i32) {
    use lhub::keys::combo_macro;
    let (ctrl, shift, alt) = (29, 42, 56);
    for changes in [2, 5] {
        let (window, ui) = shown_mouse_ui(w, h, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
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
        let all = widgets(d.upcast_ref());
        let shortcuts: Vec<gtk::Label> =
            all.iter().filter_map(|x| x.downcast_ref::<gtk::Label>()).filter(|l| l.has_css_class("ctext")).cloned().collect();
        assert_eq!(shortcuts.len(), 2 * changes);
        for l in shortcuts {
            assert!(l.text().starts_with("Ctrl+") && !l.layout().is_ellipsized(), "whole: {}", l.text());
            // Lines break only between keys, never inside a key's name.
            let text = l.text();
            for line in l.layout().lines_readonly() {
                let at = line.start_index() as usize;
                assert!(
                    at == 0 || text[at..].starts_with('+') || text[..at].ends_with('+'),
                    "{w} px: {text} broken before '{}'",
                    &text[at..]
                );
            }
            let (text_w, text_h) = l.layout().pixel_size();
            assert!(
                text_w <= l.width() && text_h <= l.height(),
                "{w} px: {} is cut ({text_w}x{text_h} in {}x{})",
                l.text(),
                l.width(),
                l.height()
            );
        }
        close_last();
        close_window(&window);
    }
}

/// The confirmation for one button of profile 4 going from `old` to `new`.
fn confirm_one_button(w: i32, h: i32, old: Mapping, new: Mapping) -> (adw::ApplicationWindow, adw::Dialog, Vec<(gtk::Box, String)>) {
    let (window, ui) = shown_mouse_ui(w, h, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
    ui.base.borrow_mut().as_mut().unwrap().profiles[3].buttons[3].mapping = old;
    ui.edited.borrow_mut().as_mut().unwrap().profiles[3].buttons[3].mapping = new;
    mouse_card::on_apply(&ui);
    settle_layout(&window);
    let (d, rows) = confirm_view::last().unwrap();
    assert_eq!(rows.len(), 1);
    (window, d, rows)
}

/// An icon above or under a long shortcut keeps its own small box, not the shortcut's width.
pub(super) fn icon_beside_a_long_shortcut_keeps_its_box() {
    let shortcut = lhub::keys::combo_macro(&[29, 42], 20);
    for (old, new) in [(Mapping::None, shortcut.clone()), (shortcut.clone(), Mapping::None)] {
        let (window, d, _) = confirm_one_button(1265, 1000, old, new);
        let all = widgets(d.upcast_ref());
        let icon = all.iter().find(|x| x.has_css_class("cval")).expect("one side is an icon");
        assert!(icon.width() <= 50, "the icon's box is {} px wide", icon.width());
        close_last();
        close_window(&window);
    }
}

/// Two texts of eight characters ("PageDown" and "Ctrl+F12") fit a narrow window too.
pub(super) fn two_middling_texts_stay_inside() {
    let (window, d, rows) = confirm_one_button(400, 860, Mapping::Key(109), lhub::keys::combo_macro(&[29], 88));
    assert!(rows[0].1.contains("PageDown") && rows[0].1.contains("Ctrl+F12"), "{}", rows[0].1);
    assert_fits(&d, &window, &rows);
    close_last();
    close_window(&window);
}

/// Five-digit values do not fit three tiles in a row: two then.
pub(super) fn wide_values_take_two_columns() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(3));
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
pub(super) fn top_circle_follows_a_resize() {
    let (window, ui) = shown_mouse_ui(1265, 420, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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
    let all = widgets(d.upcast_ref());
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
pub(super) fn unknown_profile_is_said() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Unknown("nema odgovora".into()), Some(1));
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

/// The open confirmation follows the window: made lower, the list scrolls and the buttons stay
/// inside; made higher again, it is as before, without an empty gap.
pub(super) fn confirm_follows_window_size() {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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
pub(super) fn restore_says_why_it_cannot() -> Result<(), String> {
    let ui = mouse_ui(LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
    ui.busy.set(true);
    let busy = restore_dialog_text(&ui);
    ui.busy.set(false);
    mouse_card::set_mouse_status(&ui, MouseStatus::NotConnected, true);
    let gone = restore_dialog_text(&ui);
    check(busy.contains("Zauzeto") && gone.contains("Spoji miš"), format!("zauzet: {busy:?}, odspojen: {gone:?}"))
}

/// F5 under an open confirmation does not start a read, whose end would free a later write.
pub(super) fn reading_again_waits_for_an_open_dialog() -> Result<(), String> {
    let (window, ui) = shown_mouse_ui(1265, 1000, LiveState::Known(Live { profile: 3, level: 1 }), Some(1));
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
