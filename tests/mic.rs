//! "Čisti mikrofon" against a fake pactl / systemctl / pw-cli and a temporary folder.
//! Nothing here touches the real sound system or ~/.config.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

use lhub::headset::{CmdOutput, CommandRunner};
use lhub::mic::{self, MicPaths};

const G733: &str = "alsa_input.usb-Logitech_G733_Gaming_Headset-00.mono-fallback";
const LAPTOP: &str = "alsa_input.pci-0000_10_00.6.analog-stereo";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("lhub-mic-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The sound system: the filter's source exists while the service runs and our file is there.
struct Fake {
    paths: MicPaths,
    default: RefCell<String>,
    sources: RefCell<Vec<String>>,
    active: Cell<bool>,
    enabled: Cell<bool>,
    /// Enabled only until the next restart of the computer (`enabled-runtime`).
    runtime: Cell<bool>,
    /// The threshold the running filter has.
    live: Cell<u32>,
    /// pw-cli accepts but changes nothing.
    deaf: Cell<bool>,
    /// The filter does not appear (plugin failed to load).
    no_node: Cell<bool>,
    /// Commands (program and arguments, as a prefix) that fail, and how many times.
    fail: RefCell<Vec<(String, u32)>>,
    log: RefCell<Vec<String>>,
}

impl Fake {
    fn new(dir: &Dir) -> Fake {
        let plugin = dir.0.join("librnnoise_ladspa.so");
        std::fs::write(&plugin, "").unwrap();
        Fake {
            paths: MicPaths {
                conf_dir: dir.0.join("pipewire/filter-chain.conf.d"),
                wants_link: dir.0.join("systemd/user/default.target.wants/filter-chain.service"),
                plugin,
                node_wait: Duration::from_millis(30),
                node_step: Duration::from_millis(1),
            },
            default: RefCell::new(G733.into()),
            sources: RefCell::new(vec![format!("{G733}.monitor"), LAPTOP.into(), G733.into()]),
            active: Cell::new(false),
            enabled: Cell::new(false),
            runtime: Cell::new(false),
            live: Cell::new(0),
            deaf: Cell::new(false),
            no_node: Cell::new(false),
            fail: RefCell::new(Vec::new()),
            log: RefCell::new(Vec::new()),
        }
    }

    fn file(&self) -> PathBuf {
        self.paths.conf_dir.join(mic::CONF_NAME)
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.file()).unwrap()
    }

    fn fail_on(&self, cmd: &str, times: u32) {
        self.fail.borrow_mut().push((cmd.into(), times));
    }

    fn ran(&self, prefix: &str) -> bool {
        self.log.borrow().iter().any(|l| l.starts_with(prefix))
    }

    fn node(&self) -> bool {
        self.active.get() && self.file().exists() && !self.no_node.get()
    }

    /// As PipeWire: the filter starts with what its file says.
    fn load(&self) {
        if let Some(v) = std::fs::read_to_string(self.file()).ok().and_then(|t| {
            let rest = t.split("\"VAD Threshold (%)\" =").nth(1)?;
            rest.split_whitespace().next()?.parse::<f64>().ok()
        }) {
            self.live.set(v as u32);
        }
    }
}

fn ok(stdout: impl Into<String>) -> CmdOutput {
    CmdOutput { success: true, stdout: stdout.into(), stderr: String::new() }
}

fn no(stderr: &str) -> CmdOutput {
    CmdOutput { success: false, stdout: String::new(), stderr: stderr.into() }
}

impl CommandRunner for Fake {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput> {
        let line = format!("{program} {}", args.join(" "));
        self.log.borrow_mut().push(line.clone());
        for (cmd, left) in self.fail.borrow_mut().iter_mut() {
            if *left > 0 && line.starts_with(cmd.as_str()) {
                *left -= 1;
                return Ok(no("pokvareno"));
            }
        }
        Ok(match (program, args) {
            ("pactl", ["get-default-source"]) => ok(format!("{}\n", self.default.borrow())),
            ("pactl", ["set-default-source", name]) => {
                if *name != mic::NODE_NAME && !self.sources.borrow().iter().any(|s| s == name) {
                    return Ok(no("No such entity"));
                }
                *self.default.borrow_mut() = name.to_string();
                ok("")
            }
            ("pactl", ["list", "short", "sources"]) => {
                let mut all = self.sources.borrow().clone();
                if self.node() {
                    all.push(mic::NODE_NAME.into());
                }
                ok(all.iter().enumerate().map(|(i, s)| format!("{i}\t{s}\tPipeWire\ts16le 1ch 48000Hz\tSUSPENDED\n")).collect::<String>())
            }
            ("systemctl", ["--user", "is-active", _]) => {
                if self.active.get() {
                    ok("active\n")
                } else {
                    CmdOutput { success: false, stdout: "inactive\n".into(), stderr: String::new() }
                }
            }
            ("systemctl", ["--user", "is-enabled", _]) => {
                if self.enabled.get() || self.paths.wants_link.exists() {
                    ok("enabled\n")
                } else if self.runtime.get() {
                    ok("enabled-runtime\n")
                } else {
                    CmdOutput { success: false, stdout: "disabled\n".into(), stderr: String::new() }
                }
            }
            ("systemctl", ["--user", "add-wants", "default.target", _]) => {
                std::fs::create_dir_all(self.paths.wants_link.parent().unwrap())?;
                std::fs::write(&self.paths.wants_link, "")?;
                ok("")
            }
            ("systemctl", ["--user", "daemon-reload"]) => ok(""),
            ("systemctl", ["--user", "restart", _]) => {
                self.active.set(true);
                self.load();
                ok("")
            }
            ("systemctl", ["--user", "try-restart", _]) => {
                self.load();
                ok("")
            }
            ("systemctl", ["--user", "stop", _]) => {
                self.active.set(false);
                ok("")
            }
            ("pw-cli", ["set-param", "lhub_mikrofon.input", "Props", json]) => {
                if !self.deaf.get() {
                    let v = json.split("(%)\"").nth(1).and_then(|r| r.split_whitespace().next()).unwrap();
                    self.live.set(v.parse::<f64>().unwrap() as u32);
                }
                ok("")
            }
            ("pw-cli", ["enum-params", "lhub_mikrofon.input", "Props"]) => ok(format!(
                "      String \"rnnoise:VAD Threshold (%)\"\n        Int {}\n      String \"rnnoise:Other\"\n        Int 7\n",
                self.live.get()
            )),
            _ => panic!("unexpected command: {line}"),
        })
    }
}

fn assert_untouched(f: &Fake, why: &str) {
    assert!(!f.file().exists(), "{why}: no file of ours left");
    assert!(!f.paths.wants_link.exists(), "{why}: no autostart left");
    assert!(!f.active.get(), "{why}: service not running");
    assert_eq!(*f.default.borrow(), G733, "{why}: default source as before");
}

#[test]
fn off_the_first_time() {
    let d = Dir::new("first");
    let f = Fake::new(&d);
    let s = mic::status(&f, &f.paths);
    assert!(!s.on && s.available);
    assert_eq!(s.threshold, 50);
}

#[test]
fn enable_writes_starts_and_takes_the_default() {
    let d = Dir::new("enable");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    assert_eq!(*f.default.borrow(), mic::NODE_NAME);
    assert!(f.active.get() && f.paths.wants_link.exists(), "runs now and after the next login");
    let t = f.text();
    for part in [
        "libpipewire-module-filter-chain",
        "librnnoise_ladspa",
        "noise_suppressor_mono",
        "\"VAD Threshold (%)\" = 50.0",
        "media.class = Audio/Source",
        "LHub čisti mikrofon",
        &format!("target.object = \"{G733}\""),
        "node.dont-fallback = true",
    ] {
        assert!(t.contains(part), "{part}: {t}");
    }
    assert!(!t.contains("pipewire.socket"));
    let s = mic::status(&f, &f.paths);
    assert!(s.on);
    assert_eq!(s.threshold, 50);
    assert!(!f.ran("systemctl --user enable") && !f.ran("systemctl --user disable"), "Also= units stay alone");
}

#[test]
fn enable_again_keeps_the_remembered_source() {
    let d = Dir::new("again");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    mic::enable(&f, &f.paths, 70).unwrap();
    assert_eq!(mic::status(&f, &f.paths).threshold, 70);
    mic::disable(&f, &f.paths).unwrap();
    assert_untouched(&f, "after on, on, off");
}

#[test]
fn disable_restores_everything() {
    let d = Dir::new("disable");
    let f = Fake::new(&d);
    *f.default.borrow_mut() = LAPTOP.into();
    mic::enable(&f, &f.paths, 50).unwrap();
    mic::disable(&f, &f.paths).unwrap();
    assert_eq!(*f.default.borrow(), LAPTOP);
    assert!(!f.file().exists() && !f.paths.wants_link.exists() && !f.active.get());
    assert!(!mic::status(&f, &f.paths).on);
}

#[test]
fn disable_leaves_a_default_the_user_changed() {
    let d = Dir::new("changed");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    *f.default.borrow_mut() = LAPTOP.into();
    f.log.borrow_mut().clear();
    mic::disable(&f, &f.paths).unwrap();
    assert_eq!(*f.default.borrow(), LAPTOP);
    assert!(!f.ran("pactl set-default-source"));
}

#[test]
fn disable_when_the_remembered_source_is_gone() {
    let d = Dir::new("gone");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    f.sources.borrow_mut().retain(|s| s != G733);
    mic::disable(&f, &f.paths).unwrap();
    assert!(!f.file().exists() && !f.active.get());
}

#[test]
fn another_persons_file_keeps_the_service() {
    let d = Dir::new("other");
    let f = Fake::new(&d);
    std::fs::create_dir_all(&f.paths.conf_dir).unwrap();
    let other = f.paths.conf_dir.join("10-moj.conf");
    std::fs::write(&other, "moje").unwrap();
    mic::enable(&f, &f.paths, 50).unwrap();
    mic::disable(&f, &f.paths).unwrap();
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "moje");
    assert!(f.active.get(), "their filter keeps running");
    assert!(f.ran("systemctl --user try-restart"), "ours is unloaded");
    assert!(!f.ran("systemctl --user stop"));
    assert!(!f.file().exists());
}

#[test]
fn a_service_the_user_enabled_stays() {
    let d = Dir::new("enabled");
    let f = Fake::new(&d);
    f.enabled.set(true);
    f.active.set(true);
    mic::enable(&f, &f.paths, 50).unwrap();
    assert!(!f.ran("systemctl --user add-wants"));
    mic::disable(&f, &f.paths).unwrap();
    assert!(f.active.get() && !f.ran("systemctl --user stop"));
}

#[test]
fn a_file_with_our_name_that_is_not_ours() {
    let d = Dir::new("notours");
    let f = Fake::new(&d);
    std::fs::create_dir_all(&f.paths.conf_dir).unwrap();
    std::fs::write(f.file(), "tuđe").unwrap();
    assert!(mic::enable(&f, &f.paths, 50).is_err());
    assert!(mic::disable(&f, &f.paths).is_err());
    assert!(mic::set_threshold(&f, &f.paths, 10).is_err());
    assert_eq!(f.text(), "tuđe");
    assert_eq!(*f.default.borrow(), G733);
}

#[test]
fn missing_package() {
    let d = Dir::new("package");
    let f = Fake::new(&d);
    std::fs::remove_file(&f.paths.plugin).unwrap();
    assert!(!mic::status(&f, &f.paths).available);
    assert_eq!(mic::enable(&f, &f.paths, 50).unwrap_err(), mic::MISSING_PACKAGE);
    assert_untouched(&f, "no package");
}

#[test]
fn no_headset_microphone() {
    let d = Dir::new("nomic");
    let f = Fake::new(&d);
    f.sources.borrow_mut().retain(|s| !s.contains("G733"));
    let e = mic::enable(&f, &f.paths, 50).unwrap_err();
    assert!(e.contains("G733"), "{e}");
    assert!(!f.file().exists() && !f.active.get());
}

#[test]
fn every_failed_step_of_enable_goes_back() {
    for (i, step) in [
        "pactl list short sources",
        "pactl get-default-source",
        "systemctl --user add-wants",
        "systemctl --user restart",
        "pactl set-default-source",
    ]
    .iter()
    .enumerate()
    {
        let d = Dir::new(&format!("fail{i}"));
        let f = Fake::new(&d);
        f.fail_on(step, 1);
        let e = mic::enable(&f, &f.paths, 50).unwrap_err();
        assert!(e.contains("pokvareno"), "{step}: the reason is said: {e}");
        assert_untouched(&f, step);
    }
}

#[test]
fn filter_that_does_not_appear_goes_back() {
    let d = Dir::new("nonode");
    let f = Fake::new(&d);
    f.no_node.set(true);
    assert!(mic::enable(&f, &f.paths, 50).is_err());
    assert_untouched(&f, "no node");
}

#[test]
fn a_file_that_cannot_be_written() {
    let d = Dir::new("unwritable");
    let f = Fake::new(&d);
    // A file where the folder should be.
    std::fs::create_dir_all(f.paths.conf_dir.parent().unwrap()).unwrap();
    std::fs::write(&f.paths.conf_dir, "").unwrap();
    assert!(mic::enable(&f, &f.paths, 50).is_err());
    assert!(!f.active.get() && !f.paths.wants_link.exists());
}

#[test]
fn every_failed_step_of_disable_goes_back() {
    for (i, step) in ["pactl set-default-source", "systemctl --user daemon-reload", "systemctl --user stop"].iter().enumerate() {
        let d = Dir::new(&format!("off{i}"));
        let f = Fake::new(&d);
        mic::enable(&f, &f.paths, 40).unwrap();
        let before = f.text();
        f.fail_on(step, 1);
        let e = mic::disable(&f, &f.paths).unwrap_err();
        assert!(e.contains("pokvareno"), "{step}: {e}");
        assert_eq!(f.text(), before, "{step}");
        assert!(f.active.get() && f.paths.wants_link.exists(), "{step}: still on");
        assert_eq!(*f.default.borrow(), mic::NODE_NAME, "{step}");
        assert!(mic::status(&f, &f.paths).on, "{step}");
    }
}

#[test]
fn threshold_changes_without_a_restart() {
    let d = Dir::new("live");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    f.log.borrow_mut().clear();
    mic::set_threshold(&f, &f.paths, 80).unwrap();
    assert_eq!(f.live.get(), 80);
    assert!(f.text().contains("\"VAD Threshold (%)\" = 80.0"), "kept for the next login");
    assert!(!f.ran("systemctl --user restart"), "no break in the sound");
    assert_eq!(mic::status(&f, &f.paths).threshold, 80);
    // The plugin's highest value is 99; the slider still shows 100.
    mic::set_threshold(&f, &f.paths, 100).unwrap();
    assert_eq!(f.live.get(), 99);
    assert_eq!(mic::status(&f, &f.paths).threshold, 100);
    // Turning it off afterwards still knows what to give back.
    mic::disable(&f, &f.paths).unwrap();
    assert_untouched(&f, "after the slider");
}

#[test]
fn threshold_that_is_not_taken_restarts_the_filter() {
    let d = Dir::new("deaf");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    f.deaf.set(true);
    mic::set_threshold(&f, &f.paths, 20).unwrap();
    assert_eq!(f.live.get(), 20);
}

#[test]
fn threshold_that_fails_keeps_the_old_one() {
    let d = Dir::new("badlive");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    f.deaf.set(true);
    f.fail_on("systemctl --user restart", 1);
    assert!(mic::set_threshold(&f, &f.paths, 20).is_err());
    assert_eq!(mic::status(&f, &f.paths).threshold, 50);
    assert_eq!(f.live.get(), 50);
}

#[test]
fn status_is_off_when_the_filter_is_not_running() {
    let d = Dir::new("dead");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 30).unwrap();
    f.active.set(false);
    let s = mic::status(&f, &f.paths);
    assert!(!s.on);
    assert_eq!(s.threshold, 30);
}

/// A power cut can leave a file with our name and nothing in it: that is no file at all.
#[test]
fn an_empty_file_with_our_name_is_no_file() {
    let d = Dir::new("empty");
    let f = Fake::new(&d);
    std::fs::create_dir_all(&f.paths.conf_dir).unwrap();
    std::fs::write(f.file(), "").unwrap();
    assert!(mic::disable(&f, &f.paths).is_ok());
    assert!(!mic::status(&f, &f.paths).present);
    mic::enable(&f, &f.paths, 50).unwrap();
    assert!(mic::status(&f, &f.paths).on);
}

#[test]
fn enabled_only_for_now_still_gets_the_autostart() {
    let d = Dir::new("runtime");
    let f = Fake::new(&d);
    f.runtime.set(true);
    mic::enable(&f, &f.paths, 50).unwrap();
    assert!(f.paths.wants_link.exists(), "runs after the next login");
    mic::disable(&f, &f.paths).unwrap();
    assert!(!f.paths.wants_link.exists());
}

/// PipeWire reads only *.conf, so a backup copy is not a reason to keep the service.
#[test]
fn only_other_conf_files_keep_the_service() {
    let d = Dir::new("bak");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    std::fs::write(f.paths.conf_dir.join(format!("{}.bak", mic::CONF_NAME)), "x").unwrap();
    std::fs::write(f.paths.conf_dir.join("10-moj.conf.disabled"), "x").unwrap();
    mic::disable(&f, &f.paths).unwrap();
    assert_untouched(&f, "only leftovers beside ours");
}

#[test]
fn a_dead_filter_is_still_switched_on_and_can_be_switched_off() {
    let d = Dir::new("broken");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 30).unwrap();
    let s = mic::status(&f, &f.paths);
    assert_eq!((s.on, s.present, s.problem), (true, true, None));
    f.active.set(false);
    let s = mic::status(&f, &f.paths);
    assert_eq!((s.on, s.present, s.problem), (false, true, Some(mic::BROKEN)));
    // The package was removed meanwhile.
    std::fs::remove_file(&f.paths.plugin).unwrap();
    let s = mic::status(&f, &f.paths);
    assert_eq!((s.on, s.present, s.available), (false, true, false));
    mic::disable(&f, &f.paths).unwrap();
    assert!(!mic::status(&f, &f.paths).present);
    assert!(!f.file().exists() && !f.paths.wants_link.exists());
}

#[test]
fn status_says_when_another_microphone_is_the_default() {
    let d = Dir::new("otherdefault");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    *f.default.borrow_mut() = LAPTOP.into();
    let s = mic::status(&f, &f.paths);
    assert_eq!((s.on, s.problem), (true, Some(mic::OTHER_DEFAULT)));
    assert_eq!(*f.default.borrow(), LAPTOP, "the choice stays");
}

#[test]
fn status_says_when_the_headset_microphone_is_gone() {
    let d = Dir::new("noprofile");
    let f = Fake::new(&d);
    mic::enable(&f, &f.paths, 50).unwrap();
    // Another profile of the headset gives the source another name; the receiver out gives none.
    for sources in [vec!["alsa_input.usb-Logitech_G733_Gaming_Headset-00.stereo-fallback".to_string()], vec![]] {
        *f.sources.borrow_mut() = sources;
        *f.default.borrow_mut() = LAPTOP.into();
        assert_eq!(mic::status(&f, &f.paths).problem, Some(mic::NO_HEADSET));
    }
}
