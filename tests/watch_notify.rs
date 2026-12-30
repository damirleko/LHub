//! A notification program that does not answer must not stop the service. A private bus of its
//! own; alone in its file, because it changes DBUS_SESSION_BUS_ADDRESS of the whole process.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lhub::watch::{self, Notice};

#[test]
fn a_frozen_notification_program_is_given_up_on() {
    let mut bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon");
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim());
    // Owns the name and never answers.
    let frozen = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .build()
        .unwrap();

    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    std::thread::spawn(move || tx.send(watch::notify(&Notice::Full)));
    let result = rx.recv_timeout(Duration::from_secs(8));
    let took = start.elapsed();
    drop(frozen);
    let _ = bus.kill();
    let _ = bus.wait();
    assert!(matches!(result, Ok(Err(_))), "after {took:?}: {result:?}");
    assert!(took >= Duration::from_secs(4), "{took:?}: {result:?}");
}
