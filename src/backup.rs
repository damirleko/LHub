//! The first backup of the mouse settings ("prva kopija").
//!
//! Saved once, before the first write, to `~/.local/share/moji-uredjaji/prva-kopija.json`.
//! It is never overwritten: the file is created through a hard link, which fails if it exists.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::mouse::{Mouse, G502_MODEL_PREFIX};

pub const FIRST_COPY: &str = "prva-kopija.json";
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupFile {
    pub format: u32,
    /// Seconds since 1970-01-01 UTC.
    pub saved_at_unix: u64,
    pub note: String,
    pub mouse: Mouse,
}

/// `~/.local/share/moji-uredjaji` (the only place outside the project the app writes to).
pub fn default_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("Varijabla HOME nije postavljena")?;
    Ok(PathBuf::from(home).join(".local/share/moji-uredjaji"))
}

pub fn first_copy_path(dir: &Path) -> PathBuf {
    dir.join(FIRST_COPY)
}

pub fn load_first_copy(dir: &Path) -> Result<Option<BackupFile>, String> {
    let path = first_copy_path(dir);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Prva kopija se ne može pročitati ({}): {e}", path.display())),
    };
    let b: BackupFile = serde_json::from_str(&text)
        .map_err(|e| format!("Prva kopija je oštećena ({}): {e}", path.display()))?;
    if b.format != FORMAT {
        return Err(format!("Prva kopija ima nepoznat oblik ({}).", b.format));
    }
    if !b.mouse.complete() {
        return Err(format!("Prva kopija je nepotpuna ({}).", path.display()));
    }
    Ok(Some(b))
}

/// Makes sure a complete, readable first copy exists. Returns its path and whether it was
/// created now. An existing copy is never replaced; if it is unreadable, this fails so that
/// nothing gets written to the mouse without a usable backup.
pub fn ensure_first_copy(dir: &Path, mouse: &Mouse) -> Result<(PathBuf, bool), String> {
    let path = first_copy_path(dir);
    if let Some(existing) = load_first_copy(dir)? {
        if !existing.mouse.model.starts_with(G502_MODEL_PREFIX) {
            return Err("Postojeća prva kopija ne pripada mišu G502 HERO.".into());
        }
        return Ok((path, false));
    }
    if !mouse.complete() {
        return Err("Miš nije vratio sve postavke, pa nema što spremiti.".into());
    }
    fs::create_dir_all(dir).map_err(|e| format!("Mapa {} se ne može napraviti: {e}", dir.display()))?;

    let file = BackupFile {
        format: FORMAT,
        saved_at_unix: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        note: "Postavke miša G502 HERO prije prvog zapisivanja (LHub). Ne mijenjaj ručno.".into(),
        mouse: mouse.clone(),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{FIRST_COPY}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Kopija se ne može zapisati u {}: {e}", dir.display()));
    }
    // hard_link fails if the target exists, so a first copy is never overwritten.
    let linked = fs::hard_link(&tmp, &path);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Someone else created it in the meantime: keep theirs, but it must be readable.
            load_first_copy(dir)?.ok_or("Prva kopija je nestala.")?;
            return Ok((path, false));
        }
        Err(e) => return Err(format!("Kopija se ne može spremiti kao {}: {e}", path.display())),
    }
    // Read it back: only a copy that loads and matches counts.
    match load_first_copy(dir)? {
        Some(b) if b.mouse == *mouse => Ok((path, true)),
        _ => Err(format!("Spremljena kopija {} se ne podudara s mišem.", path.display())),
    }
}

/// Writes `text` to `dir/name` only if that file does not exist yet (never overwrites).
/// Returns an error if it exists already or cannot be written.
pub fn write_once(dir: &Path, name: &str, text: &str) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Mapa {} se ne može napraviti: {e}", dir.display()))?;
    let path = dir.join(name);
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Kopija se ne može zapisati u {}: {e}", dir.display()));
    }
    // hard_link fails if the target exists, so an existing copy is never replaced.
    let linked = fs::hard_link(&tmp, &path);
    let _ = fs::remove_file(&tmp);
    linked.map_err(|e| format!("Kopija se ne može spremiti kao {}: {e}", path.display()))
}
