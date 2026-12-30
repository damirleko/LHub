//! LHub - GTK4/libadwaita window.
//!
//! Shows the G502 HERO (DPI, report rate, profiles, buttons and lighting, via ratbagd) and the
//! G733 (battery via headsetcontrol; equalizer, sidetone, auto power-off and lighting over
//! HID++ 2.0). Changes to the mouse are collected and written only with the check mark, after a
//! first backup of all profiles exists; "Vrati prvu kopiju" restores that backup.
//! A narrow bar with device icons is on the left (on top below 1000 px), the devices are drawn,
//! and icons stand in for most text; F5 reads the devices again.
//!
//! `--pozadina`: no window; watches the headset battery (see `lhub::watch`).
//!
//! `--screenshot <file.png>`: open the window, draw ~120 frames after the devices were read,
//! save the window's picture as PNG and exit. `--tab mis|slusalice` picks the first tab
//! (of the open window too, when there is one),
//! `--size 1337x1070` asks for a fixed window size (for screenshots at a known size).

mod headset_card;
mod confirm_view;
mod mouse_card;
mod svg;
mod view;
#[cfg(test)]
mod ui_tests;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib, graphene};

use lhub::backup;
use lhub::g733::{G733State, ReadError};
use lhub::headset::HeadsetStatus;
use lhub::mouse::{Mouse, MouseStatus};

const APP_ID: &str = "io.github.damirleko.LHub";
const SCREENSHOT_FRAMES: u32 = 120;
/// How often the mouse itself is asked which profile and DPI level it uses (G7/G8/G9 presses).
const POLL_INTERVAL: Duration = Duration::from_secs(1);

fn main() -> glib::ExitCode {
    let mut screenshot: Option<PathBuf> = None;
    let mut tab: Option<String> = None;
    let mut size: Option<(i32, i32)> = None;
    let mut demo_mouse = false;
    let mut demo_confirm = false;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tab" => {
                tab = args.next().or(tab);
            }
            "--size" => {
                size = args.next().and_then(|v| {
                    let (w, h) = v.split_once('x')?;
                    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
                });
                if size.is_none() {
                    eprintln!("--size treba oblik ŠIRINAxVISINA, npr. 1337x1070");
                    return glib::ExitCode::FAILURE;
                }
            }
            // Screenshot check only: the fake G502 (Profil 3 shown, Razina 2 open), never written.
            "--demo-mis" => demo_mouse = true,
            // With --demo-mis: also open the confirmation for a sample change (never written).
            // Optional kind: boje, mijesano, dva, vrati (for screenshots).
            "--demo-potvrda" => {
                demo_mouse = true;
                demo_confirm = true;
                if args.peek().is_some_and(|k| !k.starts_with("--")) {
                    mouse_card::set_demo_kind(&args.next().unwrap_or_default());
                }
            }
            // Background battery watch; returns before anything of GTK is started.
            "--pozadina" => {
                return match lhub::watch::run() {
                    Ok(()) => glib::ExitCode::SUCCESS,
                    Err(e) => {
                        eprintln!("{e}");
                        glib::ExitCode::FAILURE
                    }
                };
            }
            "--screenshot" => match args.next() {
                Some(p) => screenshot = Some(PathBuf::from(p)),
                None => {
                    eprintln!("--screenshot treba putanju do PNG datoteke");
                    return glib::ExitCode::FAILURE;
                }
            },
            "--help" | "-h" => {
                println!("lhub [--pozadina] [--screenshot <datoteka.png>] [--tab mis|slusalice] [--size ŠIRINAxVISINA] [--demo-mis] [--demo-potvrda [boje|mijesano|dva|vrati]]");
                return glib::ExitCode::SUCCESS;
            }
            other => eprintln!("Nepoznata opcija: {other}"),
        }
    }

    if demo_mouse && screenshot.is_none() {
        eprintln!("--demo-mis radi samo uz --screenshot");
        return glib::ExitCode::FAILURE;
    }
    // A screenshot run must not hand over to an already running window.
    let flags = if screenshot.is_some() {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::empty()
    };
    let app = adw::Application::builder().application_id(APP_ID).flags(flags).build();
    let shot = Rc::new(screenshot);
    let asked = tab.clone();
    let tab = tab.unwrap_or_else(|| "mis".into());
    app.connect_startup(|_| {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("no display"),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    app.connect_activate(move |app| {
        if show_open_window(app) {
            return;
        }
        build_window(app, (*shot).clone(), &tab, size, demo_mouse, demo_confirm);
    });
    // A window that is already open is only brought to the front (see `show_open_window`), so the
    // asked tab is sent to it first.
    if let Some(asked) = asked {
        if app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
            app.activate_action(TAB_ACTION, Some(&asked.to_variant()));
        }
    }
    // GTK must not parse our own options.
    app.run_with_args::<&str>(&[])
}

thread_local! {
    /// The keyboard layout the last captured key was typed in.
    static LAYOUT_GROUP: Cell<u32> = const { Cell::new(0) };
}

pub fn set_layout_group(group: u32) {
    LAYOUT_GROUP.set(group);
    read_layout();
}

/// Names keys as the current keyboard layout has them (see `labels::set_layout`). GDK knows the
/// layout only once the main loop has run, so not at startup.
fn read_layout() {
    let group = LAYOUT_GROUP.get();
    let Some(display) = gdk::Display::default() else { return };
    lhub::labels::set_layout(|code| {
        let keys = display.map_keycode(code + 8)?;
        let mut plain = keys.iter().filter(|(k, _)| k.level() == 0);
        let first = plain.clone().next();
        plain.find(|(k, _)| k.group() == group as i32).or(first).and_then(|(_, key)| key.to_unicode())
    });
}

/// Name of the action by which a second `lhub --tab` reaches the open window.
const TAB_ACTION: &str = "tab";

fn tab_action(ui: &Rc<Ui>) -> gio::SimpleAction {
    let action = gio::SimpleAction::new(TAB_ACTION, Some(glib::VariantTy::STRING));
    let (mouse, head) = (ui.rail_mouse.downgrade(), ui.rail_head.downgrade());
    action.connect_activate(move |_, asked| {
        let button = match asked.and_then(|v| v.str()) {
            Some("mis") => &mouse,
            Some("slusalice") => &head,
            _ => return,
        };
        if let Some(b) = button.upgrade() {
            b.set_active(true);
        }
    });
    action
}

/// Started again while the window is open: that window comes to the front. There is only ever one
/// window, because the state of the headset page and its waiting writes belong to one.
fn show_open_window(app: &impl IsA<gtk::Application>) -> bool {
    match app.windows().first() {
        Some(w) => {
            w.present();
            true
        }
        None => false,
    }
}

/// Window width from which the layout of izgled/mis.png and slusalice.png is used (with the
/// drawings); below it the bar goes on top and everything is one under the other.
pub const WIDE_FROM: i32 = 1000;

/// Everything the window needs to re-render after a read.
pub struct Ui {
    pub window: adw::ApplicationWindow,
    /// Side bar (top bar in a narrow window) with the device icons and the clock.
    pub shell: gtk::Box,
    pub rail: gtk::Box,
    pub rail_space: gtk::Box,
    pub rail_mouse: gtk::ToggleButton,
    pub rail_head: gtk::ToggleButton,
    pub stack: gtk::Stack,
    /// The "Miš" tab.
    pub mouse: mouse_card::MouseView,
    pub mouse_page: gtk::Box,
    pub mouse_scroll: gtk::ScrolledWindow,
    pub mouse_toast: view::Toast,
    /// Window width (follows the window).
    pub page_width: Cell<i32>,
    /// Layout of the pictures (from `WIDE_FROM` px) or one column.
    pub wide: Cell<bool>,
    /// Why the collected mouse changes cannot be written.
    pub problems: gtk::Label,
    /// Content of the "Slušalice" tab (rebuilt only when its controls change).
    pub hs_body: gtk::Box,
    pub hs_page: gtk::Box,
    pub hs_scroll: gtk::ScrolledWindow,
    pub hs_toast: view::Toast,
    /// Result of the last headset write / restore.
    pub hs_result: gtk::Box,
    /// The clock: "Vrati prvu kopiju" for the mouse and for the headset (one shown per tab).
    pub hs_restore: gtk::Button,
    pub restore: gtk::Button,
    pub result: gtk::Box,
    /// Last mouse read when it was not usable (not connected, ratbagd missing...).
    pub mouse_status: RefCell<Option<MouseStatus>>,
    /// The mouse as last read from ratbagd.
    pub base: RefCell<Option<Mouse>>,
    /// `base` plus the changes collected in the window (not written yet).
    pub edited: RefCell<Option<Mouse>>,
    pub headset: RefCell<Option<HeadsetStatus>>,
    /// Profile shown in the mouse tab.
    pub shown_profile: Cell<Option<u32>>,
    /// DPI level open under the DPI scale.
    pub open_level: Cell<Option<u32>>,
    pub loaded: Cell<bool>,
    /// A write, restore or full read is running.
    pub busy: Cell<bool>,
    pub polling: Cell<bool>,
    /// Profile and DPI level the mouse really uses (HID++), never ratbagd's IsActive.
    pub live: RefCell<mouse_card::LiveState>,
    pub live_polling: Cell<bool>,
    /// G733 state read over HID++ (`None` = not read yet).
    pub g733: RefCell<Option<Result<G733State, ReadError>>>,
    /// The light on the drawn microphone.
    pub mic_light: headset_card::MicLight,
    /// A headset read/write is running (HID++ requests must not overlap).
    pub headset_busy: Cell<bool>,
    pub backup_dir: Option<PathBuf>,
    /// `--demo-mis`: shows the fake G502 for a screenshot; nothing is read from or written to a mouse.
    pub demo_mouse: bool,
    /// `--demo-potvrda`: open the confirmation for a sample change (screenshot only).
    pub demo_confirm: bool,
}

impl Ui {
    pub fn has_changes(&self) -> bool {
        match (&*self.base.borrow(), &*self.edited.borrow()) {
            (Some(b), Some(e)) => !lhub::edit::diff(b, e).is_empty(),
            _ => false,
        }
    }

    pub fn first_copy_exists(&self) -> bool {
        self.backup_dir
            .as_ref()
            .map(|d| backup::first_copy_path(d).exists())
            .unwrap_or(false)
    }
}

fn build_window(
    app: &adw::Application,
    screenshot: Option<PathBuf>,
    start_tab: &str,
    size: Option<(i32, i32)>,
    demo_mouse: bool,
    demo_confirm: bool,
) {
    let (w, h) = size.unwrap_or((1265, 860));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("LHub")
        .default_width(w)
        .default_height(h)
        .build();
    if size.is_some() {
        // A fixed size makes tiling compositors (Hyprland) float the window at exactly this size.
        window.set_resizable(false);
    }
    let ui = build_ui(window.clone(), start_tab, demo_mouse, demo_confirm);

    if let Some(path) = screenshot {
        // Never steal attention during a check: no grab, no focus requests from us.
        window.set_focus_visible(false);
        install_screenshot(ui.clone(), path);
    }

    // Re-read the mouse regularly so presses of its DPI/profile buttons show up.
    let u = ui.clone();
    glib::timeout_add_local(POLL_INTERVAL, move || {
        mouse_card::poll(&u);
        glib::ControlFlow::Continue
    });
    // The headset page checks (reading only) whether the headset is on and its battery.
    let u = ui.clone();
    glib::timeout_add_local(headset_card::POLL_EVERY, move || {
        if u.loaded.get() {
            headset_card::poll(&u);
        }
        glib::ControlFlow::Continue
    });

    app.add_action(&tab_action(&ui));
    window.present();
    reload(ui);
}

fn rail_button(icon: &str, tip: &str, key: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    b.set_child(Some(&svg::icon(icon, 26)));
    b.add_css_class("railb");
    svg::set_tip(&b, tip);
    view::key(&b, key);
    b
}

fn hist_button(tip: &str, key: &str) -> gtk::Button {
    let b = svg::icon_button("hist", 24, tip);
    b.add_css_class("railb");
    view::key(&b, key);
    b
}

/// Builds every widget of the window (without showing it or reading devices).
pub fn build_ui(window: adw::ApplicationWindow, start_tab: &str, demo_mouse: bool, demo_confirm: bool) -> Rc<Ui> {
    window.set_size_request(360, 420);
    window.add_css_class("moji");
    let wide = window.default_width() >= WIDE_FROM;

    let shell = gtk::Box::new(if wide { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical }, 14);
    shell.add_css_class("shell");

    // The bar: mouse and headset, then the clock (first copy of the open device).
    let rail = gtk::Box::new(if wide { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, 10);
    rail.add_css_class("rail");
    let rail_mouse = rail_button("mouse", "Miš G502 HERO", "rail-mis");
    let rail_head = rail_button("head", "Slušalice G733", "rail-slusalice");
    rail_head.set_group(Some(&rail_mouse));
    let headset_first = start_tab == "slusalice";
    rail_mouse.set_active(!headset_first);
    rail_head.set_active(headset_first);
    rail.append(&rail_mouse);
    rail.append(&rail_head);
    let rail_space = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    rail_space.set_hexpand(!wide);
    rail_space.set_vexpand(wide);
    rail.append(&rail_space);
    let restore = hist_button("Vrati prvu kopiju miša (svih 5 profila)", "restore-mis");
    let hs_restore = hist_button("Vrati prvu kopiju slušalica", "restore-slusalice");
    rail.append(&restore);
    rail.append(&hs_restore);
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&rail));
    shell.append(&handle);

    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_hhomogeneous(false);

    // "Miš" page: content, messages under it.
    let mouse_page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    mouse_page.add_css_class("mis");
    let mouse = mouse_card::MouseView::new();
    let mouse_scroll = gtk::ScrolledWindow::new();
    // Automatic, not Never: the page must never force the window wider than it is.
    mouse_scroll.set_hscrollbar_policy(gtk::PolicyType::Automatic);
    mouse_scroll.set_child(Some(&mouse.top));
    let mouse_toast = view::Toast::new();
    mouse_page.append(&view::with_toast(&mouse_scroll, &mouse_toast));
    let result = gtk::Box::new(gtk::Orientation::Vertical, 6);
    result.set_visible(false);
    mouse_page.append(&result);
    let problems = text_label("", &["warn", "small"]);
    problems.set_visible(false);
    mouse_page.append(&problems);
    stack.add_named(&mouse_page, Some("mis"));

    // "Slušalice" page.
    let hs_page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    hs_page.add_css_class("hs");
    let hs_body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    hs_body.set_vexpand(true);
    let hs_scroll = gtk::ScrolledWindow::new();
    hs_scroll.set_hscrollbar_policy(gtk::PolicyType::Automatic);
    hs_scroll.set_child(Some(&hs_body));
    let hs_toast = view::Toast::new();
    hs_page.append(&view::with_toast(&hs_scroll, &hs_toast));
    let hs_result = gtk::Box::new(gtk::Orientation::Vertical, 6);
    hs_result.set_visible(false);
    hs_page.append(&hs_result);
    stack.add_named(&hs_page, Some("slusalice"));
    stack.set_visible_child_name(if headset_first { "slusalice" } else { "mis" });
    restore.set_visible(!headset_first);
    hs_restore.set_visible(headset_first);
    shell.append(&stack);

    // An invisible area over the whole window: tells when its width changes.
    let width_probe = gtk::DrawingArea::new();
    width_probe.set_can_target(false);
    width_probe.set_hexpand(true);
    let root = gtk::Overlay::new();
    root.set_child(Some(&shell));
    root.add_overlay(&width_probe);
    root.set_measure_overlay(&width_probe, false);
    window.set_content(Some(&root));

    let ui = Rc::new(Ui {
        window: window.clone(),
        shell,
        rail,
        rail_space,
        rail_mouse: rail_mouse.clone(),
        rail_head: rail_head.clone(),
        stack: stack.clone(),
        mouse,
        mouse_page,
        mouse_scroll,
        mouse_toast,
        page_width: Cell::new(0),
        wide: Cell::new(wide),
        problems,
        hs_body,
        hs_page,
        hs_scroll,
        hs_toast,
        hs_result,
        hs_restore: hs_restore.clone(),
        restore: restore.clone(),
        result,
        mouse_status: RefCell::new(None),
        base: RefCell::new(None),
        edited: RefCell::new(None),
        headset: RefCell::new(None),
        shown_profile: Cell::new(None),
        open_level: Cell::new(None),
        loaded: Cell::new(false),
        busy: Cell::new(false),
        polling: Cell::new(false),
        live: RefCell::new(mouse_card::LiveState::Unread),
        live_polling: Cell::new(false),
        g733: RefCell::new(None),
        mic_light: Default::default(),
        headset_busy: Cell::new(false),
        backup_dir: backup::default_dir().ok(),
        demo_mouse,
        demo_confirm,
    });
    set_shell_wide(&ui, wide);
    mouse_card::wire(&ui);
    render_loading(&ui);
    mouse_card::update_actions(&ui);

    let u = Rc::downgrade(&ui);
    width_probe.connect_resize(move |_, w, _| {
        let Some(u) = u.upgrade() else { return };
        if u.page_width.replace(w) != w {
            // Not during layout: change the layout right after it.
            glib::idle_add_local_once(move || check_layout(&u));
        }
    });

    for (b, id) in [(&rail_mouse, "mis"), (&rail_head, "slusalice")] {
        let u = Rc::downgrade(&ui);
        b.connect_toggled(move |b| {
            if !b.is_active() {
                return;
            }
            let Some(u) = u.upgrade() else { return };
            u.stack.set_visible_child_name(id);
            u.restore.set_visible(id == "mis");
            u.hs_restore.set_visible(id == "slusalice");
        });
    }

    // F5 reads the devices again (there is no button for it).
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Global);
    let u = Rc::downgrade(&ui);
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("F5"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if let Some(u) = u.upgrade() {
                reload(u);
            }
            glib::Propagation::Stop
        })),
    ));
    window.add_controller(keys);

    let u = ui.clone();
    restore.connect_clicked(move |_| mouse_card::on_restore(&u));
    let u = ui.clone();
    hs_restore.connect_clicked(move |_| headset_card::on_restore(&u));
    finish_before_closing(&ui);
    headset_card::watch_mic(&ui);
    ui
}

/// Longest wait for a running write after the window was closed.
const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Closing the window during a write or a restore hides it at once, but the application ends only
/// when all is sent: a process that ends takes the write with it and leaves the device half-way.
fn finish_before_closing(ui: &Rc<Ui>) {
    let u = Rc::downgrade(ui);
    ui.window.connect_close_request(move |w| {
        let Some(u) = u.upgrade() else { return glib::Propagation::Proceed };
        let working = |u: &Ui| u.busy.get() || u.headset_busy.get() || headset_card::waiting();
        if !working(&u) {
            return glib::Propagation::Proceed;
        }
        w.set_visible(false);
        let (w, since) = (w.clone(), std::time::Instant::now());
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            if w.is_visible() {
                // Started again meanwhile: the window is back, so it stays.
                return glib::ControlFlow::Break;
            }
            if working(&u) && since.elapsed() < CLOSE_WAIT {
                return glib::ControlFlow::Continue;
            }
            w.destroy();
            glib::ControlFlow::Break
        });
        glib::Propagation::Stop
    });
}

/// The bar on the left (wide) or on top (narrow).
fn set_shell_wide(ui: &Ui, wide: bool) {
    let (outer, inner) = if wide {
        (gtk::Orientation::Horizontal, gtk::Orientation::Vertical)
    } else {
        (gtk::Orientation::Vertical, gtk::Orientation::Horizontal)
    };
    ui.shell.set_orientation(outer);
    ui.rail.set_orientation(inner);
    ui.rail_space.set_hexpand(!wide);
    ui.rail_space.set_vexpand(wide);
    for p in [&ui.mouse_page, &ui.hs_page, &ui.shell] {
        if wide {
            p.remove_css_class("narrow");
        } else {
            p.add_css_class("narrow");
        }
    }
}

/// The pictures' layout from `WIDE_FROM` px, otherwise one column. Called when the width
/// changes and after a page was rebuilt.
pub fn check_layout(ui: &Rc<Ui>) {
    let w = ui.page_width.get();
    if w <= 0 {
        return;
    }
    let wide = w >= WIDE_FROM;
    if ui.wide.get() == wide {
        return;
    }
    ui.wide.set(wide);
    set_shell_wide(ui, wide);
    mouse_card::render_mouse(ui);
    headset_card::render(ui);
}

pub fn text_label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn render_loading(ui: &Rc<Ui>) {
    mouse_card::render_mouse(ui);
    headset_card::render(ui);
}

/// Reads the mouse in a worker thread, then re-renders; the headset is read by headset_card.
/// Unwritten mouse changes are kept only if the mouse did not change underneath them.
fn reload(ui: Rc<Ui>) {
    headset_card::reload(&ui);
    reload_mouse(ui);
}

fn reload_mouse(ui: Rc<Ui>) {
    // Under an open confirmation too: a write confirmed during the read would be freed by its end.
    if ui.busy.get() || ui.window.visible_dialog().is_some() {
        return;
    }
    ui.busy.set(true);
    mouse_card::update_actions(&ui);
    glib::spawn_future_local(async move {
        let demo = ui.demo_mouse;
        let (m, live) = gio::spawn_blocking(move || {
            if demo {
                (mouse_card::demo_mouse(), mouse_card::demo_live())
            } else {
                (mouse_card::read_mouse_now(), mouse_card::read_live_now())
            }
        })
        .await
        .unwrap_or_else(|_| {
            (MouseStatus::Error("Čitanje je neočekivano prekinuto.".into()), mouse_card::LiveState::Unread)
        });
        *ui.live.borrow_mut() = live;
        ui.busy.set(false);
        read_layout();
        if demo {
            ui.shown_profile.set(Some(mouse_card::demo_shown_profile()));
            ui.open_level.set(Some(1));
        }
        mouse_card::set_mouse_status(&ui, m, true);
        if ui.demo_confirm {
            mouse_card::demo_confirmation(&ui);
        }
        ui.loaded.set(true);
    });
}

// ---------------------------------------------------------------------------
// --screenshot
// ---------------------------------------------------------------------------

fn install_screenshot(ui: Rc<Ui>, path: PathBuf) {
    let frames = Rc::new(Cell::new(0u32));
    let done = Rc::new(Cell::new(false));
    let path = Rc::new(path);

    let (u, f, d, p) = (ui.clone(), frames.clone(), done.clone(), path.clone());
    // The tick callback keeps the frame clock running even when the window is not focused.
    ui.window.add_tick_callback(move |w, _| {
        if d.get() {
            return glib::ControlFlow::Break;
        }
        w.queue_draw();
        if u.loaded.get() && !u.headset_busy.get() && u.g733.borrow().is_some() {
            f.set(f.get() + 1);
        }
        if f.get() >= SCREENSHOT_FRAMES {
            finish_screenshot(&u, &p, &d);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });

    // Fallback in case the compositor stops sending frames (e.g. window hidden).
    let (u, d, p) = (ui.clone(), done.clone(), path.clone());
    glib::timeout_add_local_once(Duration::from_secs(25), move || {
        if !d.get() {
            finish_screenshot(&u, &p, &d);
        }
    });
}

fn finish_screenshot(ui: &Rc<Ui>, path: &std::path::Path, done: &Cell<bool>) {
    if done.replace(true) {
        return;
    }
    match save_png(&ui.window, path) {
        Ok(()) => println!("Slika spremljena: {}", path.display()),
        Err(e) => eprintln!("Snimanje slike nije uspjelo: {e}"),
    }
    if let Some(app) = ui.window.application() {
        app.quit();
    }
}

fn save_png(window: &adw::ApplicationWindow, path: &std::path::Path) -> Result<(), String> {
    let (w, h) = (window.width().max(1), window.height().max(1));
    let rect = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    let snapshot = gtk::Snapshot::new();
    // Opaque backdrop standing in for the desktop wallpaper behind the translucent window.
    snapshot.append_color(&gdk::RGBA::new(0.035, 0.045, 0.06, 1.0), &rect);
    // A window cannot paint itself through WidgetPaintable, so paint its top child at its
    // position (that child also holds open dialogs).
    let content = window.first_child().or_else(|| window.content()).ok_or("prozor nema sadržaja")?;
    let bounds = content.compute_bounds(window).ok_or("nema položaja sadržaja")?;
    let paintable = gtk::WidgetPaintable::new(Some(&content));
    snapshot.save();
    snapshot.translate(&graphene::Point::new(bounds.x(), bounds.y()));
    paintable.snapshot(&snapshot, bounds.width() as f64, bounds.height() as f64);
    snapshot.restore();
    let node = snapshot.to_node().ok_or("prazna slika")?;
    let renderer = window.renderer().ok_or("nema renderera")?;
    let texture = renderer.render_texture(&node, Some(&rect));
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    texture.save_to_png(path).map_err(|e| e.to_string())
}
