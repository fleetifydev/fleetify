//! Reading and writing `fleet.config.json`: load (with the corrupt-file
//! backup), the locked atomic save, and the sweep of stale temp files.

use super::*;

pub(super) const CONFIG_FILE: &str = "fleet.config.json";

/// What [`load_config_with_status`] found at `fleet.config.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigLoad {
    /// There is no file: a fresh install, or a reset one.
    Missing,
    /// The file parsed to a JSON object.
    Ok,
    /// The file was read but isn't a JSON object; a copy was kept.
    Corrupt,
    /// The file is there but couldn't be read.
    Unreadable,
}

/// Load JSON config; `{}` when the file doesn't exist or can't be read. One leading
/// UTF-8 BOM, which some Windows editors write, is ignored.
///
/// A file that reads but isn't a JSON object (a hand edit with a stray
/// comma, say) also gives `{}`, after a copy of the bytes read is kept as
/// `fleet.config.json.corrupt-<content hash>`. Setters leave such a file as
/// it is ([`update_config`]); startup replaces it with a cloud sync opt-out
/// ([`startup_cloud_decision`]), and the copy keeps every other setting. The
/// file itself is never touched here: by now it may hold something other
/// than what was read.
///
/// [`load_config_with_status`] also says which of these it found.
pub fn load_config_from(path: &Path) -> Value {
    load_config_with_status(path).0
}

/// [`load_config_from`], plus what it found. Both a missing file and a
/// broken one load as `{}`; a caller for which they must differ reads the
/// status.
pub fn load_config_with_status(path: &Path) -> (Value, ConfigLoad) {
    let file = path.join(CONFIG_FILE);
    // Bytes, not a String: a file that isn't UTF-8 isn't JSON either, and
    // must be kept like any other corrupt config.
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (json!({}), ConfigLoad::Missing)
        }
        Err(e) => {
            tracing::warn!(error = %e, "couldn't read {CONFIG_FILE}; using defaults");
            return (json!({}), ConfigLoad::Unreadable);
        }
    };
    let content = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let problem = match serde_json::from_slice::<Value>(content) {
        Ok(cfg @ Value::Object(_)) => return (cfg, ConfigLoad::Ok),
        Ok(_) => "not a JSON object".to_string(),
        // A position and a fixed message, never the file's text.
        Err(e) => e.to_string(),
    };
    back_up_corrupt_config(path, &bytes, &problem);
    (json!({}), ConfigLoad::Corrupt)
}

/// Keep `bytes`, read from a corrupt config, in `dir` as
/// `fleet.config.json.corrupt-<first 16 hex characters of their SHA-256>`.
/// Named by content, so loading the same bytes again finds the copy already
/// kept and stays quiet, and no other copy is ever overwritten. Logs the
/// backup's file name only: not the folder (its path usually holds the
/// user's name), and never the content.
fn back_up_corrupt_config(dir: &Path, bytes: &[u8], problem: &str) {
    let hash: String = Sha256::digest(bytes)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let name = format!("{CONFIG_FILE}.corrupt-{hash}");
    let backup = dir.join(&name);
    let written = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)
    {
        Ok(mut out) => {
            let wrote = out.write_all(bytes);
            drop(out);
            if wrote.is_err() {
                // A partial copy would pass for a kept one at the next load.
                let _ = std::fs::remove_file(&backup);
            }
            wrote
        }
        // These exact bytes are already kept.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return,
        Err(e) => Err(e),
    };
    match written {
        Ok(()) => tracing::warn!(
            problem = %problem,
            backup = %name,
            "{CONFIG_FILE} isn't a JSON object; kept a copy and used defaults"
        ),
        Err(error) => tracing::warn!(
            problem = %problem,
            error = %error,
            "{CONFIG_FILE} isn't a JSON object and no copy could be kept; used defaults"
        ),
    }
}

/// Milliseconds since the Unix epoch, or 0 when the clock is set before it.
pub(super) fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Numbers this process's config temp files. With the pid in the name too,
/// no two saves share a temp file, even across processes sharing the folder.
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Held across every write of `fleet.config.json`: the whole load, change
/// and save of [`update_config`], and the startup opt-out. The privacy
/// switches, the provider setters, the key migration and the renderer's
/// `config_set` can all write at once; one at a time, each starts from the
/// file the last one left, and the last rename wins whole. It isn't
/// reentrant: nothing that runs while it is held may take it again.
pub(super) static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Takes [`SAVE_LOCK`]. A writer that panicked while holding it left
/// nothing half-done that the next one depends on: the live file only ever
/// changes by a rename.
pub(super) fn lock_saves() -> MutexGuard<'static, ()> {
    SAVE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Load `dir`'s `fleet.config.json`, apply `change`, and save the result,
/// all under [`SAVE_LOCK`], so a change another writer saves meanwhile is
/// never lost. Returns what `change` returns. A missing file starts as `{}`.
///
/// `change` runs with the lock held, so it is synchronous and does no I/O:
/// callers check their input, and do keychain or network work, before.
///
/// A file that is there but can't be read, or isn't a JSON object, gives
/// `Err` of kind [`std::io::ErrorKind::InvalidData`]: `change` doesn't run
/// and nothing is written, since a save would drop every other setting.
/// Startup handles such a file ([`startup_cloud_decision`]).
pub fn update_config<T>(dir: &Path, change: impl FnOnce(&mut Value) -> T) -> std::io::Result<T> {
    let _guard = lock_saves();
    let (mut cfg, status) = load_config_with_status(dir);
    let problem = match status {
        ConfigLoad::Missing | ConfigLoad::Ok => None,
        ConfigLoad::Corrupt => Some("isn't a valid settings file"),
        ConfigLoad::Unreadable => Some("couldn't be read"),
    };
    if let Some(problem) = problem {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{CONFIG_FILE} {problem}, so it was left as it is"),
        ));
    }
    let out = change(&mut cfg);
    write_locked(dir, &cfg)?;
    Ok(out)
}

/// Replace `fleet.config.json` with `cfg` under [`SAVE_LOCK`]. For tests,
/// which seed the file: the app changes a saved config only through
/// [`update_config`], which loads it under the same lock.
#[cfg(any(test, feature = "test-util"))]
pub fn save_config_to(path: &Path, cfg: &Value) -> std::io::Result<()> {
    let _guard = lock_saves();
    write_locked(path, cfg)
}

/// Save JSON config atomically; the caller holds [`SAVE_LOCK`]. Fill a temp
/// file of this save's own (`fleet.config.json.<pid>.<n>.tmp`), flush it to
/// disk, then rename it over the live file. A crash mid-save leaves the old
/// file whole, and a save never renames a temp file another save is still
/// filling. A failed save removes its temp file.
fn write_locked(dir: &Path, value: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = new_temp_path(dir);
    let body = serde_json::to_string_pretty(value).unwrap_or_default();
    let saved = write_synced(&tmp, body.as_bytes())
        .and_then(|()| std::fs::rename(&tmp, dir.join(CONFIG_FILE)));
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    saved
}

/// A path in `dir` for a save's temp file that no other save uses.
pub(super) fn new_temp_path(dir: &Path) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{CONFIG_FILE}.{}.{n}.tmp", std::process::id()))
}

/// Write `bytes` to a new file at `path` and flush it to disk, so the rename
/// that follows can never publish an empty or partial file after a crash.
pub(super) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut out = std::fs::File::create(path)?;
    out.write_all(bytes)?;
    out.sync_all()
}

/// What the renderer's `config_set` saves: `new` replaces the whole file,
/// except `telemetry` and the legacy top-level `telemetryEnabled`, which
/// keep what the file holds, and stay absent when the file has none. The
/// privacy switches save that section through their own commands, and the
/// renderer's copy of it may be stale: written back, it could turn a saved
/// opt-out back on, or record a choice the user never made. The legacy key
/// is the old switch's opt-out, which [`cloud_choice_from`] still reads.
///
/// A `new` that isn't a JSON object gives `Err` of kind
/// [`std::io::ErrorKind::InvalidInput`] and nothing is written: the next
/// launch would take such a file for a corrupt one.
pub fn replace_config_keeping_telemetry(dir: &Path, new: Value) -> std::io::Result<()> {
    let Value::Object(mut new) = new else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the settings aren't a JSON object",
        ));
    };
    update_config(dir, move |cfg| {
        for key in ["telemetry", "telemetryEnabled"] {
            match cfg.as_object_mut().and_then(|saved| saved.remove(key)) {
                Some(saved) => {
                    new.insert(key.into(), saved);
                }
                None => {
                    new.remove(key);
                }
            }
        }
        *cfg = Value::Object(new);
    })
}

/// How old a config temp file has to be before the startup sweep removes
/// it ([`sweep_stale_temp_files`]). A save fills and renames its temp file
/// in a moment, so one this old was left by a save that never finished: a
/// crash, or a full disk.
pub const STALE_TEMP_AGE: Duration = Duration::from_secs(600);

/// Whether the startup sweep may remove `file_name`, last modified at
/// `modified`: a save's temp file (`fleet.config.json.<pid>.<n>.tmp`) from a
/// process other than `own_pid`, or the old fixed `fleet.config.json.tmp`,
/// older than [`STALE_TEMP_AGE`] at `now`. A modification time after `now`
/// gives no age, so the file stays.
pub(super) fn is_stale_temp(
    file_name: &str,
    modified: SystemTime,
    now: SystemTime,
    own_pid: u32,
) -> bool {
    let Some(middle) = file_name
        .strip_prefix(CONFIG_FILE)
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let another_runs = match middle.strip_prefix('.').and_then(|m| m.split_once('.')) {
        Some((pid, n)) => {
            digits(pid) && digits(n) && pid.parse::<u32>().is_ok_and(|pid| pid != own_pid)
        }
        // The old fixed name, from before each save had a temp file of its
        // own.
        None => middle.is_empty(),
    };
    another_runs
        && now
            .duration_since(modified)
            .is_ok_and(|age| age > STALE_TEMP_AGE)
}

/// Removes `dir`'s stale config temp files ([`is_stale_temp`]) and returns
/// how many went. Startup runs it before anything reads or writes the
/// config. Best effort: an entry it can't inspect or remove stays. Only
/// regular files are removed: never a folder, nor a link or what it points
/// to.
pub fn sweep_stale_temp_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = SystemTime::now();
    let own_pid = std::process::id();
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Read from the file itself, not the listing (which Windows may
        // update late), and of a link the link: it isn't followed.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let stale = meta.is_file()
            && meta
                .modified()
                .is_ok_and(|modified| is_stale_temp(name, modified, now, own_pid));
        if stale && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        // A count only: the folder's path usually holds the user's name.
        tracing::info!(
            removed,
            "removed {CONFIG_FILE} temp files left by saves that never finished"
        );
    }
    removed
}
