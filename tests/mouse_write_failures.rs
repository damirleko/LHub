//! Failures found in the mouse writing path: failed writes, partial reads and partial copies.

mod common;

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use lhub::backup;
use lhub::edit::{self, Timing};
use lhub::fake::{sample_g502, FakeRatbag};
use lhub::mouse::*;
use lhub::onboard::HidppMouse;

use common::{read, temp_dir};

/// Profile 4 in use on level 2; the change switches that level off.
fn switch_off_the_level_in_use(base: &Mouse) -> Mouse {
    let mut e = base.clone();
    e.profiles[3].resolutions[1].disabled = true;
    e
}

#[test]
fn a_failed_write_does_not_move_the_level() {
    for kind in ["set refused", "write never arrives"] {
        let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
        let mut hw = HidppMouse::new(bus.hw());
        let base = read(&bus);
        if kind == "set refused" {
            bus.faults.borrow_mut().fail_set = Some("IsDisabled".into());
        } else {
            bus.faults.borrow_mut().write_fails = true;
        }
        let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("level"), &base, &switch_off_the_level_in_use(&base), Timing::TEST);
        assert!(!out.ok(), "{kind}");
        assert_eq!(bus.real_now(), (3, 1), "{kind}: the mouse stays where it was");
        assert!(out.notes.is_empty(), "{kind}: {:?}", out.notes);
    }
}

/// The write reaches the mouse, but Commit still reports a failure.
struct WrittenButFailed {
    inner: FakeRatbag,
}

impl PropertyBus for WrittenButFailed {
    fn get_all(&self, path: &str, iface: &str) -> Result<Props, BusError> {
        self.inner.get_all(path, iface)
    }
}

impl RatbagBus for WrittenButFailed {
    fn set_property(&self, p: &str, i: &str, n: &str, v: PropValue) -> Result<(), BusError> {
        self.inner.set_property(p, i, n, v)
    }
    fn call_u32(&self, p: &str, i: &str, m: &str) -> Result<u32, BusError> {
        let r = self.inner.call_u32(p, i, m);
        if m != "Commit" {
            return r;
        }
        let profile = self.inner.working.borrow().profiles[0].path.clone();
        for _ in 0..10 {
            self.inner.get_all(&profile, iface::PROFILE)?;
        }
        Ok(1)
    }
}

#[test]
fn a_level_that_really_went_off_is_left_after_a_failed_write() {
    let bus = WrittenButFailed { inner: FakeRatbag::new(sample_g502()).with_real(3, 1) };
    let mut hw = HidppMouse::new(bus.inner.hw());
    let base = read(&bus);
    let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("partial"), &base, &switch_off_the_level_in_use(&base), Timing::TEST);
    assert!(out.error.is_some());
    assert!(bus.inner.committed.borrow().profiles[3].resolutions[1].disabled);
    let default = base.profiles[3].resolutions.iter().find(|r| r.default).unwrap().index;
    assert_eq!(bus.inner.real_now(), (3, default));
    assert_eq!(out.notes.len(), 1, "{:?}", out.notes);
}

/// After Commit ratbagd reports the mouse without some part of it.
struct Shrinks {
    inner: FakeRatbag,
    after: Cell<bool>,
    what: &'static str,
}

impl PropertyBus for Shrinks {
    fn get_all(&self, p: &str, i: &str) -> Result<Props, BusError> {
        let mut r = self.inner.get_all(p, i)?;
        if self.after.get() && r.contains_key(self.what) {
            let gone = if self.what == "ReportRate" { PropValue::U32(0) } else { PropValue::Array(vec![]) };
            r.insert(self.what.into(), gone);
        }
        Ok(r)
    }
}

impl RatbagBus for Shrinks {
    fn set_property(&self, p: &str, i: &str, n: &str, v: PropValue) -> Result<(), BusError> {
        self.inner.set_property(p, i, n, v)
    }
    fn call_u32(&self, p: &str, i: &str, m: &str) -> Result<u32, BusError> {
        let r = self.inner.call_u32(p, i, m);
        if m == "Commit" {
            self.after.set(true)
        }
        r
    }
}

#[test]
fn missing_parts_after_writing_are_not_success() {
    for what in ["Profiles", "Resolutions", "Buttons", "Leds", "ReportRate"] {
        let bus = Shrinks { inner: FakeRatbag::new(sample_g502()).with_real(3, 1), after: Cell::new(false), what };
        let mut hw = HidppMouse::new(bus.inner.hw());
        let base = read(&bus);
        let mut e = base.clone();
        e.profiles[1].buttons[5].mapping = Mapping::Button(3);
        e.profiles[1].report_rate = Some(500);
        let out = edit::apply_changes(&bus, Some(&mut hw), &temp_dir("shrink"), &base, &e, Timing::TEST);
        assert!(!out.ok(), "{what}: {:?}", out.mismatches);
    }
}

#[test]
fn an_incomplete_first_copy_stops_writing_and_restoring() {
    for kind in ["no profiles", "no buttons", "one profile short"] {
        let dir = temp_dir("copy");
        let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
        let mut hw = HidppMouse::new(bus.hw());
        let base = read(&bus);
        backup::ensure_first_copy(&dir, &base).unwrap();
        let mut copy = backup::load_first_copy(&dir).unwrap().unwrap();
        match kind {
            "no profiles" => copy.mouse.profiles.clear(),
            "no buttons" => copy.mouse.profiles.iter_mut().for_each(|p| p.buttons.clear()),
            _ => {
                copy.mouse.profiles.pop();
            }
        }
        std::fs::write(backup::first_copy_path(&dir), serde_json::to_string(&copy).unwrap()).unwrap();
        let mut e = base.clone();
        e.profiles[1].buttons[5].mapping = Mapping::Button(3);
        for out in [
            edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST),
            edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST),
        ] {
            assert!(!out.wrote, "{kind}");
            assert!(out.error.as_deref().is_some_and(|e| e.contains("nepotpuna")), "{kind}: {:?}", out.error);
        }
    }
}

#[test]
fn a_partial_read_does_not_become_the_first_copy() {
    let dir = temp_dir("new-partial");
    let mut m = sample_g502();
    for p in &mut m.profiles {
        p.leds.clear();
    }
    m.profiles[2].buttons.clear();
    let bus = FakeRatbag::new(m).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].report_rate = Some(500);
    let out = edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST);
    assert!(!out.wrote, "{:?}", out.error);
    assert_eq!(backup::load_first_copy(&dir), Ok(None));
}

/// After a write the mouse refused, "Vrati" must try again, not say that all is back already.
#[test]
fn failed_restore_can_be_repeated() {
    let dir = temp_dir("again");
    let bus = FakeRatbag::new(sample_g502()).with_real(3, 1);
    let mut hw = HidppMouse::new(bus.hw());
    let base = read(&bus);
    let mut e = base.clone();
    e.profiles[1].report_rate = Some(500);
    assert!(edit::apply_changes(&bus, Some(&mut hw), &dir, &base, &e, Timing::TEST).ok());
    bus.faults.borrow_mut().write_fails = true;
    assert!(!edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST).ok());
    bus.faults.borrow_mut().write_fails = false;
    // Honest until ratbagd reads the mouse again: neither "all is back" nor a blind write.
    let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST);
    assert!(!out.ok() && !out.wrote, "says that the mouse has to be plugged in again");
    bus.replug();
    let out = edit::restore_first_copy(&bus, Some(&mut hw), &dir, Timing::TEST);
    assert!(out.ok() && out.wrote, "{:?}", out.error);
    assert_eq!(bus.committed.borrow().profiles[1].report_rate, Some(1000));
}

/// What goes wrong in the first read of the mouse after Commit.
#[derive(Clone, Copy, PartialEq)]
enum FirstRead {
    Good,
    Fails,
    Differs,
}

/// Notes when Commit was called and when the mouse was read after it.
struct Timed {
    inner: FakeRatbag,
    first_read: FirstRead,
    commit_fails: bool,
    committed_at: Cell<Option<Instant>>,
    /// Start of every read of the whole mouse after Commit.
    reads: RefCell<Vec<Instant>>,
}

impl Timed {
    fn new(first_read: FirstRead, commit_fails: bool) -> Timed {
        let inner = FakeRatbag::new(sample_g502()).with_real(3, 1);
        Timed { inner, first_read, commit_fails, committed_at: Cell::new(None), reads: RefCell::default() }
    }

    fn write_report_rate(&self, name: &str, settle: Duration) -> edit::Outcome {
        let mut hw = HidppMouse::new(self.inner.hw());
        let base = read(self);
        let mut e = base.clone();
        e.profiles[1].report_rate = Some(500);
        let timing = Timing { settle, ..Timing::TEST };
        edit::apply_changes(self, Some(&mut hw), &temp_dir(name), &base, &e, timing)
    }
}

impl PropertyBus for Timed {
    fn get_all(&self, p: &str, i: &str) -> Result<Props, BusError> {
        let committed = self.committed_at.get().is_some();
        if committed && i == iface::DEVICE {
            self.reads.borrow_mut().push(Instant::now());
            if self.first_read == FirstRead::Fails && self.reads.borrow().len() == 1 {
                return Err(BusError::Call("lost".into()));
            }
        }
        let mut r = self.inner.get_all(p, i)?;
        if self.first_read == FirstRead::Differs && self.reads.borrow().len() == 1 && r.contains_key("ReportRate") {
            r.insert("ReportRate".into(), PropValue::U32(125));
        }
        Ok(r)
    }
}

impl RatbagBus for Timed {
    fn set_property(&self, p: &str, i: &str, n: &str, v: PropValue) -> Result<(), BusError> {
        self.inner.set_property(p, i, n, v)
    }
    fn call_u32(&self, p: &str, i: &str, m: &str) -> Result<u32, BusError> {
        let r = self.inner.call_u32(p, i, m);
        if m != "Commit" {
            return r;
        }
        self.committed_at.set(Some(Instant::now()));
        if self.commit_fails {
            Ok(1)
        } else {
            r
        }
    }
}

#[test]
fn a_confirmed_write_is_read_back_at_once() {
    let settle = Duration::from_secs(10);
    let bus = Timed::new(FirstRead::Good, false);
    let start = Instant::now();
    let out = bus.write_report_rate("at-once", settle);
    let took = start.elapsed();
    assert!(out.ok(), "{:?} {:?}", out.error, out.mismatches);
    assert_eq!(out.readback.as_ref().unwrap().profiles[1].report_rate, Some(500));
    assert!(took < settle / 2, "waited although the write was confirmed: {took:?}");
}

#[test]
fn a_bad_first_read_is_repeated_after_the_settle_pause() {
    let settle = Duration::from_millis(100);
    for (kind, first_read) in [("read fails", FirstRead::Fails), ("values differ", FirstRead::Differs)] {
        let bus = Timed::new(first_read, false);
        let out = bus.write_report_rate("retry", settle);
        assert!(out.ok(), "{kind}: {:?} {:?}", out.error, out.mismatches);
        let reads = bus.reads.borrow();
        assert_eq!(reads.len(), 2, "{kind}");
        assert!(reads[1] - reads[0] >= settle, "{kind}: {:?}", reads[1] - reads[0]);
    }
}

#[test]
fn a_failed_commit_still_waits_before_reading_back() {
    let settle = Duration::from_millis(100);
    let bus = Timed::new(FirstRead::Good, true);
    let out = bus.write_report_rate("refused", settle);
    assert!(out.error.is_some());
    let waited = bus.reads.borrow()[0] - bus.committed_at.get().unwrap();
    assert!(waited >= settle, "{waited:?}");
}
