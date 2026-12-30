//! `lhub --pozadina`: notifications, the shared file and the headset lock. No devices, no D-Bus.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

/// Feeds the statuses one by one and returns every notice that was sent.
fn notices(name: &str, statuses: &[HeadsetStatus]) -> Vec<Notice> {
    let d = dir(name);
    let mut w = Watcher::new(d.join(watch::FILE));
    let mut sent = vec![];
    for s in statuses {
        w.tick(s, 1, &mut |n| {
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
        w.tick(&level(10), 1, &mut |_| {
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
        w.tick(&s, 7, &mut |_| Ok(())).unwrap();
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
    w.tick(&level(50), 1, &mut |_| Ok(())).unwrap();
    let old = std::fs::File::open(&path).unwrap();
    w.tick(&level(49), 2, &mut |_| Ok(())).unwrap();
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
    w.tick(&level(50), 1, &mut |_| Ok(())).unwrap();
    w.tick(&HeadsetStatus::Error(headset::BUSY.into()), 61, &mut |_| Ok(())).unwrap();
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
