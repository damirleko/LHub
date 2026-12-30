//! "Čisti mikrofon": noise suppression for the G733 microphone with PipeWire's filter-chain.
//!
//! Switching on writes one file of our own into filter-chain's `conf.d` folder, (re)starts the
//! user service that ships with PipeWire and makes the filtered source the default. Switching
//! off takes exactly that back. The file remembers what has to be restored, so it also works
//! after a new login. Other people's files and settings are left alone.
//!
//! The service is started at login with `add-wants`, not `enable`: its unit has
//! `Also=pipewire.socket`, so `disable` would take the sound server's own autostart with it.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::headset::{CmdOutput, CommandRunner};

pub const CONF_NAME: &str = "50-lhub-mikrofon.conf";
/// The filtered source; `.input` is the side that listens to the headset and takes the controls.
pub const NODE_NAME: &str = "lhub_mikrofon";
const INPUT_NODE: &str = "lhub_mikrofon.input";
const SERVICE: &str = "filter-chain.service";
pub const DEFAULT_THRESHOLD: u8 = 50;
/// Highest value the plugin's "VAD Threshold (%)" control takes.
const PLUGIN_MAX: u8 = 99;
pub const MISSING_PACKAGE: &str = "Nedostaje paket za čišćenje šuma";

const MARKER: &str = "# LHub clean microphone. Written by LHub, removed when switched off.";
const KEY_PREVIOUS: &str = "# lhub-previous-source = ";
const KEY_AUTOSTART: &str = "# lhub-autostart-added = ";
const KEY_THRESHOLD: &str = "# lhub-threshold = ";
const CONTROL: &str = "VAD Threshold (%)";
pub const BROKEN: &str = "Ne radi. Isključi pa uključi";
pub const NO_HEADSET: &str = "Mikrofon slušalica nije dostupan";
pub const OTHER_DEFAULT: &str = "Odabran je drugi mikrofon";

#[derive(Debug, Clone)]
pub struct MicPaths {
    /// `~/.config/pipewire/filter-chain.conf.d`
    pub conf_dir: PathBuf,
    /// The link that starts the service at login.
    pub wants_link: PathBuf,
    /// The LADSPA plugin of noise-suppression-for-voice.
    pub plugin: PathBuf,
    /// How long the filtered source may take to appear, and how often to look.
    pub node_wait: Duration,
    pub node_step: Duration,
}

impl MicPaths {
    pub fn system() -> Option<MicPaths> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(MicPaths {
            conf_dir: config.join("pipewire/filter-chain.conf.d"),
            wants_link: config.join("systemd/user/default.target.wants").join(SERVICE),
            plugin: PathBuf::from("/usr/lib/ladspa/librnnoise_ladspa.so"),
            node_wait: Duration::from_secs(5),
            node_step: Duration::from_millis(100),
        })
    }

    fn file(&self) -> PathBuf {
        self.conf_dir.join(CONF_NAME)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MicStatus {
    /// The filter is running.
    pub on: bool,
    /// Our file exists: switched on, whether or not the filter runs.
    pub present: bool,
    /// What to tell the person about a filter that is switched on.
    pub problem: Option<&'static str>,
    /// 0 to 100, as on the slider.
    pub threshold: u8,
    /// The plugin package is installed.
    pub available: bool,
}

impl MicStatus {
    /// Not switched on, with the usual threshold.
    pub fn off(available: bool) -> Self {
        MicStatus { on: false, present: false, problem: None, threshold: DEFAULT_THRESHOLD, available }
    }
}

/// What our file remembers.
#[derive(Debug, Clone)]
struct Meta {
    previous: Option<String>,
    autostart_added: bool,
    threshold: u8,
}

enum Ours {
    Missing,
    Mine(Meta, String),
    /// A file with our name that LHub did not write.
    Foreign,
}

fn read_ours(paths: &MicPaths) -> Result<Ours, String> {
    let text = match std::fs::read_to_string(paths.file()) {
        Ok(t) => t,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(Ours::Missing),
        Err(e) => return Err(format!("Ne mogu pročitati {}: {e}", paths.file().display())),
    };
    // What a power cut can leave behind.
    if text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).is_empty() {
        return Ok(Ours::Missing);
    }
    if !text.starts_with(MARKER) {
        return Ok(Ours::Foreign);
    }
    let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
    let meta = Meta {
        previous: value(KEY_PREVIOUS).filter(|v| !v.is_empty()).map(str::to_string),
        autostart_added: value(KEY_AUTOSTART) == Some("true"),
        threshold: value(KEY_THRESHOLD).and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_THRESHOLD).min(100),
    };
    Ok(Ours::Mine(meta, text))
}

fn foreign(paths: &MicPaths) -> String {
    format!("Datoteku {} nije napravio LHub, pa je ne diram.", paths.file().display())
}

fn conf_text(source: &str, meta: &Meta) -> String {
    let previous = meta.previous.as_deref().unwrap_or("");
    let level = meta.threshold.min(PLUGIN_MAX);
    format!(
        r#"{MARKER}
{KEY_PREVIOUS}{previous}
{KEY_AUTOSTART}{added}
{KEY_THRESHOLD}{threshold}
context.modules = [
  {{ name = libpipewire-module-filter-chain
    flags = [ nofail ]
    args = {{
      node.description = "LHub čisti mikrofon"
      media.name = "LHub čisti mikrofon"
      filter.graph = {{
        nodes = [
          {{ type = ladspa name = rnnoise plugin = "librnnoise_ladspa" label = noise_suppressor_mono
            control = {{ "{CONTROL}" = {level}.0 }} }}
        ]
      }}
      audio.rate = 48000
      audio.position = [ MONO ]
      capture.props = {{
        node.name = "{INPUT_NODE}"
        node.passive = true
        target.object = "{source}"
        node.dont-fallback = true
        node.linger = true
      }}
      playback.props = {{
        node.name = "{NODE_NAME}"
        media.class = Audio/Source
      }}
    }}
  }}
]
"#,
        added = meta.autostart_added,
        threshold = meta.threshold,
    )
}

/// The headset microphone the file listens to.
fn source_in(text: &str) -> Option<&str> {
    text.split("target.object = \"").nth(1)?.split('"').next()
}

fn write_ours(paths: &MicPaths, text: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Ne mogu zapisati {}: {e}", paths.file().display());
    std::fs::create_dir_all(&paths.conf_dir).map_err(fail)?;
    // PipeWire reads only *.conf, so a half written file is never loaded.
    let tmp = paths.conf_dir.join(format!("{CONF_NAME}.tmp"));
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        // On the disk before it takes the name, or a power cut could leave the file empty.
        file.sync_all()?;
        std::fs::rename(&tmp, paths.file())
    };
    write().map_err(fail)
}

fn remove_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("Ne mogu obrisati {}: {e}", path.display())),
        _ => Ok(()),
    }
}

/// Is there a configuration in the folder that is not ours? PipeWire reads only *.conf.
fn has_foreign_files(paths: &MicPaths) -> bool {
    let foreign = |e: std::fs::DirEntry| e.file_name() != CONF_NAME && e.path().extension().is_some_and(|x| x == "conf");
    match std::fs::read_dir(&paths.conf_dir) {
        Ok(entries) => entries.into_iter().any(|e| e.map_or(true, foreign)),
        // Cannot tell: better to leave the service running.
        Err(e) => e.kind() != ErrorKind::NotFound,
    }
}

fn output(runner: &dyn CommandRunner, program: &str, args: &[&str]) -> Result<CmdOutput, String> {
    runner.run(program, args).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("Nedostaje alat {program}."),
        ErrorKind::TimedOut => format!("{program} nije odgovorio na vrijeme."),
        _ => format!("{program}: {e}"),
    })
}

/// As `output`, and a failed command is an error.
pub(crate) fn run(runner: &dyn CommandRunner, program: &str, args: &[&str]) -> Result<String, String> {
    let out = output(runner, program, args)?;
    if out.success {
        Ok(out.stdout)
    } else {
        let why = if out.stderr.trim().is_empty() { out.stdout.trim() } else { out.stderr.trim() };
        Err(format!("{program} {} nije uspio: {why}", args.join(" ")))
    }
}

fn systemctl(runner: &dyn CommandRunner, args: &[&str]) -> Result<(), String> {
    let mut all = vec!["--user"];
    all.extend_from_slice(args);
    run(runner, "systemctl", &all).map(drop)
}

/// `systemctl is-active` and `is-enabled` answer on stdout and fail for "no".
fn unit_is(runner: &dyn CommandRunner, question: &str, answer: &str) -> Result<bool, String> {
    // The whole word: "enabled-runtime" is gone after a restart of the computer.
    Ok(output(runner, "systemctl", &["--user", question, SERVICE])?.stdout.trim() == answer)
}

pub(crate) fn sources(runner: &dyn CommandRunner) -> Result<Vec<String>, String> {
    let list = run(runner, "pactl", &["list", "short", "sources"])?;
    Ok(list.lines().filter_map(|l| l.split('\t').nth(1)).map(str::to_string).collect())
}

pub(crate) fn headset_source(sources: &[String]) -> Option<&String> {
    sources.iter().find(|s| s.starts_with("alsa_input.") && s.contains("G733") && !s.ends_with(".monitor"))
}

pub(crate) fn default_source(runner: &dyn CommandRunner) -> Result<String, String> {
    Ok(run(runner, "pactl", &["get-default-source"])?.trim().to_string())
}

fn set_default(runner: &dyn CommandRunner, name: &str) -> Result<(), String> {
    run(runner, "pactl", &["set-default-source", name]).map(drop)
}

fn node_present(runner: &dyn CommandRunner) -> Result<bool, String> {
    Ok(sources(runner)?.iter().any(|s| s == NODE_NAME))
}

fn wait_for_node(runner: &dyn CommandRunner, paths: &MicPaths) -> Result<(), String> {
    let start = Instant::now();
    loop {
        if node_present(runner)? {
            return Ok(());
        }
        if start.elapsed() >= paths.node_wait {
            return Err("Filter se nije pokrenuo (provjeri: journalctl --user -u filter-chain).".into());
        }
        std::thread::sleep(paths.node_step);
    }
}

fn add_autostart(runner: &dyn CommandRunner) -> Result<(), String> {
    systemctl(runner, &["add-wants", "default.target", SERVICE])
}

fn remove_autostart(runner: &dyn CommandRunner, paths: &MicPaths) -> Result<(), String> {
    remove_file(&paths.wants_link)?;
    systemctl(runner, &["daemon-reload"])
}

/// The state as it really is; never changes anything.
pub fn status(runner: &dyn CommandRunner, paths: &MicPaths) -> MicStatus {
    let mut s = MicStatus::off(paths.plugin.exists());
    if let Ok(Ours::Mine(meta, text)) = read_ours(paths) {
        s.present = true;
        s.threshold = meta.threshold;
        s.on = s.available && unit_is(runner, "is-active", "active") == Ok(true) && node_present(runner) == Ok(true);
        s.problem = if s.on { problem_while_on(runner, &text) } else { s.available.then_some(BROKEN) };
    }
    s
}

/// The filter runs, but nothing or not the cleaned sound may come out of it.
fn problem_while_on(runner: &dyn CommandRunner, text: &str) -> Option<&'static str> {
    // Another profile of the headset, or the receiver out: the filter listens to nothing.
    let source = source_in(text)?;
    if !sources(runner).ok()?.iter().any(|s| s == source) {
        return Some(NO_HEADSET);
    }
    (default_source(runner).ok()? != NODE_NAME).then_some(OTHER_DEFAULT)
}

/// What there was before `enable` changed anything.
struct Before {
    default: String,
    file: Option<String>,
    active: bool,
    link: bool,
}

/// Switches the filter on. On any failure everything is put back and the reason returned.
pub fn enable(runner: &dyn CommandRunner, paths: &MicPaths, threshold: u8) -> Result<(), String> {
    if !paths.plugin.exists() {
        return Err(MISSING_PACKAGE.into());
    }
    let (old, file) = match read_ours(paths)? {
        Ours::Foreign => return Err(foreign(paths)),
        Ours::Missing => (None, None),
        Ours::Mine(meta, text) => (Some(meta), Some(text)),
    };
    let found = sources(runner)?;
    let Some(source) = headset_source(&found) else {
        return Err("Mikrofon slušalica G733 nije pronađen. Je li prijemnik priključen?".into());
    };
    let default = default_source(runner)?;
    let before = Before { active: unit_is(runner, "is-active", "active")?, link: paths.wants_link.exists(), file, default };
    let autostart = !unit_is(runner, "is-enabled", "enabled")?;
    let meta = Meta {
        // Already ours: what was remembered then is still what has to come back.
        previous: if before.default == NODE_NAME {
            old.as_ref().and_then(|m| m.previous.clone()).or_else(|| Some(source.clone()))
        } else {
            Some(before.default.clone())
        },
        autostart_added: autostart || old.as_ref().is_some_and(|m| m.autostart_added),
        threshold: threshold.min(100),
    };

    let switch_on = || -> Result<(), String> {
        write_ours(paths, &conf_text(source, &meta))?;
        if autostart {
            add_autostart(runner)?;
        }
        systemctl(runner, &["restart", SERVICE])?;
        wait_for_node(runner, paths)?;
        set_default(runner, NODE_NAME)?;
        if default_source(runner)? != NODE_NAME {
            return Err("Sustav nije prihvatio novi zadani mikrofon.".into());
        }
        Ok(())
    };
    switch_on().map_err(|e| with_rollback(e, undo_enable(runner, paths, &before)))
}

fn undo_enable(runner: &dyn CommandRunner, paths: &MicPaths, before: &Before) -> Vec<Result<(), String>> {
    let mut steps = Vec::new();
    if before.default != NODE_NAME && default_source(runner).as_deref() == Ok(NODE_NAME) {
        steps.push(set_default(runner, &before.default));
    }
    let wrote = match &before.file {
        Some(text) => write_ours(paths, text),
        // Nothing to remove when the folder could not even be made.
        None if paths.file().exists() => remove_file(&paths.file()),
        None => Ok(()),
    };
    steps.push(wrote);
    if !before.link && paths.wants_link.exists() {
        steps.push(remove_autostart(runner, paths));
    }
    steps.push(systemctl(runner, &[if before.active { "restart" } else { "stop" }, SERVICE]));
    steps
}

fn with_rollback(error: String, steps: Vec<Result<(), String>>) -> String {
    let failed: Vec<String> = steps.into_iter().filter_map(Result::err).collect();
    if failed.is_empty() {
        error
    } else {
        format!("{error} Ni vraćanje nije uspjelo do kraja: {}", failed.join("; "))
    }
}

/// Switches the filter off and gives back what `enable` took.
pub fn disable(runner: &dyn CommandRunner, paths: &MicPaths) -> Result<(), String> {
    let (meta, text) = match read_ours(paths)? {
        Ours::Foreign => return Err(foreign(paths)),
        Ours::Missing => return Ok(()),
        Ours::Mine(meta, text) => (meta, text),
    };
    // Only when ours is still the default; a source that is gone is left to the system to replace.
    let give_back = match &meta.previous {
        Some(p) if default_source(runner)? == NODE_NAME && sources(runner)?.contains(p) => Some(p),
        _ => None,
    };
    if let Some(p) = give_back {
        set_default(runner, p)?;
    }
    let link = paths.wants_link.exists();
    let switch_off = || -> Result<(), String> {
        remove_file(&paths.file())?;
        if meta.autostart_added && !has_foreign_files(paths) {
            remove_autostart(runner, paths)?;
            systemctl(runner, &["stop", SERVICE])
        } else {
            // Someone else uses the service: restart it without our filter.
            systemctl(runner, &["try-restart", SERVICE])
        }
    };
    switch_off().map_err(|e| {
        let mut steps = vec![write_ours(paths, &text)];
        if link && !paths.wants_link.exists() {
            steps.push(add_autostart(runner));
        }
        steps.push(systemctl(runner, &["restart", SERVICE]));
        if give_back.is_some() {
            steps.push(wait_for_node(runner, paths).and_then(|()| set_default(runner, NODE_NAME)));
        }
        with_rollback(e, steps)
    })
}

/// The slider was let go while the filter is on: hand the value to the running filter, so the
/// sound does not break. Restarts the service only if the filter did not take it.
pub fn set_threshold(runner: &dyn CommandRunner, paths: &MicPaths, threshold: u8) -> Result<(), String> {
    let (mut meta, text) = match read_ours(paths)? {
        Ours::Foreign => return Err(foreign(paths)),
        Ours::Missing => return Err("Čisti mikrofon nije uključen.".into()),
        Ours::Mine(meta, text) => (meta, text),
    };
    let Some(source) = source_in(&text).map(str::to_string) else {
        return Err(format!("Datoteka {} je oštećena. Isključi pa uključi.", paths.file().display()));
    };
    meta.threshold = threshold.min(100);
    write_ours(paths, &conf_text(&source, &meta))?;
    let level = meta.threshold.min(PLUGIN_MAX);
    if set_live(runner, level) {
        return Ok(());
    }
    let restart = || systemctl(runner, &["restart", SERVICE]).and_then(|()| wait_for_node(runner, paths));
    restart().map_err(|e| with_rollback(e, vec![write_ours(paths, &text), restart()]))
}

/// pw-cli also succeeds when nothing changed, so the value is read back.
fn set_live(runner: &dyn CommandRunner, level: u8) -> bool {
    let name = format!("rnnoise:{CONTROL}");
    let props = format!("{{ params = [ \"{name}\" {level}.0 ] }}");
    if run(runner, "pw-cli", &["set-param", INPUT_NODE, "Props", &props]).is_err() {
        return false;
    }
    let Ok(read) = run(runner, "pw-cli", &["enum-params", INPUT_NODE, "Props"]) else { return false };
    let mut lines = read.lines().map(str::trim);
    if lines.by_ref().find(|l| *l == format!("String \"{name}\"")).is_none() {
        return false;
    }
    // "Int 50" or "Float 50,000000" (the decimal mark follows the locale).
    let value = lines.next().and_then(|l| l.split_whitespace().nth(1));
    value.and_then(|v| v.replace(',', ".").parse::<f64>().ok()) == Some(f64::from(level))
}
