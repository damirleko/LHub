//! What the card looks like on the bus. A private bus of its own; alone in its file, because it
//! changes DBUS_SESSION_BUS_ADDRESS of the whole process.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use lhub::watch::{self, Notice};
use zbus::zvariant::OwnedValue;

type Sent = (String, String, String, String, HashMap<String, OwnedValue>);

/// The private bus, ended also when the test fails.
struct Bus(std::process::Child);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Daemon(mpsc::Sender<Sent>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Daemon {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        _replaces: u32,
        icon: String,
        title: String,
        body: String,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        self.0.send((app, icon, title, body, hints)).unwrap();
        1
    }
}

#[test]
fn the_card_carries_the_agreed_hints() {
    let mut bus = Bus(Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("dbus-daemon"));
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim());
    let (tx, rx) = mpsc::channel();
    let server = zbus::blocking::connection::Builder::session()
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", Daemon(tx))
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .build()
        .unwrap();

    let send = |n: Notice| {
        watch::notify(&n).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    };
    let text = |hints: &HashMap<String, OwnedValue>, key: &str| {
        serde_json::from_str::<serde_json::Value>(<&str>::try_from(&hints[key]).unwrap()).unwrap()
    };

    let (app, icon, title, body, hints) = send(Notice::On { percent: Some(64), charging: false });
    assert_eq!((app.as_str(), icon.as_str()), ("LHub", "io.github.damirleko.LHub"));
    assert_eq!((title.as_str(), body.as_str()), ("G733: 64 %", ""));
    assert_eq!(hints.len(), 3);
    assert_eq!(text(&hints, "x-lhub-headset"), serde_json::json!({"percent": 64, "charging": false}));
    assert!(bool::try_from(&hints["transient"]).unwrap());
    let argv: Vec<String> = serde_json::from_value(text(&hints, "omarchy-exec-argv")).unwrap();
    assert!(argv[0].starts_with('/') || argv[0] == "lhub", "{argv:?}");
    assert_eq!(argv[1..], ["--tab", "slusalice"]);

    let (.., title, _, hints) = send(Notice::On { percent: None, charging: true });
    assert_eq!(title, "G733: puni se");
    assert_eq!(text(&hints, "x-lhub-headset"), serde_json::json!({"percent": null, "charging": true}));

    for (muted, want) in [(true, "Mikrofon ugašen"), (false, "Mikrofon uključen")] {
        let (app, icon, title, body, hints) = send(Notice::Mic { muted });
        assert_eq!((app.as_str(), icon.as_str()), ("LHub", "io.github.damirleko.LHub"));
        assert_eq!((title.as_str(), body.as_str()), (want, ""));
        assert_eq!(hints.len(), 3);
        // A string holding JSON, as the shell reads it.
        assert_eq!(text(&hints, "x-lhub-mic"), serde_json::json!({ "muted": muted }));
        assert!(bool::try_from(&hints["transient"]).unwrap());
        let argv: Vec<String> = serde_json::from_value(text(&hints, "omarchy-exec-argv")).unwrap();
        assert_eq!(argv[1..], ["--tab", "slusalice"]);
    }

    // The other notices stay as they were.
    let (.., title, body, hints) = send(Notice::Low(12));
    assert_eq!((title.as_str(), body.as_str()), ("Slušalice: još 12 %", "Priključi punjač"));
    assert!(hints.is_empty(), "{hints:?}");

    drop(server);
}
