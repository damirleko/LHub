//! The microphone button: what a press, a switched on headset and the battery readings say about
//! the microphone. The receiver is a socket that keeps report boundaries; no device, no D-Bus.

mod common;

use std::fs::File;
use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use lhub::fake_g733::FakeG733;
use lhub::g733::Charge;
use lhub::headset::{Battery, Headset, HeadsetStatus};
use lhub::hidpp::{Hidpp, FEATURE_POWER};
use lhub::mic_button::{self, MicButton};
use lhub::watch::{self, Watcher};

use common::new_temp_dir;

const PRESS: &[u8] = &[0x08, 0x00];
/// Bytes as measured on a G733; 0x1F20 is at index 8 on it.
const POWER_INDEX: u8 = 8;
const SWITCHED_OFF: &str = "11 ff 08 00 00 00 00";
const SWITCHED_ON: &str = "11 ff 08 00 0e f0 01";
const SWITCHED_ON_CHARGER: &str = "11 ff 08 00 0f a0 03";

fn report(start: &str) -> Vec<u8> {
    let mut r: Vec<u8> = start.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    if r[0] == 0x11 {
        r.resize(20, 0);
    }
    r
}

/// A button that knows the index, as after the first reading of the service.
fn button(file: std::path::PathBuf) -> MicButton {
    let mut button = MicButton::new(file);
    button.power_index(POWER_INDEX);
    button
}

/// Whether it is muted after `reports`, starting unmuted: the next press says the opposite.
fn muted_after(reports: &[&str]) -> bool {
    let d = new_temp_dir("mic-after");
    let mut button = button(d.join("mikrofon.json"));
    for r in reports {
        button.report(&report(r));
    }
    !button.report(PRESS).unwrap()
}

#[test]
fn every_press_turns_it_over() {
    let d = new_temp_dir("mic-press");
    let mut button = button(d.join("mikrofon.json"));
    let states: Vec<_> = (0..5).map(|_| button.report(PRESS)).collect();
    assert_eq!(states, [Some(true), Some(false), Some(true), Some(false), Some(true)]);
}

#[test]
fn other_reports_change_nothing() {
    for other in [
        "01 00 00 00 00",
        "01 01 00 00 00",
        "01 02 00 00 00",
        "11 ff 05 00 02",
        // Looks like switching off, but is another feature.
        "11 ff 05 00 00",
        // A reply to somebody's battery question, not the headset's own message.
        "11 ff 08 0a 00 00 00",
        "11 ff ff 08 0a 05",
        SWITCHED_ON,
        SWITCHED_ON_CHARGER,
    ] {
        let d = new_temp_dir("mic-other");
        let mut button = button(d.join("mikrofon.json"));
        assert_eq!(button.report(PRESS), Some(true));
        assert_eq!(button.report(&report(other)), None, "{other}");
        assert_eq!(button.report(PRESS), Some(false), "{other}");
    }
}

#[test]
fn switching_off_turns_the_microphone_on_again() {
    assert!(!muted_after(&["08 00", SWITCHED_OFF]));
    assert!(!muted_after(&["08 00", SWITCHED_OFF, SWITCHED_ON, SWITCHED_ON]));
    assert!(!muted_after(&["08 00", SWITCHED_OFF, SWITCHED_ON_CHARGER]));
    // Muted on the charger, switched off there.
    assert!(!muted_after(&[SWITCHED_ON_CHARGER, "08 00", SWITCHED_OFF, SWITCHED_ON_CHARGER]));
    // The charger is pulled out while it is off.
    assert!(!muted_after(&[SWITCHED_ON_CHARGER, "08 00", SWITCHED_OFF, SWITCHED_ON]));
    assert!(muted_after(&["08 00", SWITCHED_OFF, "08 00"]));
}

#[test]
fn plugging_and_unplugging_the_charger_keeps_it_muted() {
    assert!(muted_after(&["08 00", SWITCHED_ON_CHARGER, SWITCHED_ON_CHARGER, SWITCHED_ON, SWITCHED_ON]));
}

#[test]
fn the_readings_tell_where_switching_off_is_announced() {
    let d = new_temp_dir("mic-index");
    let mic = Mutex::new(MicButton::new(d.join("mikrofon.json")));
    let mut h = Hidpp::new(FakeG733::new());
    let index = h.feature(FEATURE_POWER).unwrap().0;
    let off = format!("11 ff {index:02x} 00 00 00 00");
    mic_button::lock(&mic).report(PRESS);
    // Not asked yet: nobody knows whose message this is.
    mic_button::lock(&mic).report(&report(&off));
    assert_eq!(mic_button::lock(&mic).report(PRESS), Some(false));
    mic_button::lock(&mic).report(PRESS);

    assert_eq!(watch::charge_of(&mut h, &mic), Some(Charge::Discharging));
    mic_button::lock(&mic).report(&report(&off));
    assert_eq!(mic_button::lock(&mic).report(PRESS), Some(true));
}

#[test]
fn the_state_survives_a_restart_of_the_service() {
    let d = new_temp_dir("mic-restart");
    let file = d.join("mikrofon.json");
    assert_eq!(MicButton::new(file.clone()).report(PRESS), Some(true));
    assert_eq!(MicButton::new(file.clone()).report(PRESS), Some(false));
    std::fs::write(&file, "{").unwrap();
    assert_eq!(MicButton::new(file).report(PRESS), Some(true));
}

/// The readings of the service at these times, then a press: what it says.
fn press_after(rounds: &[(u64, bool)], between: &[(usize, &str)]) -> bool {
    let d = new_temp_dir("mic-readings");
    let mic = Arc::new(Mutex::new(MicButton::new(d.join("mikrofon.json"))));
    let mut w = Watcher::new(d.join(watch::FILE)).following(mic.clone());
    mic_button::lock(&mic).power_index(POWER_INDEX);
    mic_button::lock(&mic).report(PRESS);
    for (i, (now, on)) in rounds.iter().enumerate() {
        for (_, r) in between.iter().filter(|(before, _)| *before == i) {
            mic_button::lock(&mic).report(&report(r));
        }
        let battery = if *on {
            Battery::Level { percent: 60, charging: false }
        } else {
            Battery::Unavailable("BATTERY_UNAVAILABLE".into())
        };
        let status = HeadsetStatus::Ready(Headset { capabilities: vec!["battery".into()], battery });
        w.tick(&status, None, *now, &mut |_| Ok(())).unwrap();
    }
    let next = mic_button::lock(&mic).report(PRESS).unwrap();
    next
}

#[test]
fn readings_bring_it_back_on_only_after_a_real_break() {
    // Muted, so the press after a short drop unmutes.
    assert!(!press_after(&[(0, true), (60, false), (89, true)], &[]));
    assert!(press_after(&[(0, true), (60, false), (90, true)], &[]));
    // Never seen off.
    assert!(!press_after(&[(0, true), (600, true)], &[]));
}

/// The message of switching off was lost, and the headset comes back on the charger.
#[test]
fn an_announcement_does_not_undo_what_the_readings_say() {
    let between = [(2, SWITCHED_ON_CHARGER)];
    assert!(press_after(&[(0, true), (60, false), (120, true)], &between));
}

#[test]
fn a_press_right_after_switching_on_is_not_undone_by_the_next_reading() {
    // Switched on and muted before the service saw it: the next press unmutes.
    let between = [(2, SWITCHED_OFF), (2, SWITCHED_ON), (2, "08 00")];
    assert!(!press_after(&[(0, true), (60, false), (120, true)], &between));
}

/// A receiver: what is written to the returned end is read from the file, report by report.
fn receiver() -> (File, File) {
    let mut fds = [0; 2];
    // SAFETY: room for the two descriptors, which are then owned by the files.
    unsafe {
        assert_eq!(libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()), 0);
        assert_eq!(libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK), 0);
        (OwnedFd::from_raw_fd(fds[0]).into(), OwnedFd::from_raw_fd(fds[1]).into())
    }
}

#[test]
fn it_is_followed_through_unplugging_the_receiver() {
    let d = new_temp_dir("mic-follow");
    let button = Mutex::new(MicButton::new(d.join("mikrofon.json")));
    let (nodes, plugged) = mpsc::channel::<File>();
    let (tx, cards) = mpsc::channel();
    std::thread::spawn(move || {
        mic_button::follow(&button, Duration::from_millis(10), &mut || plugged.try_recv().ok(), &mut |muted| {
            let _ = tx.send(muted);
        })
    });
    let card = || cards.recv_timeout(Duration::from_secs(5)).unwrap();
    let none = || cards.recv_timeout(Duration::from_millis(200)).is_err();

    let (node, mut headset) = receiver();
    nodes.send(node).unwrap();
    headset.write_all(PRESS).unwrap();
    assert!(card());
    headset.write_all(&report("01 00 00 00 00")).unwrap();
    assert!(none());
    headset.write_all(PRESS).unwrap();
    assert!(!card());
    drop(headset);
    assert!(none());

    // Plugged in again; presses that wait together give one card, with the state after the last.
    let (node, mut headset) = receiver();
    for _ in 0..3 {
        headset.write_all(PRESS).unwrap();
    }
    nodes.send(node).unwrap();
    assert!(card());
    assert!(none());
}
