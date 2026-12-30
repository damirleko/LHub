//! `lhub --pozadina`: notifications, the shared file and the headset lock. No devices, no D-Bus.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lhub::g733::Charge;
use lhub::headset::{self, Battery, Headset, HeadsetStatus};
use lhub::watch::{self, Notice, Watcher};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lhub-watch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn status(battery: Battery) -> HeadsetStatus {
    HeadsetStatus::Ready(Headset {
        device: "test".into(),
        product: "G733".into(),
        capabilities: vec!["battery".into()],
        readable: vec![],
        battery,
    })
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

/// What the headset itself says in the same round: charging, unless it is full.
fn power(s: &HeadsetStatus) -> Option<Charge> {
    let HeadsetStatus::Ready(h) = s else { return None };
    match h.battery {
        Battery::Level { percent: 100, charging: true } => Some(Charge::Full),
        Battery::Level { charging: true, .. } | Battery::Charging => Some(Charge::Charging),
        Battery::Level { .. } => Some(Charge::Discharging),
        _ => None,
    }
}

/// Feeds the statuses one by one and returns every notice that was sent.
fn notices(name: &str, statuses: &[HeadsetStatus]) -> Vec<Notice> {
    let d = dir(name);
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for s in statuses {
        w.tick(s, power(s), 1, &mut |n| {
            sent.push(*n);
            Ok(())
        })
        .unwrap();
    }
    std::fs::remove_dir_all(d).unwrap();
    sent
}

#[test]
fn flicker_around_15_warns_once() {
    let s = [level(16), level(15), level(14), level(15), level(16), level(15)];
    assert_eq!(notices("flicker", &s), [Notice::Low(15)]);
}

#[test]
fn warns_again_at_5() {
    let s = [level(20), level(12), level(8), level(5), level(4), level(6), level(3)];
    assert_eq!(notices("five", &s), [Notice::Low(12), Notice::Low(5)]);
}

#[test]
fn first_reading_of_4_warns_once() {
    assert_eq!(notices("first4", &[level(4), level(4), level(3)]), [Notice::Low(4)]);
}

#[test]
fn rising_above_20_arms_again() {
    let s = [level(15), level(20), level(15), level(21), level(15)];
    assert_eq!(notices("rearm", &s), [Notice::Low(15), Notice::Low(15)]);
}

#[test]
fn charging_arms_again() {
    let s = [level(10), charging(11), level(12), status(Battery::Charging), level(13)];
    assert_eq!(notices("charge", &s), [Notice::Low(10), Notice::Low(12), Notice::Low(13)]);
}

#[test]
fn full_once_per_charge() {
    let s = [charging(99), charging(100), charging(100), off(), charging(100)];
    assert_eq!(notices("full", &s), [Notice::Full]);
    let s = [charging(100), level(100), charging(100), level(90), charging(100)];
    assert_eq!(notices("full2", &s), [Notice::Full, Notice::Full]);
}

#[test]
fn switching_off_and_on_does_not_repeat() {
    let s = [level(14), off(), HeadsetStatus::NotConnected, HeadsetStatus::Error("x".into()), level(14)];
    assert_eq!(notices("offon", &s), [Notice::Low(14)]);
}

#[test]
fn a_failed_notification_is_tried_again() {
    let d = dir("retry");
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut tries = 0;
    for _ in 0..3 {
        w.tick(&level(10), None, 1, &mut |_| {
            tries += 1;
            if tries == 1 { Err("no daemon".into()) } else { Ok(()) }
        })
        .unwrap();
    }
    assert_eq!(tries, 2);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn texts() {
    assert_eq!(Notice::Low(14).title(), "Slušalice: još 14 %");
    assert_eq!(Notice::Low(14).body(), "Priključi punjač");
    assert_eq!(Notice::Full.title(), "Slušalice su pune");
    assert_eq!(Notice::Full.body(), "Možeš isključiti punjač");
}

#[test]
fn shared_file_shape_for_every_status() {
    let d = dir("shape");
    let path = d.join("lhub").join(watch::FILE);
    let mut w = Watcher::new(path.clone());
    let cases = [
        (level(59), r#"{"version":1,"state":"on","percent":59,"charging":false,"updated":7}"#),
        (charging(80), r#"{"version":1,"state":"on","percent":80,"charging":true,"updated":7}"#),
        (status(Battery::Charging), r#"{"version":1,"state":"on","percent":null,"charging":true,"updated":7}"#),
        (off(), r#"{"version":1,"state":"off","percent":null,"charging":false,"updated":7}"#),
        (HeadsetStatus::NotConnected, r#"{"version":1,"state":"off","percent":null,"charging":false,"updated":7}"#),
        (HeadsetStatus::ToolMissing, r#"{"version":1,"state":"unknown","percent":null,"charging":false,"updated":7}"#),
        (HeadsetStatus::Error("x".into()), r#"{"version":1,"state":"unknown","percent":null,"charging":false,"updated":7}"#),
        (status(Battery::NotSupported), r#"{"version":1,"state":"unknown","percent":null,"charging":false,"updated":7}"#),
    ];
    for (s, want) in cases {
        w.tick(&s, None, 7, &mut |_| Ok(())).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), want, "{s:?}");
    }
    // Only the finished file is left behind.
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn shared_file_is_replaced_not_rewritten() {
    use std::os::unix::fs::MetadataExt;
    let d = dir("atomic");
    let path = d.join(watch::FILE);
    let mut w = Watcher::new(path.clone());
    w.tick(&level(50), None, 1, &mut |_| Ok(())).unwrap();
    let old = std::fs::File::open(&path).unwrap();
    w.tick(&level(49), None, 2, &mut |_| Ok(())).unwrap();
    // A reader that had the old file open still sees the whole old content.
    assert_ne!(old.metadata().unwrap().ino(), std::fs::metadata(&path).unwrap().ino());
    assert!(std::io::read_to_string(old).unwrap().contains("\"percent\":50"));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_busy_headset_is_not_off() {
    let d = dir("busy");
    let path = d.join(watch::FILE);
    let mut w = Watcher::new(path.clone());
    w.tick(&level(50), None, 1, &mut |_| Ok(())).unwrap();
    w.tick(&HeadsetStatus::Error(headset::BUSY.into()), None, 61, &mut |_| Ok(())).unwrap();
    // The round is skipped: the last reading stays, with its own time.
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"state\":\"on\"") && text.contains("\"updated\":1}"), "{text}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn lock_lets_only_one_reader_in() {
    let d = dir("lock");
    let path = d.join("x.lock");
    let held = headset::lock_file(&path, Duration::ZERO).unwrap();

    let p = path.clone();
    let err = std::thread::spawn(move || headset::lock_file(&p, Duration::from_millis(100)).map(drop))
        .join()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.to_string(), headset::BUSY);

    let (tx, rx) = mpsc::channel();
    let p = path.clone();
    let waiter = std::thread::spawn(move || {
        tx.send(()).unwrap();
        let start = Instant::now();
        headset::lock_file(&p, Duration::from_secs(10)).unwrap();
        start.elapsed()
    });
    rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    drop(held);
    assert!(waiter.join().unwrap() >= Duration::from_millis(150));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_thread_that_holds_the_lock_does_not_block_itself() {
    let d = dir("reentrant");
    let path = d.join("x.lock");
    let outer = headset::lock_file(&path, Duration::ZERO).unwrap();
    let inner = headset::lock_file(&path, Duration::ZERO).unwrap();
    drop(outer);
    let p = path.clone();
    let other = std::thread::spawn(move || headset::lock_file(&p, Duration::ZERO).is_ok());
    assert!(!other.join().unwrap(), "still held by the inner guard");
    drop(inner);
    let other = std::thread::spawn(move || headset::lock_file(&path, Duration::ZERO).is_ok());
    assert!(other.join().unwrap());
    std::fs::remove_dir_all(d).unwrap();
}

/// Like `notices`, with the headset's own state given for every round.
fn notices_with(name: &str, rounds: &[(HeadsetStatus, Option<Charge>)]) -> Vec<Notice> {
    let d = dir(name);
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for (s, c) in rounds {
        w.tick(s, *c, 1, &mut |n| {
            sent.push(*n);
            Ok(())
        })
        .unwrap();
    }
    std::fs::remove_dir_all(d).unwrap();
    sent
}

const DIS: Option<Charge> = Some(Charge::Discharging);
const CHG: Option<Charge> = Some(Charge::Charging);
const FULL: Option<Charge> = Some(Charge::Full);

/// headsetcontrol calls the full state "available", so only the headset knows it is full.
#[test]
fn full_comes_from_the_headset_state() {
    let s = [(charging(97), CHG), (charging(99), CHG), (level(99), FULL), (level(100), FULL)];
    assert_eq!(notices_with("state-full", &s), [Notice::Full]);
}

#[test]
fn a_hundred_percent_while_charging_is_not_full_yet() {
    let s = [(charging(99), CHG), (charging(100), CHG), (level(100), DIS)];
    assert_eq!(notices_with("state-early", &s), []);
}

#[test]
fn full_is_said_once_per_charge() {
    let s = [(level(100), FULL), (charging(100), CHG), (level(100), FULL), (level(100), DIS)];
    assert_eq!(notices_with("state-once", &s), [Notice::Full]);
    let s = [(level(100), FULL), (level(99), DIS), (level(100), FULL)];
    assert_eq!(notices_with("state-twice", &s), [Notice::Full, Notice::Full]);
}

#[test]
fn without_the_headset_state_full_is_not_guessed() {
    let s = [(charging(99), None), (charging(100), None)];
    assert_eq!(notices_with("state-none", &s), []);
}

#[test]
fn a_full_headset_on_the_charger_counts_as_charging() {
    let d = dir("state-file");
    let path = d.join(watch::FILE);
    let mut w = Watcher::new(path.clone());
    w.tick(&level(100), FULL, 7, &mut |_| Ok(())).unwrap();
    let want = r#"{"version":1,"state":"on","percent":100,"charging":true,"updated":7}"#;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    std::fs::remove_dir_all(d).unwrap();
}

const DAY: u64 = 86_400;

/// Every slice is one run of the service; the memory file stays between them.
fn runs(name: &str, runs: &[&[(HeadsetStatus, Option<Charge>, u64)]]) -> Vec<Vec<Notice>> {
    let d = dir(name);
    let memory = d.join("state").join("obavijesti.json");
    let all = runs
        .iter()
        .map(|rounds| {
            let mut w = Watcher::with_memory(d.join(watch::FILE), memory.clone());
            let mut sent = vec![];
            for (s, c, now) in rounds.iter() {
                w.tick(s, *c, *now, &mut |n| {
                    sent.push(*n);
                    Ok(())
                })
                .unwrap();
            }
            sent
        })
        .collect();
    std::fs::remove_dir_all(d).unwrap();
    all
}

#[test]
fn a_restart_repeats_nothing() {
    let low: &[_] = &[(level(10), DIS, 1000)];
    assert_eq!(runs("restart-low", &[low, low]), [vec![Notice::Low(10)], vec![]]);
    let full: &[_] = &[(level(100), FULL, 1000)];
    assert_eq!(runs("restart-full", &[full, full]), [vec![Notice::Full], vec![]]);
}

#[test]
fn the_memory_follows_the_rearm_rules() {
    let first: &[_] = &[(level(10), DIS, 1000)];
    for (name, then) in [("above", (level(21), DIS, 1100)), ("charger", (charging(11), CHG, 1100))] {
        let second: &[_] = &[then, (level(10), DIS, 1200)];
        assert_eq!(runs(name, &[first, second]), [vec![Notice::Low(10)], vec![Notice::Low(10)]], "{name}");
    }
}

#[test]
fn charged_while_the_service_was_down_warns_again() {
    let first: &[_] = &[(level(6), DIS, 1000)];
    let second: &[_] = &[(level(14), DIS, 2000)];
    assert_eq!(runs("charged-low", &[first, second]), [vec![Notice::Low(6)], vec![Notice::Low(14)]]);
    let first: &[_] = &[(level(100), FULL, 1000)];
    let second: &[_] = &[(charging(60), CHG, 2000), (level(100), FULL, 2100)];
    assert_eq!(runs("charged-full", &[first, second]), [vec![Notice::Full], vec![Notice::Full]]);
}

#[test]
fn an_old_or_future_memory_does_not_hold_a_warning_back() {
    for (name, saved, now) in [("old", 1000, 1000 + DAY), ("future", 10 * DAY, DAY)] {
        let first: &[_] = &[(level(10), DIS, saved)];
        let second: &[_] = &[(level(10), DIS, now)];
        assert_eq!(runs(name, &[first, second])[1], [Notice::Low(10)], "{name}");
    }
}

#[test]
fn a_damaged_memory_does_not_hold_a_warning_back() {
    let d = dir("damaged");
    let memory = d.join("obavijesti.json");
    std::fs::write(&memory, "{\"low\": tru").unwrap();
    let mut w = Watcher::with_memory(d.join(watch::FILE), memory.clone());
    let mut sent = vec![];
    w.tick(&level(10), DIS, 1000, &mut |n| {
        sent.push(*n);
        Ok(())
    })
    .unwrap();
    assert_eq!(sent, [Notice::Low(10)]);
    // Replaced by a good one, with no temporary file left.
    assert!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&memory).unwrap()).is_ok());
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_unsent_warning_is_not_remembered() {
    let d = dir("unsent");
    let memory = d.join("obavijesti.json");
    let mut w = Watcher::with_memory(d.join(watch::FILE), memory.clone());
    w.tick(&level(10), DIS, 1000, &mut |_| Err("no daemon".into())).unwrap();
    let mut w = Watcher::with_memory(d.join(watch::FILE), memory);
    let mut sent = vec![];
    w.tick(&level(10), DIS, 1100, &mut |n| {
        sent.push(*n);
        Ok(())
    })
    .unwrap();
    assert_eq!(sent, [Notice::Low(10)]);
    std::fs::remove_dir_all(d).unwrap();
}
