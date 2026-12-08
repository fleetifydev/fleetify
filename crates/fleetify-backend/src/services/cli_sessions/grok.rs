//! The Grok Build adapter: which `grok` sessions are open in a terminal.
//!
//! An interactive `grok` writes each session it opens into
//! `~/.grok/active_sessions.json` (`$GROK_HOME` stands for `~/.grok` where
//! it is set), and takes it out when it closes it. grok 0.2.56 names an
//! entry's process `pid` and its opening `opened_at`; which field names the
//! session wasn't seen, no session being open ([`SESSION_FIELDS`]). A
//! `grok` that ended without taking its entry out leaves it behind, so an
//! entry counts only while its process runs and started no later than the
//! session opened ([`process::started_by`]). Every start of `grok` rewrites
//! that file: `grok` is never run here, the file is only read.
//!
//! A session's folder and the title grok gave it come from its
//! `sessions/<folder>/<session>/summary.json`. Nothing of its conversation
//! is read. grok writes down nothing of what a session is doing, so every
//! one is idle here.
//!
//! Fleetify's own runs (`grok agent stdio`) are left out by their process,
//! which Fleetify registers while it runs ([`spawned`]), and by the id
//! their row keeps.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};
use sqlx::SqlitePool;

use super::{
    off_runtime, own, process, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "grok-build";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Grok Build";

/// The fields an entry of `active_sessions.json` may name its session by,
/// in the order they are looked at. An entry that names it by none of
/// these is matched by any of its text fields that names a session
/// grok keeps ([`session_of`]).
const SESSION_FIELDS: [&str; 3] = ["session_id", "sessionId", "id"];

/// What is open under the System account, the one listing: a `grok` the
/// user runs in a terminal keeps its sessions in the home folder. An
/// account added in Fleetify is a home of Fleetify's own, which only
/// Fleetify's runs use. A listing that fails says why, at debug level: the
/// poller says it louder when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let home = grok_home();
    let sessions = match off_runtime(move || open_sessions(&home)).await {
        Ok(Ok(sessions)) => own::leave_out(pool, sessions, since).await,
        Ok(Err(why)) | Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Grok Build's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where grok keeps its state: `$GROK_HOME` when it is set, else `~/.grok`.
fn grok_home() -> PathBuf {
    std::env::var_os("GROK_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fleetify_core::user_home().join(".grok"))
}

/// The sessions open under grok's `home`, from `active_sessions.json`.
/// Nothing when grok isn't installed there. An error when the file is there
/// and can't be read, or isn't the list this version of grok writes (one
/// that grok is writing as it is read, say): what is open is unknown then.
fn open_sessions(home: &Path) -> Result<Vec<LiveSession>, String> {
    let bytes = match std::fs::read(home.join("active_sessions.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("could not read grok's active sessions: {e}")),
    };
    let entries = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(entries)) => entries,
        Ok(_) => return Err("grok's active sessions aren't a list this version reads".to_string()),
        Err(e) => {
            return Err(format!(
                "grok's active sessions aren't JSON this reads: {e}"
            ))
        }
    };
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let sessions_root = home.join("sessions");
    let folders = session_folders(&sessions_root);
    Ok(entries
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|entry| live_session(entry, &folders))
        .collect())
}

/// The folders grok files its sessions in, one per working folder:
/// `sessions/<the folder, percent-encoded>/`.
fn session_folders(sessions_root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(sessions_root)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default()
}

/// One entry of `active_sessions.json` as the listing has it, when its
/// process still runs as the one that opened the session, and it names a
/// session grok keeps.
fn live_session(entry: &Map<String, Value>, folders: &[PathBuf]) -> Option<LiveSession> {
    let pid = entry.get("pid").and_then(Value::as_i64)?;
    let opened_at = entry.get("opened_at").and_then(moment)?;
    if !process::started_by(pid, opened_at) {
        return None;
    }
    let (session, dir) = session_of(entry, folders)?;
    let summary = read_summary(&dir.join("summary.json"), &session);
    let cwd = summary
        .as_ref()
        .and_then(|summary| summary.cwd.clone())
        .unwrap_or_default();
    let surfaceable = !cwd.is_empty() && summary.as_ref().is_some_and(|summary| !summary.hidden);
    Some(LiveSession {
        tool: TOOL,
        upstream_id: session,
        cwd,
        where_: ExternalWhere::Terminal,
        state: ExternalState::Idle,
        pid: Some(pid),
        short_id: None,
        name: summary.and_then(|summary| summary.title),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: true,
        surfaceable,
    })
}

/// A moment as grok may write it: RFC 3339 text, or a count from the Unix
/// epoch, in seconds or (past what seconds can reach for centuries) in
/// milliseconds.
fn moment(value: &Value) -> Option<SystemTime> {
    if let Some(text) = value.as_str() {
        let at = chrono::DateTime::parse_from_rfc3339(text).ok()?;
        let millis = u64::try_from(at.timestamp_millis()).ok()?;
        return Some(SystemTime::UNIX_EPOCH + Duration::from_millis(millis));
    }
    let count = value
        .as_u64()
        .or_else(|| value.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))?;
    let since_epoch = if count > 100_000_000_000 {
        Duration::from_millis(count)
    } else {
        Duration::from_secs(count)
    };
    Some(SystemTime::UNIX_EPOCH + since_epoch)
}

/// The session an entry names, with the folder grok keeps it in. The
/// fields of [`SESSION_FIELDS`] come first; then any text field whose value
/// names a session grok keeps.
fn session_of(entry: &Map<String, Value>, folders: &[PathBuf]) -> Option<(String, PathBuf)> {
    let named = SESSION_FIELDS.iter().filter_map(|field| entry.get(*field));
    let others = entry
        .iter()
        .filter(|(field, _)| !SESSION_FIELDS.contains(&field.as_str()))
        .map(|(_, value)| value);
    named
        .chain(others)
        .filter_map(Value::as_str)
        .filter(|id| is_session_id(id))
        .find_map(|id| {
            let dir = folders
                .iter()
                .map(|folder| folder.join(id))
                .find(|dir| dir.join("summary.json").is_file())?;
            Some((id.to_string(), dir))
        })
}

/// Whether `id` can be the id grok gives a session, and so one folder's
/// name: letters, digits and dashes.
fn is_session_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// What a session's `summary.json` says of it, as far as this reads it.
struct Summary {
    /// The folder it works in.
    cwd: Option<String>,
    /// The title grok made for it.
    title: Option<String>,
    /// Whether grok keeps it out of sight.
    hidden: bool,
}

/// The summary of `session` at `path`. `None` when it can't be read, or
/// is another session's.
fn read_summary(path: &Path, session: &str) -> Option<Summary> {
    let summary: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let info = summary.get("info")?;
    if info.get("id").and_then(Value::as_str) != Some(session) {
        return None;
    }
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    Some(Summary {
        cwd: text(info.get("cwd")),
        title: text(summary.get("generated_title")),
        hidden: summary
            .get("hidden")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}
