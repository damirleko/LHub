//! Tests with fake devices: a fake ratbagd bus and a fake headsetcontrol.
//! The fakes record every call so the tests can prove nothing is written.

use std::cell::RefCell;
use std::collections::HashMap;

use lhub::headset::{self, Battery, CmdOutput, CommandRunner, HeadsetStatus};
use lhub::labels;
use lhub::mouse::{self, BusError, Dpi, LedMode, MacroEvent, Mapping, MouseStatus, PropValue, PropertyBus, Props};

// ---------------------------------------------------------------------------
// Fake ratbagd
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeBus {
    objects: HashMap<(String, String), Props>,
    fail: Option<BusError>,
    calls: RefCell<Vec<String>>,
}

impl PropertyBus for FakeBus {
    fn get_all(&self, path: &str, iface: &str) -> Result<Props, BusError> {
        self.calls.borrow_mut().push(format!("GetAll {path} {iface}"));
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        self.objects
            .get(&(path.to_string(), iface.to_string()))
            .cloned()
            .ok_or_else(|| BusError::Call(format!("no object {path}")))
    }
}

fn u(v: u32) -> PropValue {
    PropValue::U32(v)
}
fn b(v: bool) -> PropValue {
    PropValue::Bool(v)
}
fn s(v: &str) -> PropValue {
    PropValue::Str(v.into())
}
fn paths(v: &[String]) -> PropValue {
    PropValue::Array(v.iter().map(|p| PropValue::Path(p.clone())).collect())
}
fn st(v: Vec<PropValue>) -> PropValue {
    PropValue::Struct(v)
}
fn props(items: Vec<(&str, PropValue)>) -> Props {
    items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

const R: &str = "org.freedesktop.ratbag1.";

impl FakeBus {
    fn put(&mut self, path: &str, iface: &str, p: Props) {
        self.objects.insert((path.into(), format!("{R}{iface}")), p);
    }

    /// Adds a device; `profiles` = (active, report rate, dpis with (dpi, active, default, disabled)).
    fn add_device(&mut self, dev: &str, name: &str, model: &str, profiles: &[(bool, u32, Vec<(u32, bool, bool, bool)>)]) {
        let base = "/org/freedesktop/ratbag1";
        let mut ppaths = Vec::new();
        for (pi, (active, rate, dpis)) in profiles.iter().enumerate() {
            let pp = format!("{base}/profile/{dev}/p{pi}");
            let mut rpaths = Vec::new();
            for (ri, (dpi, a, d, dis)) in dpis.iter().enumerate() {
                let rp = format!("{base}/resolution/{dev}/p{pi}/r{ri}");
                self.put(&rp, "Resolution", props(vec![
                    ("Index", u(ri as u32)),
                    ("Resolution", u(*dpi)),
                    ("IsActive", b(*a)),
                    ("IsDefault", b(*d)),
                    ("IsDisabled", b(*dis)),
                ]));
                rpaths.push(rp);
            }
            let mut bpaths = Vec::new();
            let maps = [
                st(vec![u(1), u(1)]),
                st(vec![u(1), u(2)]),
                st(vec![u(1), u(3)]),
                st(vec![u(1), u(4)]),
                st(vec![u(1), u(5)]),
                st(vec![u(2), u((1 << 30) + 11)]),
                st(vec![u(4), PropValue::Array(vec![
                    st(vec![u(1), u(29)]),
                    st(vec![u(1), u(46)]),
                    st(vec![u(2), u(46)]),
                    st(vec![u(2), u(29)]),
                ])]),
                st(vec![u(3), u(30)]),
                st(vec![u(0), u(0)]),
            ];
            for (bi, m) in maps.iter().enumerate() {
                let bp = format!("{base}/button/{dev}/p{pi}/b{bi}");
                self.put(&bp, "Button", props(vec![("Index", u(bi as u32)), ("Mapping", m.clone())]));
                bpaths.push(bp);
            }
            let lp = format!("{base}/led/{dev}/p{pi}/l0");
            self.put(&lp, "Led", props(vec![
                ("Index", u(0)),
                ("Mode", u(3)),
                ("Color", st(vec![u(0), u(220), u(255)])),
                ("Brightness", u(255)),
                ("EffectDuration", u(8000)),
            ]));
            self.put(&pp, "Profile", props(vec![
                ("Index", u(pi as u32)),
                ("Name", s("")),
                ("IsActive", b(*active)),
                ("Disabled", b(false)),
                ("ReportRate", u(*rate)),
                ("ReportRates", PropValue::Array(vec![u(125), u(250), u(500), u(1000)])),
                ("Resolutions", paths(&rpaths)),
                ("Buttons", paths(&bpaths)),
                ("Leds", paths(&[lp])),
            ]));
            ppaths.push(pp);
        }
        let dp = format!("{base}/device/{dev}");
        self.put(&dp, "Device", props(vec![
            ("Name", s(name)),
            ("Model", s(model)),
            ("FirmwareVersion", s("")),
            ("Profiles", paths(&ppaths)),
        ]));
        let mut devices = match self.objects.get(&(base.to_string(), format!("{R}Manager"))) {
            Some(m) => match m.get("Devices") {
                Some(PropValue::Array(a)) => a.clone(),
                _ => vec![],
            },
            None => vec![],
        };
        devices.push(PropValue::Path(dp));
        self.put(base, "Manager", props(vec![("Devices", PropValue::Array(devices))]));
    }

    fn empty_manager(&mut self) {
        self.put("/org/freedesktop/ratbag1", "Manager", props(vec![("Devices", PropValue::Array(vec![]))]));
    }
}

fn g502_bus() -> FakeBus {
    let mut bus = FakeBus::default();
    // ratbagd also lists the G733 as a "mouse"; it must be ignored.
    bus.add_device("hidraw3", "Logitech G733 Gaming Headset", "usb:046d:0ab5:0", &[(true, 0, vec![])]);
    bus.add_device(
        "hidraw0",
        "Logitech G502 HERO Gaming Mouse",
        "usb:046d:c08b:0",
        &[
            (false, 1000, vec![(1200, false, false, false), (2400, true, true, false), (100, false, false, true)]),
            (true, 500, vec![(400, false, false, false), (800, true, false, false), (1600, false, true, false)]),
        ],
    );
    bus
}

#[test]
fn reads_g502_profiles_dpi_rate_buttons_leds() {
    let bus = g502_bus();
    let MouseStatus::Ready(m) = mouse::read_mouse(&bus) else { panic!("expected ready") };
    assert_eq!(m.name, "Logitech G502 HERO Gaming Mouse");
    assert_eq!(m.profiles.len(), 2);
    let active = m.active_profile().unwrap();
    assert_eq!(active.index, 1);
    assert_eq!(active.report_rate, Some(500));
    assert_eq!(active.report_rates, vec![125, 250, 500, 1000]);
    let dpis: Vec<_> = active.resolutions.iter().map(|r| r.dpi.clone()).collect();
    assert_eq!(dpis, vec![Dpi::Single(400), Dpi::Single(800), Dpi::Single(1600)]);
    assert!(active.resolutions[1].active);
    assert!(active.resolutions[2].default);
    assert!(m.profiles[0].resolutions[2].disabled);

    assert_eq!(active.buttons[3].mapping, Mapping::Button(4));
    assert_eq!(active.buttons[5].mapping, Mapping::Special((1 << 30) + 11));
    assert_eq!(
        active.buttons[6].mapping,
        Mapping::Macro(vec![MacroEvent::Press(29), MacroEvent::Press(46), MacroEvent::Release(46), MacroEvent::Release(29)])
    );
    assert_eq!(active.buttons[7].mapping, Mapping::Key(30));
    assert_eq!(active.buttons[8].mapping, Mapping::None);

    assert_eq!(active.leds[0].mode, LedMode::Breathing);
    assert_eq!(active.leds[0].color, (0, 220, 255));
}

#[test]
fn reading_never_writes() {
    let bus = g502_bus();
    let _ = mouse::read_mouse(&bus);
    let calls = bus.calls.borrow();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|c| c.starts_with("GetAll ")), "only GetAll may be called: {calls:?}");
}

#[test]
fn mouse_not_connected_when_only_other_devices() {
    let mut bus = FakeBus::default();
    bus.add_device("hidraw3", "Logitech G733 Gaming Headset", "usb:046d:0ab5:0", &[(true, 0, vec![])]);
    assert_eq!(mouse::read_mouse(&bus), MouseStatus::NotConnected);

    let mut empty = FakeBus::default();
    empty.empty_manager();
    assert_eq!(mouse::read_mouse(&empty), MouseStatus::NotConnected);
}

#[test]
fn ratbagd_missing_is_reported_not_faked() {
    let bus = FakeBus { fail: Some(BusError::ServiceMissing), ..Default::default() };
    assert!(matches!(mouse::read_mouse(&bus), MouseStatus::ServiceUnavailable(_)));
}

#[test]
fn half_answering_mouse_is_an_error() {
    let mut bus = g502_bus();
    // Remove one resolution object: the device "stops answering" mid-read.
    bus.objects.retain(|(p, _), _| !p.ends_with("hidraw0/p1/r1"));
    assert!(matches!(mouse::read_mouse(&bus), MouseStatus::Error(_)));
}

#[test]
fn croatian_labels() {
    assert_eq!(labels::mapping_text(&Mapping::Button(4)), "Natrag");
    assert_eq!(labels::mapping_text(&Mapping::Special((1 << 30) + 9)), "DPI gore");
    assert_eq!(labels::mapping_text(&Mapping::Special((1 << 30) + 13)), "Sljedeći profil");
    assert_eq!(
        labels::macro_text(&[MacroEvent::Press(29), MacroEvent::Press(46), MacroEvent::Release(46), MacroEvent::Release(29)]),
        "Makro: ↓Ctrl ↕C ↑Ctrl"
    );
    assert_eq!(Dpi::Xy(800, 800).label(), "800");
}

// ---------------------------------------------------------------------------
// Fake headsetcontrol
// ---------------------------------------------------------------------------

struct FakeHeadsetControl {
    reply: Result<CmdOutput, std::io::ErrorKind>,
    calls: RefCell<Vec<Vec<String>>>,
}

impl FakeHeadsetControl {
    fn json(text: &str) -> Self {
        FakeHeadsetControl {
            reply: Ok(CmdOutput { success: true, stdout: text.into(), stderr: String::new() }),
            calls: RefCell::new(vec![]),
        }
    }
}

impl CommandRunner for FakeHeadsetControl {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput> {
        let mut call = vec![program.to_string()];
        call.extend(args.iter().map(|a| a.to_string()));
        self.calls.borrow_mut().push(call);
        self.reply.clone().map_err(std::io::Error::from)
    }
}

fn g733_json(status: &str, battery_status: &str, level: i64, error: Option<&str>) -> String {
    let errors = error.map(|e| format!(r#","errors":{{"battery":"{e}"}}"#)).unwrap_or_default();
    format!(
        r#"{{"name":"HeadsetControl","version":"4.3.0","api_version":"1.9","device_count":1,"devices":[{{
        "status":"{status}","device":"Logitech G633/G635/G733/G933/G935","vendor":"Logitech",
        "product":"G733 Gaming Headset","id_vendor":"0x046d","id_product":"0x0ab5",
        "capabilities_str":["sidetone","battery","lights"],"readable_capabilities_str":[],
        "battery":{{"status":"{battery_status}","level":{level}}}{errors}}}]}}"#
    )
}

#[test]
fn headset_battery_level() {
    let fake = FakeHeadsetControl::json(&g733_json("success", "BATTERY_AVAILABLE", 74, None));
    let HeadsetStatus::Ready(h) = headset::read_headset(&fake) else { panic!() };
    assert_eq!(h.battery, Battery::Level { percent: 74, charging: false });
    assert!(h.can("sidetone") && h.can("lights"));
    assert_eq!(fake.calls.borrow()[0], vec!["headsetcontrol", "-o", "json"]);
}

#[test]
fn headset_charging() {
    let fake = FakeHeadsetControl::json(&g733_json("success", "BATTERY_CHARGING", 50, None));
    let HeadsetStatus::Ready(h) = headset::read_headset(&fake) else { panic!() };
    assert_eq!(h.battery, Battery::Level { percent: 50, charging: true });
    let fake = FakeHeadsetControl::json(&g733_json("success", "BATTERY_CHARGING", -1, None));
    let HeadsetStatus::Ready(h) = headset::read_headset(&fake) else { panic!() };
    assert_eq!(h.battery, Battery::Charging);
}

#[test]
fn headset_offline_shows_no_invented_value() {
    // This is the real output seen when the G733 is switched off.
    let fake = FakeHeadsetControl::json(&g733_json(
        "partial",
        "BATTERY_UNAVAILABLE",
        -1,
        Some("Device is offline or not responding"),
    ));
    let HeadsetStatus::Ready(h) = headset::read_headset(&fake) else { panic!() };
    assert_eq!(h.battery, Battery::Unavailable("Device is offline or not responding".into()));
    // A bogus level with an "available" status must not be shown either.
    let fake = FakeHeadsetControl::json(&g733_json("success", "BATTERY_AVAILABLE", -1, None));
    let HeadsetStatus::Ready(h) = headset::read_headset(&fake) else { panic!() };
    assert!(matches!(h.battery, Battery::Unavailable(_)));
}

#[test]
fn headset_not_connected_or_tool_missing() {
    let fake = FakeHeadsetControl::json(r#"{"device_count":0,"devices":[]}"#);
    assert_eq!(headset::read_headset(&fake), HeadsetStatus::NotConnected);

    let other = g733_json("success", "BATTERY_AVAILABLE", 80, None).replace("0x0ab5", "0x1234");
    assert_eq!(headset::read_headset(&FakeHeadsetControl::json(&other)), HeadsetStatus::NotConnected);

    let missing = FakeHeadsetControl { reply: Err(std::io::ErrorKind::NotFound), calls: RefCell::new(vec![]) };
    assert_eq!(headset::read_headset(&missing), HeadsetStatus::ToolMissing);

    let timeout = FakeHeadsetControl { reply: Err(std::io::ErrorKind::TimedOut), calls: RefCell::new(vec![]) };
    assert!(matches!(headset::read_headset(&timeout), HeadsetStatus::Error(_)));

    assert!(matches!(headset::read_headset(&FakeHeadsetControl::json("garbage")), HeadsetStatus::Error(_)));
}

/// headsetcontrol is now only used to read the battery. Sidetone and lighting moved to HID++
/// (tests in g733_hidpp.rs). This checks that nothing but the status read is ever run.
#[test]
fn headset_reading_never_sets_anything() {
    let fake = FakeHeadsetControl::json(&g733_json("success", "BATTERY_AVAILABLE", 74, None));
    let _ = headset::read_headset(&fake);
    assert_eq!(*fake.calls.borrow(), vec![vec!["headsetcontrol".to_string(), "-o".into(), "json".into()]]);
    for call in fake.calls.borrow().iter() {
        for forbidden in ["-s", "-l", "-e", "--sidetone", "--light", "--equalizer"] {
            assert!(!call.iter().any(|a| a == forbidden), "write flag used: {call:?}");
        }
    }
}
