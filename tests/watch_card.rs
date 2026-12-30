//! The headset card: sent when the headset is switched on, and the quick checks that notice it.
//! Fake readings and a fake clock; no device, no D-Bus, no waiting.

mod common;

use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;

use lhub::fake_g733::FakeG733;
use lhub::g733::Charge;
use lhub::headset::{self, Battery, Headset, HeadsetStatus};
use lhub::hidpp::Hidpp;
use lhub::watch::{self, Notice, Probe, Watcher};

use common::new_temp_dir;

fn status(battery: Battery) -> HeadsetStatus {
    HeadsetStatus::Ready(Headset { capabilities: vec!["battery".into()], battery })
}

fn level(percent: u8) -> HeadsetStatus {
    status(Battery::Level { percent, charging: false })
}

fn charging(percent: u8) -> HeadsetStatus {
    status(Battery::Level { percent, charging: true })
}

fn off() -> HeadsetStatus {
    status(Battery::Unavailable("BATTERY_UNAVAILABLE".into()))
}

fn card(percent: u8) -> Notice {
    Notice::On { percent: Some(percent), charging: false }
}

/// Every round is a reading at its time; returns every notice sent.
fn notices(name: &str, rounds: &[(u64, HeadsetStatus)]) -> Vec<Notice> {
    let d = new_temp_dir(name);
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for (now, s) in rounds {
        w.tick(s, None, *now, &mut |n| {
            sent.push(*n);
            Ok(())
        })
        .unwrap();
    }
    sent
}

#[test]
fn switching_on_sends_one_card() {
    let rounds = [(0, off()), (60, off()), (100, level(64)), (160, level(63))];
    assert_eq!(notices("card-on", &rounds), [card(64)]);
    let rounds = [(0, HeadsetStatus::NotConnected), (90, level(80))];
    assert_eq!(notices("card-plugged", &rounds), [card(80)]);
}

#[test]
fn the_first_reading_sends_nothing() {
    assert_eq!(notices("card-first", &[(0, level(64)), (60, level(64))]), []);
    let unknown = HeadsetStatus::Error("x".into());
    assert_eq!(notices("card-first-unknown", &[(0, unknown), (60, level(64))]), []);
}

#[test]
fn a_break_shorter_than_30_s_is_not_switching_on() {
    let rounds = [(0, level(64)), (100, off()), (129, level(64))];
    assert_eq!(notices("card-short", &rounds), []);
    let rounds = [(0, level(64)), (100, off()), (130, level(64))];
    assert_eq!(notices("card-long", &rounds), [card(64)]);
    // Counted from the first time it was seen off.
    let rounds = [(0, level(64)), (100, off()), (120, off()), (131, level(64))];
    assert_eq!(notices("card-from-first", &rounds), [card(64)]);
}

#[test]
fn unknown_and_busy_are_not_off() {
    for (name, s) in [("error", "x"), ("busy", headset::BUSY)] {
        let gap = HeadsetStatus::Error(s.into());
        assert_eq!(notices(name, &[(0, level(64)), (60, gap.clone()), (300, level(64))]), [], "{name}");
        // Nor do they end a break.
        let rounds = [(0, off()), (20, gap), (50, level(64))];
        assert_eq!(notices(name, &rounds), [card(64)], "{name}");
    }
}

#[test]
fn at_15_or_less_the_card_replaces_the_low_notice() {
    let rounds = [(0, off()), (60, level(12)), (120, level(11)), (180, level(5))];
    assert_eq!(notices("card-low", &rounds), [card(12), Notice::Low(5)]);
    let rounds = [(0, off()), (60, level(4)), (120, level(3))];
    assert_eq!(notices("card-critical", &rounds), [card(4)]);
}

#[test]
fn a_full_headset_still_says_so_beside_the_card() {
    let d = new_temp_dir("card-full");
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for (now, s) in [(0, off()), (60, level(100))] {
        w.tick(&s, Some(Charge::Full), now, &mut |n| {
            sent.push(*n);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(sent, [Notice::On { percent: Some(100), charging: true }, Notice::Full]);
}

#[test]
fn on_the_charger_the_card_says_so() {
    let rounds = [(0, off()), (60, charging(10)), (120, charging(11))];
    assert_eq!(notices("card-charging", &rounds), [Notice::On { percent: Some(10), charging: true }]);
}

#[test]
fn a_card_waits_a_few_seconds_for_the_percentage() {
    let no_level = || status(Battery::Charging);
    let rounds = [(0, off()), (60, no_level()), (63, charging(40)), (66, charging(40))];
    assert_eq!(notices("card-wait", &rounds), [Notice::On { percent: Some(40), charging: true }]);
    let rounds = [(0, off()), (60, no_level()), (63, no_level()), (66, no_level()), (69, no_level())];
    assert_eq!(notices("card-no-level", &rounds), [Notice::On { percent: None, charging: true }]);
    // Switched off again while waiting: nothing to show.
    let rounds = [(0, off()), (60, no_level()), (63, off()), (66, charging(40))];
    assert_eq!(notices("card-gone", &rounds), []);
}

/// Without a percentage and off the charger there is nothing a card could show.
#[test]
fn no_card_without_percentage_and_charger() {
    let d = new_temp_dir("card-nothing");
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for (now, s) in [(0, off()), (60, status(Battery::Charging)), (66, status(Battery::Charging))] {
        w.tick(&s, Some(Charge::Discharging), now, &mut |n| {
            sent.push(*n);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(sent, []);
}

#[test]
fn a_failed_card_is_not_sent_later() {
    for (name, percent, want) in [("card-failed", 64, vec![]), ("card-failed-low", 12, vec![Notice::Low(12)])] {
        let d = new_temp_dir(name);
        let mut w = Watcher::new(d.join(watch::FILE));
        let mut sent = vec![];
        let mut cards = 0;
        for (now, s) in [(0, off()), (60, level(percent)), (120, level(percent))] {
            w.tick(&s, None, now, &mut |n| {
                if matches!(n, Notice::On { .. }) {
                    cards += 1;
                    return Err("no daemon".into());
                }
                sent.push(*n);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(cards, 1, "{name}");
        // The low warning is not lost with it.
        assert_eq!(sent, want, "{name}");
    }
}

#[test]
fn card_titles() {
    assert_eq!(card(64).title(), "G733: 64 %");
    assert_eq!(Notice::On { percent: None, charging: true }.title(), "G733: puni se");
    assert_eq!(card(64).body(), "");
}

/// The service's loop without the sleeping: one step every `watch::STEP`, with what the headset
/// answers at each time.
struct Service {
    watcher: Watcher,
    probes: Vec<u64>,
    reads: Vec<u64>,
    sent: Vec<(u64, Notice)>,
}

impl Service {
    fn new(dir: &std::path::Path) -> Self {
        let watcher = Watcher::new(dir.join(watch::FILE));
        Service { watcher, probes: vec![], reads: vec![], sent: vec![] }
    }

    fn run(
        &mut self,
        from: u64,
        to: u64,
        probe: impl Fn(u64) -> Probe,
        read: impl Fn(u64) -> HeadsetStatus,
    ) {
        let times: Vec<u64> = (from..=to).step_by(watch::STEP.as_secs() as usize).collect();
        self.at(&times, probe, read);
    }

    /// Steps at exactly these times: a real step is longer than `watch::STEP` by what it reads.
    fn at(&mut self, times: &[u64], probe: impl Fn(u64) -> Probe, read: impl Fn(u64) -> HeadsetStatus) {
        let Service { watcher, probes, reads, sent } = self;
        for &now in times {
            watcher
                .step(
                    now,
                    &mut || {
                        probes.push(now);
                        probe(now)
                    },
                    &mut || {
                        reads.push(now);
                        (read(now), None)
                    },
                    &mut |n| {
                        sent.push((now, *n));
                        Ok(())
                    },
                )
                .unwrap();
        }
    }
}

#[test]
fn while_on_it_is_read_once_a_minute() {
    let d = new_temp_dir("step-on");
    let mut s = Service::new(&d);
    s.run(0, 180, |_| Probe::On, |_| level(64));
    assert_eq!(s.reads, [0, 60, 120, 180]);
    assert_eq!(s.probes, [] as [u64; 0]);
    assert_eq!(s.sent, []);
}

#[test]
fn while_off_it_is_checked_every_3_s_and_a_card_comes_at_once() {
    let d = new_temp_dir("step-off");
    let mut s = Service::new(&d);
    let probe = |now| if now < 99 { Probe::Off } else { Probe::On };
    let read = |now| if now < 99 { off() } else { level(64) };
    s.run(0, 159, probe, read);
    assert_eq!(s.reads, [0, 60, 99, 159]);
    assert_eq!(s.probes.len(), 32);
    assert_eq!(s.sent, [(99, card(64))]);
}

#[test]
fn busy_and_unknown_checks_read_nothing_more() {
    let d = new_temp_dir("step-busy");
    let mut s = Service::new(&d);
    let probe = |now| if now % 2 == 0 { Probe::Busy } else { Probe::Unknown };
    s.run(0, 60, probe, |_| off());
    assert_eq!(s.reads, [0, 60]);
}

/// The headset answers the quick check, but headsetcontrol does not see it yet (or at all).
#[test]
fn a_reading_that_disagrees_is_not_repeated_for_ever() {
    let d = new_temp_dir("step-disagree");
    let path = d.join(watch::FILE);
    let mut s = Service::new(&d);
    s.run(0, 0, |_| Probe::Off, |_| off());
    let written = std::fs::metadata(&path).unwrap().ino();
    s.run(3, 57, |_| Probe::On, |_| off());
    assert_eq!(s.reads, [0, 3, 6, 9, 12, 15]);
    // Nothing changed: the bar's file is left alone.
    assert_eq!(std::fs::metadata(&path).unwrap().ino(), written);
    s.run(60, 120, |_| Probe::On, |_| off());
    assert_eq!(s.reads, [0, 3, 6, 9, 12, 15, 75]);
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"updated\":75"));
}

#[test]
fn a_missing_percentage_is_asked_for_again_soon() {
    let d = new_temp_dir("step-wait");
    let mut s = Service::new(&d);
    let read = |now| match now {
        0 => off(),
        60 => status(Battery::Charging),
        _ => charging(40),
    };
    s.run(0, 90, |now| if now < 60 { Probe::Off } else { Probe::On }, read);
    assert_eq!(s.reads, [0, 60, 63]);
    assert_eq!(s.sent, [(63, Notice::On { percent: Some(40), charging: true })]);
}

fn busy() -> HeadsetStatus {
    HeadsetStatus::Error(headset::BUSY.into())
}

const SLOW: [u64; 8] = [0, 60, 64, 68, 72, 76, 80, 124];

#[test]
fn a_waiting_card_does_not_wait_for_the_minute_when_steps_are_slow() {
    let d = new_temp_dir("step-slow");
    let mut s = Service::new(&d);
    let read = |now| if now == 0 { off() } else { status(Battery::Charging) };
    s.at(&SLOW, |now| if now < 60 { Probe::Off } else { Probe::On }, read);
    assert_eq!(s.sent, [(68, Notice::On { percent: None, charging: true })]);
    assert_eq!(s.reads, [0, 60, 64, 68]);
}

#[test]
fn a_busy_reading_does_not_put_the_card_off_for_a_minute() {
    let d = new_temp_dir("step-busy-card");
    let mut s = Service::new(&d);
    let read = |now| match now {
        0 => off(),
        60 => status(Battery::Charging),
        64 => busy(),
        _ => charging(40),
    };
    s.at(&SLOW, |now| if now < 60 { Probe::Off } else { Probe::On }, read);
    assert_eq!(s.sent, [(68, Notice::On { percent: Some(40), charging: true })]);
    assert_eq!(s.reads, [0, 60, 64, 68]);
    // Busy at the very first reading after it was switched on.
    let d = new_temp_dir("step-busy-first");
    let mut s = Service::new(&d);
    let read = |now| match now {
        0 => off(),
        56 => busy(),
        _ => level(64),
    };
    s.at(&[0, 56, 60, 64, 68], |now| if now < 56 { Probe::Off } else { Probe::On }, read);
    assert_eq!(s.sent, [(60, card(64))]);
}

/// A card that could not be read for long is dropped: neither quick reading for ever nor a late card.
#[test]
fn a_card_that_waited_too_long_is_dropped() {
    let d = new_temp_dir("step-stale");
    let mut s = Service::new(&d);
    let read = |now| match now {
        0 => off(),
        60 => status(Battery::Charging),
        63..=119 => busy(),
        _ => charging(40),
    };
    s.run(0, 180, |now| if now < 60 { Probe::Off } else { Probe::On }, read);
    assert_eq!(s.sent, []);
    // Quick readings stop; after that once a minute.
    assert_eq!(s.reads, [0, 60, 63, 66, 69, 72, 75, 78, 138]);
}

#[test]
fn the_quick_check_asks_two_messages() {
    let answer = |setup: fn(&mut FakeG733)| {
        let mut fake = FakeG733::new();
        setup(&mut fake);
        let mut h = Hidpp::new(fake);
        let probe = watch::probe_with(&mut h);
        (probe, h.transport.sent.len())
    };
    assert_eq!(answer(|_| {}), (Probe::On, 2));
    assert_eq!(answer(|f| f.faults.off = true), (Probe::Off, 2));
    assert_eq!(answer(|f| f.faults.off_hidpp10 = true).0, Probe::Off);
    assert_eq!(answer(|f| f.faults.silent = true), (Probe::Off, 1));
    assert_eq!(answer(|f| f.faults.error_on = vec![0x1F20]).0, Probe::Unknown);
}

#[test]
fn the_card_opens_lhub_by_name_only_when_it_is_in_path() {
    let d = new_temp_dir("argv");
    let exe = std::path::Path::new("/opt/x/lhub");
    let path = std::env::join_paths([d.join("none"), d.to_path_buf()]).unwrap();
    assert_eq!(watch::exec_argv(Some(&path), exe), ["/opt/x/lhub", "--tab", "slusalice"]);
    std::fs::write(d.join("lhub"), "").unwrap();
    std::fs::set_permissions(d.join("lhub"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(watch::exec_argv(Some(&path), exe), ["lhub", "--tab", "slusalice"]);
    assert_eq!(watch::exec_argv(None, exe)[0], "/opt/x/lhub");
}
