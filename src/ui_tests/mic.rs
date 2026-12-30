use super::*;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use lhub::mic::{self, MicStatus};

use crate::headset_card::MicOp;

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

pub(crate) fn fake_mic(op: MicOp) -> (Result<(), String>, MicStatus) {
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

pub(super) fn clean_mic_switches_once() {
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

pub(super) fn clean_mic_slider() {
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

pub(super) fn clean_mic_failure_shows_the_truth() {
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

pub(super) fn clean_mic_works_with_the_headset_off() {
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

pub(crate) fn fake_listen() -> headset_card::Feed {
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
pub(super) fn mic_light_shows_muted_live_and_nothing(w: i32, h: i32) {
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
        let tiles = widgets(&stage);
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
pub(super) fn mic_is_heard_only_while_the_page_is_seen() {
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

pub(super) fn clean_mic_without_the_package() {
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
pub(super) fn clean_mic_slider_keeps_focus_while_writing() {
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
pub(super) fn clean_mic_slider_held_over_a_read() {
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
pub(super) fn clean_mic_locked_while_held_lets_go() {
    let (window, ui, sw, sc) = shown_mic_ui();
    headset_card::slider_event(&sc, gdk::EventType::ButtonPress);
    sw.set_active(false);
    assert!(!headset_card::is_dragging(), "no release comes to a locked slider");
    mic_quiet();
    assert!(headset_card::poll_allowed(&ui));
    close(&window);
}

/// A switch used while the state is being read is done right after it.
pub(super) fn clean_mic_switch_during_a_read() {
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
pub(super) fn clean_mic_switching_keeps_focus_off_sliders() {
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
pub(super) fn clean_mic_is_checked_while_the_page_is_open() {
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
pub(super) fn clean_mic_broken_can_be_switched_off() {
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

pub(super) fn clean_mic_says_what_is_wrong_with_the_sound() {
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
pub(super) fn arrow_then_tab_still_sends() {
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
