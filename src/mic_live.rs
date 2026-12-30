//! Is the G733 microphone muted? The headset does not tell (its button sends the same report for
//! muting and unmuting, sometimes none), but a muted microphone delivers exact zeros. A live one
//! can do so too, in silence (see `mic_button`), so only a longer run of zeros counts as muted.
//! The raw headset source is recorded with `parec` while somebody looks, and only looked at:
//! nothing is stored, printed or changed. A mute set on the computer counts as muted too.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::headset::{CommandRunner, SystemRunner};
use crate::mic;

const RATE: usize = 48_000;
/// This long with nothing but zeros is a muted microphone.
const MUTED_AFTER: usize = RATE / 2;
/// A recording may begin with empty samples, so the first verdict "muted" takes longer.
const FIRST_MUTED_AFTER: usize = RATE;
/// No samples for this long: nothing is known any more.
const STALL: Duration = Duration::from_secs(1);
/// How often the sources and their mute switches are asked, and how soon to try again.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// Longest the worker sleeps, so that it stops soon after it is asked to.
const TICK: Duration = Duration::from_millis(50);

/// What the samples say.
#[derive(Debug, Default)]
pub struct Detector {
    zeros: usize,
    muted: Option<bool>,
}

impl Detector {
    pub fn feed(&mut self, samples: &[f32]) {
        for s in samples {
            if *s != 0.0 {
                self.zeros = 0;
                self.muted = Some(false);
            } else {
                self.zeros = self.zeros.saturating_add(1);
                let need = if self.muted.is_none() { FIRST_MUTED_AFTER } else { MUTED_AFTER };
                if self.zeros >= need {
                    self.muted = Some(true);
                }
            }
        }
    }

    /// `None` until the samples have told.
    pub fn muted(&self) -> Option<bool> {
        self.muted
    }
}

const UNKNOWN: u8 = 0;
const LIVE: u8 = 1;
const MUTED: u8 = 2;

/// A running listener. Dropping it ends the recording.
pub struct Listener {
    stop: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
}

impl Listener {
    /// `Some(true)` muted, `Some(false)` live, `None` unknown.
    pub fn muted(&self) -> Option<bool> {
        match self.state.load(Ordering::SeqCst) {
            LIVE => Some(false),
            MUTED => Some(true),
            _ => None,
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Listens to the real headset.
pub fn listen() -> Listener {
    listen_with(Box::new(SystemRunner { timeout: Duration::from_secs(2) }), Box::new(parec))
}

/// The recording of `source` as raw mono floats on stdout.
fn parec(source: &str) -> Command {
    let mut c = Command::new("parec");
    c.args(["--raw", "--format=float32le", "--channels=1", "--latency-msec=50", "--client-name=LHub"]);
    c.arg(format!("--rate={RATE}"));
    c.arg(format!("--device={source}"));
    // Never moved to another microphone when the headset goes: that one would look "live".
    for p in ["node.dont-reconnect", "node.dont-fallback", "node.dont-move"] {
        c.arg(format!("--property={p}=true"));
    }
    c
}

type Recorder = Box<dyn Fn(&str) -> Command + Send>;

fn listen_with(runner: Box<dyn CommandRunner + Send>, recorder: Recorder) -> Listener {
    let listener = Listener { stop: Arc::default(), state: Arc::default() };
    let (stop, state) = (listener.stop.clone(), listener.state.clone());
    // If the thread cannot start, the state stays unknown.
    let _ = std::thread::Builder::new().name("lhub-mic".into()).spawn(move || {
        let state = Published(state);
        work(runner.as_ref(), &recorder, &stop, &state.0);
    });
    listener
}

/// Back to unknown when the worker ends, however it ends.
struct Published(Arc<AtomicU8>);

impl Drop for Published {
    fn drop(&mut self) {
        self.0.store(UNKNOWN, Ordering::SeqCst);
    }
}

/// The recording process; killed and collected when dropped.
struct Recording {
    child: Child,
    out: ChildStdout,
    source: String,
    detector: Detector,
    heard_at: Instant,
    /// Bytes of a sample cut in two by a read.
    rest: Vec<u8>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Recording {
    fn start(mut command: Command, source: &str) -> Option<Recording> {
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: prctl is safe to call between fork and exec. It ends the recording when this
        // thread does, also when the whole program is killed.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let mut child = command.spawn().ok()?;
        let out = child.stdout.take()?;
        Some(Recording {
            child,
            out,
            source: source.to_string(),
            detector: Detector::default(),
            heard_at: Instant::now(),
            rest: Vec::new(),
        })
    }

    /// Takes what has arrived, waiting at most `TICK`. False when the recording has ended.
    fn read(&mut self) -> bool {
        let mut fd = libc::pollfd { fd: self.out.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for a descriptor that stays open during the call.
        if unsafe { libc::poll(&mut fd, 1, TICK.as_millis() as libc::c_int) } <= 0 {
            return true;
        }
        let mut buf = [0u8; 16384];
        let n = match self.out.read(&mut buf) {
            Ok(0) | Err(_) => return false,
            Ok(n) => n,
        };
        // After a gap the recording starts anew, empty samples and all.
        if self.heard_at.elapsed() >= STALL {
            self.detector = Detector::default();
        }
        self.heard_at = Instant::now();
        self.rest.extend_from_slice(&buf[..n]);
        let (whole, _) = self.rest.as_chunks::<4>();
        let samples: Vec<f32> = whole.iter().map(|b| f32::from_le_bytes(*b)).collect();
        self.rest.drain(..samples.len() * 4);
        self.detector.feed(&samples);
        true
    }

    fn muted(&self) -> Option<bool> {
        self.detector.muted().filter(|_| self.heard_at.elapsed() < STALL)
    }
}

/// The headset source, and whether the computer mutes it.
fn look(runner: &dyn CommandRunner) -> Option<(String, bool)> {
    let sources = mic::sources(runner).ok()?;
    let source = mic::headset_source(&sources)?.clone();
    let mut muted = mute_switch(runner, &source)?;
    // With "Čisti mikrofon" on, programs hear the filtered source: its mute counts too.
    if mic::default_source(runner).ok()? == mic::NODE_NAME {
        muted |= mute_switch(runner, mic::NODE_NAME)?;
    }
    Some((source, muted))
}

fn mute_switch(runner: &dyn CommandRunner, source: &str) -> Option<bool> {
    // pactl answers in the person's language otherwise.
    let answer = mic::run(runner, "env", &["LC_ALL=C", "pactl", "get-source-mute", source]).ok()?;
    match answer.trim() {
        "Mute: yes" => Some(true),
        "Mute: no" => Some(false),
        _ => None,
    }
}

fn work(runner: &dyn CommandRunner, recorder: &Recorder, stop: &AtomicBool, state: &AtomicU8) {
    let mut recording: Option<Recording> = None;
    let mut muted_here = false;
    let mut checked: Option<Instant> = None;
    while !stop.load(Ordering::SeqCst) {
        if checked.is_none_or(|t| t.elapsed() >= CHECK_EVERY) {
            checked = Some(Instant::now());
            match look(runner) {
                Some((source, muted)) => {
                    if recording.as_ref().is_none_or(|r| r.source != source) {
                        recording = Recording::start(recorder(&source), &source);
                    } else if let Some(r) = recording.as_mut().filter(|_| muted_here && !muted) {
                        // The zeros heard until now were the computer's.
                        r.detector = Detector::default();
                    }
                    muted_here = muted;
                }
                None => recording = None,
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
        }
        match recording.as_mut() {
            Some(r) => {
                if !r.read() {
                    recording = None;
                }
            }
            None => std::thread::sleep(TICK),
        }
        let muted = recording.as_ref().and_then(|r| if muted_here { Some(true) } else { r.muted() });
        state.store(
            match muted {
                Some(true) => MUTED,
                Some(false) => LIVE,
                None => UNKNOWN,
            },
            Ordering::SeqCst,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headset::CmdOutput;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    const SOURCE: &str = "alsa_input.usb-Logitech_G733_Gaming_Headset-00.mono-fallback";

    #[test]
    fn only_zeros_are_muted_and_one_sample_is_not() {
        let mut d = Detector::default();
        d.feed(&vec![0.0; MUTED_AFTER]);
        assert_eq!(d.muted(), None, "a recording may begin empty");
        d.feed(&vec![0.0; FIRST_MUTED_AFTER - MUTED_AFTER - 1]);
        assert_eq!(d.muted(), None);
        d.feed(&[-0.0]);
        assert_eq!(d.muted(), Some(true), "a second of nothing");
        d.feed(&[1.0e-7]);
        assert_eq!(d.muted(), Some(false), "one sample that is not zero");
        // A mixed window: the zeros before and after that sample do not add up.
        d.feed(&vec![0.0; MUTED_AFTER - 1]);
        assert_eq!(d.muted(), Some(false));
        d.feed(&[0.0]);
        assert_eq!(d.muted(), Some(true), "half a second once it was heard");
    }

    #[test]
    fn empty_beginning_of_a_live_microphone_is_never_muted() {
        let mut d = Detector::default();
        d.feed(&vec![0.0; FIRST_MUTED_AFTER - 1]);
        assert_eq!(d.muted(), None);
        d.feed(&[0.01]);
        assert_eq!(d.muted(), Some(false));
    }

    #[derive(Clone, Default)]
    struct Sound(Arc<Mutex<Fake>>);

    #[derive(Default)]
    struct Fake {
        gone: bool,
        default_clean: bool,
        muted: Vec<String>,
        broken: bool,
    }

    impl CommandRunner for Sound {
        fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput> {
            let f = self.0.lock().unwrap();
            let said = |stdout: String| Ok(CmdOutput { success: !f.broken, stdout, stderr: String::new() });
            match (program, args) {
                ("pactl", ["list", "short", "sources"]) => {
                    let head = if f.gone { String::new() } else { format!("2\t{SOURCE}\tx\n") };
                    said(format!("1\talsa_input.pci.analog\tx\n{head}3\t{}\tx\n", mic::NODE_NAME))
                }
                ("pactl", ["get-default-source"]) => {
                    said(if f.default_clean { mic::NODE_NAME.into() } else { SOURCE.into() })
                }
                ("env", ["LC_ALL=C", "pactl", "get-source-mute", name]) => {
                    said(format!("Mute: {}\n", if f.muted.iter().any(|m| m == name) { "yes" } else { "no" }))
                }
                other => panic!("nothing else is run, nothing is changed: {other:?}"),
            }
        }
    }

    fn pid_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("lhub-mic-{}-{name}", std::process::id()))
    }

    /// A stand-in for parec: notes its process id, then runs `script`.
    fn shell(script: &'static str, pid: &Path) -> Recorder {
        let pid = pid.to_path_buf();
        Box::new(move |source| {
            assert_eq!(source, SOURCE, "the raw headset, never the filtered source");
            let mut c = Command::new("sh");
            c.args(["-c", &format!("echo $$ >\"$0\"; {script}")]).arg(&pid);
            c
        })
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(8);
        while !done() {
            assert!(Instant::now() < end, "waited in vain for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn running(pid_file: &Path) -> bool {
        let pid = std::fs::read_to_string(pid_file).unwrap_or_default();
        !pid.trim().is_empty() && Path::new("/proc").join(pid.trim()).exists()
    }

    /// Zeros for ever.
    const SILENT: &str = "exec cat /dev/zero";
    /// Samples that are not zero, for ever.
    const LOUD: &str = "exec tr '\\0' '\\1' </dev/zero";

    #[test]
    fn hears_zeros_and_sound_and_ends_the_recording_when_dropped() {
        for (script, muted) in [(SILENT, true), (LOUD, false)] {
            let pid = pid_file(&format!("drop-{muted}"));
            let l = listen_with(Box::new(Sound::default()), shell(script, &pid));
            wait_for("a verdict", || l.muted() == Some(muted));
            assert!(running(&pid));
            drop(l);
            wait_for("the recording to end", || !running(&pid));
            let _ = std::fs::remove_file(&pid);
        }
    }

    #[test]
    fn mute_on_the_computer_counts_on_the_headset_and_on_the_default_clean_source() {
        let sound = Sound::default();
        let pid = pid_file("mute");
        let l = listen_with(Box::new(sound.clone()), shell(LOUD, &pid));
        wait_for("sound", || l.muted() == Some(false));
        sound.0.lock().unwrap().muted = vec![SOURCE.into()];
        wait_for("the headset source muted", || l.muted() == Some(true));
        sound.0.lock().unwrap().muted = vec![mic::NODE_NAME.into()];
        wait_for("not the default, so its mute does not count", || l.muted() == Some(false));
        sound.0.lock().unwrap().default_clean = true;
        wait_for("the default clean microphone muted", || l.muted() == Some(true));
        sound.0.lock().unwrap().muted.clear();
        wait_for("unmuted", || l.muted() == Some(false));
        drop(l);
        wait_for("the recording to end", || !running(&pid));
        let _ = std::fs::remove_file(&pid);
    }

    #[test]
    fn a_source_or_tool_that_goes_makes_it_unknown_and_ends_the_recording() {
        for broken in [false, true] {
            let sound = Sound::default();
            let pid = pid_file(&format!("gone-{broken}"));
            let l = listen_with(Box::new(sound.clone()), shell(SILENT, &pid));
            wait_for("a verdict", || l.muted() == Some(true));
            {
                let mut f = sound.0.lock().unwrap();
                (f.gone, f.broken) = (!broken, broken);
            }
            wait_for("unknown", || l.muted().is_none());
            wait_for("the recording to end", || !running(&pid));
            let _ = std::fs::remove_file(&pid);
        }
    }

    #[test]
    fn sound_that_stops_coming_makes_it_unknown() {
        let pid = pid_file("stall");
        let l = listen_with(Box::new(Sound::default()), shell("head -c 400000 /dev/zero; exec sleep 30", &pid));
        wait_for("a verdict", || l.muted() == Some(true));
        wait_for("unknown", || l.muted().is_none());
        assert!(running(&pid), "still recording, only nothing arrives");
        drop(l);
        wait_for("the recording to end", || !running(&pid));
        let _ = std::fs::remove_file(&pid);
    }

    #[test]
    fn a_recorder_that_ends_or_is_missing_is_unknown() {
        let missing: Recorder = Box::new(|_| Command::new("/nonexistent/parec"));
        let ends: Recorder = Box::new(|_| Command::new("true"));
        for recorder in [missing, ends] {
            let l = listen_with(Box::new(Sound::default()), recorder);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(l.muted(), None);
        }
    }
}
