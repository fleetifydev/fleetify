//! The GitHub Copilot CLI adapter: which `copilot` sessions are open.
//!
//! Copilot keeps a folder per session, `~/.copilot/session-state/<session>/`
//! (`$COPILOT_HOME` stands for `~/.copilot` where it is set), and each
//! process that holds a session keeps a lock in its folder that names it,
//! `inuse.<pid>.lock`, which it deletes when it lets the session go or
//! exits (copilot 1.0.124). Copilot goes by that lock itself: it won't
//! resume or prune a session another process of its holds. One that crashed
//! leaves its lock behind, so a lock counts only while its process runs and
//! started no later than the lock was last written
//! ([`process::started_by`]). `copilot` is never run here, and what a lock
//! holds isn't read: its name says it all.
//!
//! Copilot isn't open source: the lock and the files beside it are as its
//! shipped bundle has them. Every process that holds a session takes the
//! same lock: the terminal UI, a run in print mode, and a `copilot --acp` or
//! `--headless` another app drives. The lock doesn't say which, so each
//! counts as a terminal. A run given a home of its own (`--config-dir`)
//! isn't found.
//!
//! A session's folder comes from its `workspace.yaml`. What Copilot names a
//! session after isn't known, and may be the first prompt, so no title is
//! read: a row is named after its folder. Nothing on disk says what a
//! session is doing, so every one is idle here. Nothing of a conversation
//! is read.
//!
//! Fleetify's own runs (`copilot --acp`) are left out by their process,
//! which Fleetify registers while it runs ([`spawned`]), or by the process
//! that one descends from, and by the id their row keeps.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use super::{
    bounded, files, off_runtime, own, process, spawned, AccountListing, ExternalState,
    ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "github-copilot";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "GitHub Copilot CLI";

/// How many generations up from a lock's process a run of Fleetify's is
/// looked for (`own::leave_out_lineage`): npm's `copilot` starts the
/// program that takes the lock as its child, on Windows npm's `.cmd`
/// launcher comes before it, and the program may start itself anew there.
const OWN_GENERATIONS: usize = 3;

/// What is open under the System account, the one listing: a `copilot` the
/// user runs keeps its sessions in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let home = copilot_home();
    let listed = bounded(TOOL, async move {
        off_runtime(move || open_sessions(&home)).await?
    })
    .await;
    let sessions = match listed {
        Ok(sessions) => own::leave_out_lineage(pool, sessions, since, OWN_GENERATIONS).await,
        Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of GitHub Copilot's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where Copilot keeps its state: `$COPILOT_HOME` when it is set, with a
/// leading `~` read as the home folder, else `~/.copilot`, on every system.
fn copilot_home() -> PathBuf {
    let Some(home) = std::env::var("COPILOT_HOME")
        .ok()
        .filter(|home| !home.is_empty())
    else {
        return fleetify_core::user_home().join(".copilot");
    };
    if home == "~" {
        return fleetify_core::user_home();
    }
    match home.strip_prefix("~/").or_else(|| home.strip_prefix("~\\")) {
        Some(rest) => fleetify_core::user_home().join(rest),
        None => PathBuf::from(home),
    }
}

/// The sessions open under Copilot's `home`: one entry for each process
/// that holds one. Nothing when Copilot has no sessions folder there. An
/// error when a folder that may hold a lock can't be read, or a lock whose
/// process runs can't be told a lock or not: what is open is unknown then.
fn open_sessions(home: &Path) -> Result<Vec<LiveSession>, String> {
    let unreadable =
        |e: std::io::Error| format!("could not read GitHub Copilot's sessions folder: {e}");
    let sessions = match std::fs::read_dir(home.join("session-state")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let mut open = Vec::new();
    for session in sessions {
        let session = session.map_err(unreadable)?;
        let name = session.file_name();
        let Some(id) = name.to_str().filter(|id| is_session_id(id)) else {
            continue;
        };
        if !session.file_type().map_err(unreadable)?.is_dir() {
            continue;
        }
        let dir = session.path();
        let holders = holders(&dir)?;
        if holders.is_empty() {
            continue;
        }
        let cwd = folder(&dir).unwrap_or_default();
        open.extend(
            holders
                .into_iter()
                .map(|pid| live_session(id.to_string(), cwd.clone(), pid)),
        );
    }
    Ok(open)
}

/// Whether `id` can be the id Copilot gives a session (a UUID), and so one
/// folder's name.
fn is_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The processes that hold the session in `dir`, going by its locks: those
/// that run and started no later than their lock was last written. An
/// error when the folder can't be read, or what is there as a lock isn't a
/// file or can't be looked at, while its process runs.
fn holders(dir: &Path) -> Result<Vec<i64>, String> {
    let unreadable =
        |e: std::io::Error| format!("could not read a GitHub Copilot session's folder: {e}");
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // Gone since the sessions were read.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let mut holders = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(lock_pid) else {
            continue;
        };
        let written = match entry.metadata() {
            Ok(meta) if meta.is_file() => meta.modified(),
            Ok(_) => Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "it isn't a file",
            )),
            Err(e) => Err(e),
        };
        match written {
            Ok(written) if process::started_by(pid, written) => holders.push(pid),
            Ok(_) => {}
            // Let go since the folder was read.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            // Whatever is there, a process that doesn't run holds nothing.
            Err(e) if process::runs(pid) => {
                return Err(format!(
                    "could not tell whether a GitHub Copilot session's lock is held: {e}"
                ));
            }
            Err(_) => {}
        }
    }
    Ok(holders)
}

/// The pid a lock's name gives, `inuse.<pid>.lock`. `None` for any other
/// name.
fn lock_pid(name: &str) -> Option<i64> {
    let pid = name.strip_prefix("inuse.")?.strip_suffix(".lock")?;
    let well_formed = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit());
    well_formed.then(|| pid.parse().ok()).flatten()
}

/// The folder the session in `dir` works in, from its `workspace.yaml`.
/// `None` when that can't be read, or gives none this reads.
fn folder(dir: &Path) -> Option<String> {
    let path = dir.join("workspace.yaml");
    let (bytes, _) = files::read(&path, files::MAX_BYTES).ok().flatten()?;
    top_level_text(std::str::from_utf8(&bytes).ok()?, "cwd")
}

/// The text under the top-level key `key` of `yaml`, a list of keys and
/// values, as Copilot writes one: on the key's own line, plain or in
/// quotes. `None` when there is no such key, or it holds anything else (no
/// value, a list, text over several lines).
fn top_level_text(yaml: &str, key: &str) -> Option<String> {
    let mut lines = yaml.lines();
    let value = lines.find_map(|line| {
        let value = line.strip_prefix(key)?.strip_prefix(':')?;
        (value.is_empty() || value.starts_with([' ', '\t'])).then_some(value.trim())
    })?;
    // A line further in than the key goes on with its value.
    if lines
        .next()
        .is_some_and(|next| next.starts_with([' ', '\t']))
    {
        return None;
    }
    let text = match value.chars().next()? {
        // The escapes a path may need are JSON's too.
        '"' => serde_json::from_str(value).ok()?,
        '\'' => {
            let inner = value.strip_prefix('\'')?.strip_suffix('\'')?;
            // Two quotes stand for one: one by itself ends the text.
            if inner.split("''").any(|part| part.contains('\'')) {
                return None;
            }
            inner.replace("''", "'")
        }
        // What starts something other than plain text.
        first if "-?:,[]{}#&*!|>%@`".contains(first) => return None,
        _ if matches!(value, "~" | "null" | "Null" | "NULL")
            || value.contains(": ")
            || value.contains(" #")
            || value.ends_with(':') =>
        {
            return None
        }
        _ => value.to_string(),
    };
    (!text.is_empty()).then_some(text)
}

/// Session `id`, which works in `cwd` and process `pid` holds, as the
/// listing has it. A row may be made of it when it gives a folder. Without
/// one it is open all the same: a row it has already stays open.
fn live_session(id: String, cwd: String, pid: i64) -> LiveSession {
    LiveSession {
        tool: TOOL,
        upstream_id: id,
        surfaceable: !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state: ExternalState::Idle,
        pid: Some(pid),
        short_id: None,
        name: None,
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: true,
    }
}
