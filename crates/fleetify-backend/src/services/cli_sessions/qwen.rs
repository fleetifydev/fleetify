//! The Qwen Code adapter: which `qwen` sessions are open.
//!
//! Each `qwen` that holds a session writes it into the session registry,
//! `~/.qwen/sessions/` (`$QWEN_HOME/sessions/` where that is set): one file
//! per process, `<pid>.json`, or one per session in a `qwen --acp` process,
//! `<pid>-<8 hex>.json` (qwen-code 0.29.6's `session-registry.ts`, which
//! `qwen sessions ps` reads). qwen writes each file in one step (a rename),
//! rewrites it when its session changes (`/clear`, `/resume`, `/cd`) and
//! deletes it when it closes. One that ended without deleting it leaves it
//! behind, so a file counts only while its process runs and started no
//! later than it registered ([`process::started_by`]). `qwen` is never run
//! here, the files are only read.
//!
//! The terminal UI registers its session as `tui`. A `qwen --acp` process
//! registers each of its sessions as `headless` (an editor that drives qwen,
//! and Fleetify's own runs), and `qwen serve` its own as `serve`: open all
//! the same, held by something Fleetify has no name for, so no row is made
//! of them.
//!
//! A session's title is the one qwen keeps beside its transcript,
//! `<id>.title.json` in the project's `chats` folder, when the user set it
//! or qwen generated it. One qwen took from the first prompt is left out, as
//! qwen leaves it out of its own listings. Nothing of a conversation is
//! read, nor the token a registry file carries for qwen's messages. The
//! registry says nothing of what a session is doing, so every one is idle
//! here.
//!
//! Fleetify's own runs (`qwen --acp`) are left out by the id their row
//! keeps, and by their process: the `qwen` Fleetify starts relaunches itself
//! as a child, which is the one that registers, and on Windows npm's
//! launcher and qwen's own entry point come before it
//! (`own::leave_out_lineage`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;

use super::{
    off_runtime, own, process, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "qwen-code";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Qwen Code";

/// The newest registry schema this reads. qwen raises it only when a field
/// it has changes shape; a newer qwen may add fields to it.
const SCHEMA_VERSION: f64 = 1.0;

/// The largest registry file qwen reads (`MAX_RECORD_BYTES`).
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// How many generations up from a registered process a run of Fleetify's is
/// looked for (`own::leave_out_lineage`): `qwen --acp` relaunches itself as
/// a child, and on Windows npm's `.cmd` launcher and qwen's entry point
/// each start the next as a child before that.
const OWN_GENERATIONS: usize = 3;

/// What is open under the System account, the one listing: a `qwen` the
/// user runs keeps its registry in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let home = qwen_home();
    let sessions = match off_runtime(move || open_sessions(&home)).await {
        Ok(Ok(sessions)) => own::leave_out_lineage(pool, sessions, since, OWN_GENERATIONS).await,
        Ok(Err(why)) | Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Qwen Code's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where qwen keeps its state: `$QWEN_HOME` when it is set, else `~/.qwen`,
/// on every system. A `QWEN_HOME` set only in one of the `.env` files qwen
/// also reads isn't followed: those hold the user's keys.
fn qwen_home() -> PathBuf {
    from_env("QWEN_HOME").unwrap_or_else(|| fleetify_core::user_home().join(".qwen"))
}

/// Where qwen keeps its transcripts, and the titles beside them:
/// `$QWEN_RUNTIME_DIR` when it is set, else qwen's home.
fn runtime_dir(home: &Path) -> PathBuf {
    from_env("QWEN_RUNTIME_DIR").unwrap_or_else(|| home.to_path_buf())
}

/// The folder environment variable `key` names, with a leading `~` read as
/// the home folder, as qwen reads it. `None` when it isn't set.
fn from_env(key: &str) -> Option<PathBuf> {
    let value = std::env::var(key).ok().filter(|value| !value.is_empty())?;
    if value == "~" {
        return Some(fleetify_core::user_home());
    }
    match value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        Some(rest) => Some(fleetify_core::user_home().join(rest)),
        None => Some(PathBuf::from(value)),
    }
}

/// The sessions open under qwen's `home`, from its registry. Nothing when
/// qwen has no registry there. An error when the registry, or a file in it,
/// can't be read, or a file this version doesn't read stands for a process
/// that runs: what is open is unknown then.
fn open_sessions(home: &Path) -> Result<Vec<LiveSession>, String> {
    let unreadable =
        |e: std::io::Error| format!("could not read Qwen Code's session registry: {e}");
    let entries = match std::fs::read_dir(home.join("sessions")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let runtime = runtime_dir(home);
    let mut open = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name();
        // The temporary files qwen renames into place, and anything else,
        // aren't records.
        let Some(named_pid) = name.to_str().and_then(record_pid) else {
            continue;
        };
        let (record, registered) = match read_record(&entry.path()) {
            Ok(Some(read)) => read,
            // Deleted since the folder was read.
            Ok(None) => continue,
            Err(why) => {
                // Whatever a file this can't read says, a process that
                // doesn't run holds nothing.
                if process::runs(named_pid) {
                    return Err(why);
                }
                continue;
            }
        };
        // A file another process's record was copied into, as qwen reads it.
        if record.pid != named_pid {
            continue;
        }
        if !process::started_by(record.pid, registered) {
            continue;
        }
        open.push(live_session(&runtime, record));
    }
    Ok(open)
}

/// The pid a registry file's name gives, `<pid>.json` or
/// `<pid>-<8 hex>.json`. `None` for any other name.
fn record_pid(name: &str) -> Option<i64> {
    let stem = name.strip_suffix(".json")?;
    let (pid, slot) = match stem.split_once('-') {
        Some((pid, slot)) => (pid, Some(slot)),
        None => (stem, None),
    };
    let well_formed = !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && slot.is_none_or(|slot| {
            slot.len() == 8 && slot.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
    well_formed.then(|| pid.parse().ok()).flatten()
}

/// A registry file, as far as this reads it: what qwen itself requires of
/// one. The token it may carry for qwen's messages is never read into it.
#[derive(Deserialize)]
struct Record {
    #[serde(rename = "schemaVersion")]
    schema_version: f64,
    pid: i64,
    #[serde(rename = "sessionId")]
    session_id: String,
    cwd: String,
    /// The label qwen derives from the folder, which every record has.
    #[serde(rename = "name")]
    _label: String,
    #[serde(rename = "startedAt")]
    started_at: f64,
    #[serde(default)]
    kind: Value,
}

/// The record at `path`, with the moment it was registered. `None` when it
/// is gone. An error when it can't be read, or isn't a record this version
/// of qwen writes: one cut short, say, which qwen writes in place where it
/// can't rename, or one whose start is no moment.
fn read_record(path: &Path) -> Result<Option<(Record, SystemTime)>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not read a Qwen Code session record: {e}")),
    };
    if !meta.is_file() || meta.len() > MAX_RECORD_BYTES {
        return Err("a Qwen Code session record isn't one this version reads".to_string());
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not read a Qwen Code session record: {e}")),
    };
    serde_json::from_slice::<Record>(&bytes)
        .ok()
        .filter(|record| {
            record.schema_version <= SCHEMA_VERSION
                && record.pid > 0
                && !record.session_id.is_empty()
        })
        .and_then(|record| moment(record.started_at).map(|registered| Some((record, registered))))
        .ok_or_else(|| "a Qwen Code session record isn't one this version reads".to_string())
}

/// A moment as qwen writes it: milliseconds from the Unix epoch. `None` for
/// a number that is negative, not finite, or past what the system holds as
/// a moment (`as` saturates, and the sum is checked).
fn moment(millis: f64) -> Option<SystemTime> {
    if !millis.is_finite() || millis < 0.0 {
        return None;
    }
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(millis as u64))
}

/// What kind of process registered a record, as qwen reads it: a kind it
/// doesn't recognise is kept as it is, and no kind is the terminal UI's.
fn kind_of(record: &Record) -> &str {
    record
        .kind
        .as_str()
        .filter(|kind| {
            let mut chars = kind.chars();
            kind.len() <= 16
                && chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .unwrap_or("tui")
}

/// The session `record` names, as the listing has it. A row may be made of
/// it when qwen's terminal UI holds it and it gives a folder; held by
/// anything else it is open all the same, and a row it has already stays
/// open.
fn live_session(runtime: &Path, record: Record) -> LiveSession {
    let terminal = kind_of(&record) == "tui";
    let name = title(runtime, &record.cwd, &record.session_id);
    LiveSession {
        tool: TOOL,
        surfaceable: terminal && !record.cwd.is_empty(),
        where_: ExternalWhere::Terminal,
        state: ExternalState::Idle,
        pid: Some(record.pid),
        short_id: None,
        name,
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: terminal,
        cwd: record.cwd,
        upstream_id: record.session_id,
    }
}

/// A title file beside a transcript, as far as this reads it.
#[derive(Deserialize)]
struct TitleFile {
    #[serde(rename = "displayName")]
    display_name: String,
    source: String,
}

/// The title of session `id`, started in `cwd`, when the user set it or
/// qwen generated it: from `<id>.title.json` in the session's `chats`
/// folder. `None` when there is none, or qwen took it from the first prompt.
fn title(runtime: &Path, cwd: &str, id: &str) -> Option<String> {
    let safe = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !safe || cwd.is_empty() {
        return None;
    }
    let path = runtime
        .join("projects")
        .join(project_folder(cwd))
        .join("chats")
        .join(format!("{id}.title.json"));
    let file: TitleFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let title = file.display_name.trim();
    (matches!(file.source.as_str(), "manual" | "auto") && !title.is_empty())
        .then(|| title.to_string())
}

/// The name qwen gives the project folder of `cwd` (`sanitizeCwd`): every
/// character that isn't an ASCII letter or digit becomes `-`, one for each
/// UTF-16 unit it takes, after the folder is lowered on Windows.
fn project_folder(cwd: &str) -> String {
    let cwd = if cfg!(windows) {
        cwd.to_lowercase()
    } else {
        cwd.to_string()
    };
    let mut folder = String::with_capacity(cwd.len());
    for c in cwd.chars() {
        if c.is_ascii_alphanumeric() {
            folder.push(c);
        } else {
            folder.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    folder
}
