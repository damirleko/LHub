//! The real runner waits for the headset lock. A fake `headsetcontrol` stands in; no device.
//! Alone in its file: it changes PATH and XDG_RUNTIME_DIR of the whole process.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lhub::g733::{self, ReadError};
use lhub::headset::{self, CommandRunner, SystemRunner};

use common::new_temp_dir;

#[test]
fn headsetcontrol_waits_for_the_headset_lock() {
    let d = new_temp_dir("runner");
    let tool = d.join("headsetcontrol");
    std::fs::write(&tool, "#!/bin/sh\necho ran\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", d.as_os_str());
    std::env::set_var("XDG_RUNTIME_DIR", d.as_os_str());

    let (tx, rx) = mpsc::channel();
    let holder = std::thread::spawn(move || {
        let lock = headset::lock_headset().unwrap().expect("a lock in the runtime directory");
        tx.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop(lock);
    });
    rx.recv().unwrap();
    let start = Instant::now();
    let out = SystemRunner::default().run("headsetcontrol", &["-o", "json"]).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(250), "{:?}", start.elapsed());
    assert_eq!(out.stdout.trim(), "ran");
    holder.join().unwrap();

    // A lock that stays taken is "busy", not a headset that answers wrongly. The node does not
    // exist: nothing is opened before the lock.
    let (tx, rx) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let holder = std::thread::spawn(move || {
        let _lock = headset::lock_headset().unwrap();
        tx.send(()).unwrap();
        released.recv().unwrap();
    });
    rx.recv().unwrap();
    let Err(err) = g733::open_nodes(vec![d.join("no-such-node")]) else { panic!("opened") };
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(err, ReadError::Busy);
    assert_eq!(err.text(), headset::BUSY);
}
