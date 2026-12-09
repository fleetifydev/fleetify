//! The Antigravity CLI adapter: which `agy` conversations are open in a
//! terminal.
//!
//! An interactive `agy` holds an exclusive lock on
//! `~/.gemini/antigravity-cli/presence/<conversation>.lock` for as long as
//! the conversation is open (agy 1.5.23's `presence` package). The file
//! stays when agy lets go, so it is the lock that tells an open
//! conversation:
//!
//! - On Linux, from the kernel's table of locks (`/proc/locks`), which also
//!   names the process that holds each one. No lock file is opened or
//!   locked to read it.
//! - On macOS and Windows, and on Linux where the table leaves the answer
//!   open, by trying the lock without waiting and letting go of it at once.
//!   An `agy` that opens the conversation in that instant finds it held, as
//!   if another `agy` had it open: a window of microseconds a pass, which
//!   the kernel's table spares Linux.
//!
//! The title agy gave a conversation, the folder it works in and whether it
//! runs come from agy's summaries, `conversation_summaries.db` beside the
//! locks, opened read-only and only while a conversation is open. Nothing
//! of a conversation's content is read.
//!
//! Fleetify's own runs (`agy acp`) left no presence file in this version:
//! they take no lock. Were one to, it is left out by its process and by the
//! id its row keeps (`own::leave_out`).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, SqlitePool};

use super::{off_runtime, own, spawned, AccountListing, ExternalState, ExternalWhere, LiveSession};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "antigravity-cli";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Antigravity CLI";

/// How long opening agy's summaries, and reading them, may each take.
const SUMMARIES_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a read of the summaries waits for agy's write to finish.
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// What is open under the System account, the one listing: an `agy` the
/// user runs in a terminal keeps its conversations in the home folder. An
/// account added in Fleetify is a home of Fleetify's own, which only
/// Fleetify's runs use. A listing that fails says why, at debug level: the
/// poller says it louder when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let sessions = open_conversations(pool, agy_dir(), since).await;
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Antigravity CLI's conversations failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where agy keeps its conversations, their locks and their summaries.
fn agy_dir() -> PathBuf {
    fleetify_core::user_home()
        .join(".gemini")
        .join("antigravity-cli")
}

/// The conversations open under `dir`, without the runs of Fleetify's own.
///
/// One whose summary can't be read is open all the same, with no folder:
/// its row stays open, and none is made for it.
async fn open_conversations(
    pool: &SqlitePool,
    dir: PathBuf,
    since: spawned::Since,
) -> Result<Vec<LiveSession>, String> {
    let presence = dir.join("presence");
    let held = off_runtime(move || held_conversations(&presence)).await??;
    if held.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = held.iter().map(|(id, _)| id.clone()).collect();
    let summaries = summaries(&dir.join("conversation_summaries.db"), &ids)
        .await
        .unwrap_or_else(|why| {
            tracing::debug!(
                "could not read Antigravity CLI's conversation summaries, \
                 so no row is made for what is open: {why}"
            );
            HashMap::new()
        });
    let sessions = held
        .into_iter()
        .map(|(id, pid)| {
            let summary = summaries.get(&id);
            live_session(id, pid, summary)
        })
        .collect();
    own::leave_out(pool, sessions, since).await
}

/// Whether a conversation's presence lock is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    /// It is, by the process named where that is known.
    Held(Option<i64>),
    Free,
}

/// The conversations whose presence lock in `presence` is held, each with
/// the process that holds it where that is known. Empty when agy keeps no
/// presence there.
///
/// A lock whose state can't be told makes the listing fail: which of the
/// conversations are open is unknown then, which is never "closed".
fn held_conversations(presence: &Path) -> Result<Vec<(String, Option<i64>)>, String> {
    let unreadable = |e: std::io::Error| format!("could not read agy's presence folder: {e}");
    let entries = match std::fs::read_dir(presence) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let kernel = kernel::Locks::read();
    let mut held = Vec::new();
    for entry in entries {
        let path = entry.map_err(unreadable)?.path();
        let Some(id) = conversation_of(&path) else {
            continue;
        };
        let presence = match kernel.presence(&path) {
            Some(presence) => Ok(presence),
            None => try_presence(&path),
        };
        match presence {
            Ok(Presence::Held(pid)) => held.push((id, pid)),
            Ok(Presence::Free) => {}
            // Gone since the folder was read: agy cleaned it up.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "could not tell whether a conversation's presence lock is held: {e}"
                ))
            }
        }
    }
    held.sort();
    Ok(held)
}

/// The conversation a presence lock is for, from its name,
/// `<conversation>.lock`. `None` for any other file, and for a name that
/// isn't an id agy makes: letters, digits and dashes.
fn conversation_of(path: &Path) -> Option<String> {
    if path.extension()? != "lock" {
        return None;
    }
    let id = path.file_stem()?.to_str()?;
    let well_formed = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    well_formed.then(|| id.to_string())
}

/// Windows' answer to opening a file that another process has open and
/// shares with no one.
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// Whether the lock at `path` is held, told by trying it without waiting.
/// A lock that was free has been taken, and is let go at once.
fn try_presence(path: &Path) -> std::io::Result<Presence> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
            return Ok(Presence::Held(None))
        }
        Err(e) => return Err(e),
    };
    match file.try_lock() {
        Ok(()) => {
            // Closing the file lets go too; this lets go first.
            let _ = file.unlock();
            Ok(Presence::Free)
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(Presence::Held(None)),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// The kernel's table of locks, which only Linux has (`/proc/locks`).
#[cfg(target_os = "linux")]
mod kernel {
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use super::Presence;

    /// An exclusive lock the table lists: the process that holds it, and
    /// the number of the inode it is on.
    struct Lock {
        pid: i64,
        ino: u64,
    }

    /// The table as read at the start of a pass. `None` inside when it
    /// couldn't be read.
    pub(super) struct Locks(Option<Vec<Lock>>);

    impl Locks {
        pub(super) fn read() -> Self {
            Self(
                std::fs::read_to_string("/proc/locks")
                    .ok()
                    .map(|table| table.lines().filter_map(parse).collect()),
            )
        }

        /// Whether the lock at `path` is held, and by which process, as
        /// the table says. `None` when it can't tell: it couldn't be read,
        /// or a lock it lists on an inode of that number is held by a
        /// process whose open files can't be looked at.
        ///
        /// The table names a file's device in its own way, which isn't
        /// always the one a file's metadata gives (btrfs subvolumes, for
        /// one). So a lock is matched by the inode's number, and taken as
        /// this file's only when its holder has this very file open.
        pub(super) fn presence(&self, path: &Path) -> Option<Presence> {
            let locks = self.0.as_ref()?;
            let meta = std::fs::metadata(path).ok()?;
            let (dev, ino) = (meta.dev(), meta.ino());
            for lock in locks.iter().filter(|lock| lock.ino == ino) {
                match has_open(lock.pid, dev, ino) {
                    Some(true) => return Some(Presence::Held(Some(lock.pid))),
                    Some(false) => {}
                    None => return None,
                }
            }
            Some(Presence::Free)
        }
    }

    /// One line of the table, when it is an exclusive lock that is held:
    /// `1: FLOCK  ADVISORY  WRITE 4242 103:02:24393339 0 EOF`. A process
    /// that waits for a lock has `->` before the type.
    fn parse(line: &str) -> Option<Lock> {
        let mut fields = line.split_whitespace().skip(1);
        if fields.next()? == "->" {
            return None;
        }
        // ADVISORY or MANDATORY.
        fields.next()?;
        if fields.next()? != "WRITE" {
            return None;
        }
        let pid = fields.next()?.parse().ok()?;
        let ino = fields.next()?.rsplit(':').next()?.parse().ok()?;
        Some(Lock { pid, ino })
    }

    /// Whether process `pid` has the file `dev`/`ino` open. `None` when
    /// that can't be told: its open files can't be listed (another user's
    /// process, one that has ended), or the lock names no process (one on
    /// an open file description).
    fn has_open(pid: i64, dev: u64, ino: u64) -> Option<bool> {
        if pid <= 0 {
            return None;
        }
        let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?;
        Some(fds.flatten().any(|fd| {
            std::fs::metadata(fd.path()).is_ok_and(|meta| meta.dev() == dev && meta.ino() == ino)
        }))
    }
}

/// No table of locks to read: every lock is tried
/// ([`try_presence`]).
#[cfg(not(target_os = "linux"))]
mod kernel {
    use std::path::Path;

    use super::Presence;

    pub(super) struct Locks;

    impl Locks {
        pub(super) fn read() -> Self {
            Self
        }

        pub(super) fn presence(&self, _path: &Path) -> Option<Presence> {
            None
        }
    }
}

/// What agy's summary says of a conversation.
#[derive(Debug, Clone, Default)]
struct Summary {
    title: String,
    /// The folder it works in: the first of its workspaces. `None` when it
    /// names none this can read.
    cwd: Option<String>,
    /// Its run status, as agy writes it.
    status: String,
    /// How many steps it has. A conversation nobody has sent a message to
    /// has none.
    steps: i64,
    /// The conversation it was spawned from, empty for one of its own.
    parent: String,
}

/// What agy's summaries in `db` say of the conversations `ids`, read
/// through a read-only connection. Empty when there is no such file. An
/// error when it can't be opened or read in time, or its table isn't what
/// this version of agy writes.
async fn summaries(db: &Path, ids: &[String]) -> Result<HashMap<String, Summary>, String> {
    match tokio::fs::metadata(db).await {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(HashMap::new()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(format!("could not look for the summaries: {e}")),
    }
    let options = SqliteConnectOptions::new()
        .filename(db)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(BUSY_TIMEOUT);
    let mut conn = tokio::time::timeout(SUMMARIES_TIMEOUT, options.connect())
        .await
        .map_err(|_| "opening the summaries took too long".to_string())?
        .map_err(|e| format!("could not open the summaries: {e}"))?;
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT conversation_id, title, workspace_uris, status, step_count, \
         parent_conversation_id FROM conversation_summaries \
         WHERE conversation_id IN ({placeholders})"
    );
    type Row = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<String>,
    );
    let mut query = sqlx::query_as::<_, Row>(&sql);
    for id in ids {
        query = query.bind(id);
    }
    let rows = tokio::time::timeout(SUMMARIES_TIMEOUT, query.fetch_all(&mut conn)).await;
    let _ = conn.close().await;
    let rows = rows
        .map_err(|_| "reading the summaries took too long".to_string())?
        .map_err(|e| format!("could not read the summaries: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(id, title, workspaces, status, steps, parent)| {
            let summary = Summary {
                title: title.unwrap_or_default(),
                cwd: workspaces.as_deref().and_then(folder_of),
                status: status.unwrap_or_default(),
                steps: steps.unwrap_or(0),
                parent: parent.unwrap_or_default(),
            };
            (id, summary)
        })
        .collect())
}

/// The folder of the first workspace agy lists for a conversation, a JSON
/// array of `file:` URIs. `None` when it lists none this can read.
fn folder_of(workspace_uris: &str) -> Option<String> {
    let uris: Vec<Value> = serde_json::from_str(workspace_uris).ok()?;
    uris.iter().filter_map(Value::as_str).find_map(|uri| {
        let path = url::Url::parse(uri).ok()?.to_file_path().ok()?;
        Some(path.to_string_lossy().into_owned())
    })
}

/// What a conversation is doing, from the run status agy keeps in its
/// summary. Running, busy or cancelling is at work. At rest otherwise:
/// idle, unspecified, and a status this version of agy didn't write, which
/// says nothing of work. agy keeps nothing that says a conversation waits
/// on the user, so none does here.
pub fn map_state(status: &str) -> ExternalState {
    match status {
        "CASCADE_RUN_STATUS_RUNNING"
        | "CASCADE_RUN_STATUS_BUSY"
        | "CASCADE_RUN_STATUS_CANCELING" => ExternalState::Working,
        _ => ExternalState::Idle,
    }
}

/// Conversation `id` as the listing has it: open in a terminal, held by
/// process `pid` where that is known, as its summary describes it.
///
/// A row may be made of it once its summary gives it a folder and at least
/// one step, and it is no conversation another one spawned. Without that it
/// is open all the same: a row it has already stays open.
fn live_session(id: String, pid: Option<i64>, summary: Option<&Summary>) -> LiveSession {
    let cwd = summary.and_then(|s| s.cwd.clone()).unwrap_or_default();
    let surfaceable =
        !cwd.is_empty() && summary.is_some_and(|s| s.steps > 0 && s.parent.is_empty());
    LiveSession {
        tool: TOOL,
        upstream_id: id,
        cwd,
        where_: ExternalWhere::Terminal,
        state: summary.map_or(ExternalState::Idle, |s| map_state(&s.status)),
        pid,
        short_id: None,
        name: summary
            .map(|s| s.title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_string),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: true,
        surfaceable,
    }
}
