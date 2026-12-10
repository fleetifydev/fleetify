//! The Kilo CLI adapter: which Kilo sessions have a turn running.
//!
//! A Kilo process that runs a turn of a session marks it with a file in
//! its state folder, `~/.local/state/kilo/session-turn/<session>.<pid>`,
//! which holds its machine's name. It refreshes the file's time every 20 s
//! and deletes it when the turn ends (kilocode 7.8.40's
//! `kilocode/session/turn.ts`). Kilo itself goes by these markers to tell a
//! turn another process runs, and this counts one as Kilo does:
//!
//! - One this machine wrote, while its process runs, for up to a day after
//!   its last refresh (a process that was suspended keeps it). Kilo asks no
//!   more of it; here the process must have started no later than that
//!   refresh too ([`process::started_by`]), so one that got its number
//!   since doesn't count.
//! - One another machine wrote (a home shared over the network), for a
//!   minute after its last refresh: held by no process this can name.
//!
//! Kilo clears away the markers it finds stale. This only reads them, and
//! `kilo` is never run here.
//!
//! So a session counts while a turn of it runs. One at rest in the terminal
//! UI isn't listed, as an OpenCode session at rest isn't. A turn that waits
//! on the user keeps its marker, so it counts as working: only Kilo's own
//! server tells the two apart, to a client that presents its token, which
//! Fleetify doesn't read. Nor does a marker say what kind of process wrote
//! it (the terminal UI, `kilo run`, the server an editor drives), so each
//! counts as a terminal.
//!
//! A session's folder and title come from Kilo's database,
//! `~/.local/share/kilo/kilo.db`, opened read-only and only while a turn
//! runs; the messages it keeps are never read. A title Kilo hasn't
//! generated yet (`New session - …`) is left out, and a session another one
//! spawned (a subagent's) isn't listed: it works for that one.
//!
//! Fleetify's own runs (`kilo acp`) are left out by their process, which
//! Fleetify registers while it runs, or by the process that one descends
//! from, and by the id their row keeps.

use std::collections::{BTreeSet, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sqlx::SqlitePool;

use super::{
    files, host, off_runtime, own, process, spawned, sqlite, AccountListing, ExternalState,
    ExternalWhere, LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "kilo-cli";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Kilo CLI";

/// How long Kilo counts a marker of this machine's for without a refresh
/// (`limit`).
const STALE_HERE: Duration = Duration::from_secs(24 * 60 * 60);

/// How long Kilo counts another machine's marker for without a refresh
/// (`ttl`).
const STALE_ELSEWHERE: Duration = Duration::from_secs(60);

/// How many generations up from a marker's process a run of Fleetify's is
/// looked for (`own::leave_out_lineage`): npm's `kilo` starts the program
/// as its child, and on Windows npm's `.cmd` launcher comes before it.
const OWN_GENERATIONS: usize = 2;

/// What is open under the System account, the one listing: a `kilo` the
/// user runs keeps its state in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let sessions =
        own::list_others(TOOL, pool, since, OWN_GENERATIONS, open_sessions(paths())).await;
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Kilo's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where Kilo keeps what this reads.
struct Paths {
    /// The folders it may mark its turns in.
    turns: Vec<PathBuf>,
    /// Its database. `None` when it keeps none on disk.
    db: Option<PathBuf>,
}

/// Where Kilo marks its turns and keeps its sessions, as it resolves them
/// on every system: in `kilo` under `$XDG_STATE_HOME` and `$XDG_DATA_HOME`,
/// or under `~/.local/state` and `~/.local/share` where those aren't set.
///
/// Without `$XDG_STATE_HOME`, Kilo keeps its state in its data folder
/// instead when it has before, or can't write to the other: which one
/// can't be told without writing there, so both are looked in. `$KILO_DB`
/// names another database. A development build of Kilo, which keeps one of
/// its own, isn't followed.
fn paths() -> Paths {
    let env = |key: &str| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let local = fleetify_core::user_home().join(".local");
    let data = env("XDG_DATA_HOME")
        .unwrap_or_else(|| local.join("share"))
        .join("kilo");
    let states = match env("XDG_STATE_HOME") {
        Some(state) => vec![state.join("kilo")],
        None => vec![data.join("state"), local.join("state").join("kilo")],
    };
    let db = match env("KILO_DB") {
        Some(db) if db.as_os_str() == ":memory:" => None,
        // A name is one in the data folder; a whole path stays as it is.
        Some(db) => Some(data.join(db)),
        None => Some(data.join("kilo.db")),
    };
    Paths {
        turns: states
            .into_iter()
            .map(|state| state.join("session-turn"))
            .collect(),
        db,
    }
}

/// What runs a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// A process on this machine, which runs.
    Here(i64),
    /// A process of another machine's, which can't be checked here.
    Elsewhere,
}

/// The sessions Kilo runs a turn for now. Nothing when Kilo has marked
/// none. An error when that can't be told: what is open is unknown then.
///
/// One whose folder can't be read from Kilo's database is open all the
/// same: its row stays open, and none is made for it.
async fn open_sessions(paths: Paths) -> Result<Vec<LiveSession>, String> {
    let dirs = paths.turns;
    let running = off_runtime(move || running_turns(&dirs)).await??;
    if running.is_empty() {
        return Ok(Vec::new());
    }
    let described = match paths.db {
        Some(db) => described(&db, &running).await.unwrap_or_else(|why| {
            tracing::debug!(
                "could not read Kilo's sessions, so no row is made for what is open: {why}"
            );
            HashMap::new()
        }),
        None => HashMap::new(),
    };
    Ok(running
        .into_iter()
        .filter_map(|(id, holder)| {
            let session = described.get(&id);
            live_session(id, holder, session)
        })
        .collect())
}

/// The sessions with a turn marked in `dirs` that runs, each with what runs
/// it. None where there is no such folder. An error when one can't be read,
/// or a marker in it can't be told to count or not.
fn running_turns(dirs: &[PathBuf]) -> Result<Vec<(String, Holder)>, String> {
    let unreadable = |e: std::io::Error| format!("could not read Kilo's turn markers: {e}");
    let host = host::this_host();
    let mut running = Vec::new();
    for dir in dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(unreadable(e)),
        };
        for entry in entries {
            let entry = entry.map_err(unreadable)?;
            let name = entry.file_name();
            let Some((id, pid)) = name.to_str().and_then(marker_of) else {
                continue;
            };
            if let Some(holder) = holder(&entry.path(), pid, host.as_deref())? {
                running.push((id.to_string(), holder));
            }
        }
    }
    Ok(running)
}

/// The session and the process a marker's name gives, `<session>.<pid>`.
/// `None` for any other name.
fn marker_of(name: &str) -> Option<(&str, i64)> {
    let (id, pid) = name.rsplit_once('.')?;
    let well_formed = is_session_id(id) && pid.bytes().all(|b| b.is_ascii_digit());
    let pid = pid.parse().ok().filter(|&pid| pid > 0)?;
    well_formed.then_some((id, pid))
}

/// Whether `id` can be a session's: Kilo's start with `ses`.
fn is_session_id(id: &str) -> bool {
    id.starts_with("ses")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What runs the turn marked by the file at `marker`, named for process
/// `pid`. `host` is this machine's name, where it can be read. `None` when
/// the marker doesn't count. An error when it can't be read, or names no
/// machine (one Kilo is writing), unless it can't count whatever it says:
/// no process `pid` runs here, and it wasn't refreshed lately enough for
/// another machine's.
fn holder(marker: &Path, pid: i64, host: Option<&str>) -> Result<Option<Holder>, String> {
    let why = match files::read(marker, files::MAX_BYTES) {
        // Deleted since the folder was read.
        Ok(None) => return Ok(None),
        Ok(Some((bytes, meta))) => match (machine(&bytes), meta.modified()) {
            (Some(machine), Ok(refreshed)) => {
                return Ok(counts(machine, pid, refreshed, host));
            }
            (None, _) => "it isn't one this version reads".to_string(),
            (_, Err(e)) => e.to_string(),
        },
        Err(e) => e.to_string(),
    };
    let refreshed = std::fs::symlink_metadata(marker).and_then(|meta| meta.modified());
    let stale = match refreshed {
        Ok(refreshed) => age_of(refreshed) > STALE_ELSEWHERE,
        Err(e) => e.kind() == ErrorKind::NotFound,
    };
    if stale && !process::runs(pid) {
        return Ok(None);
    }
    Err(format!("could not read a Kilo turn marker: {why}"))
}

/// The machine's name a marker holds. `None` when it holds none.
fn machine(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|name| !name.is_empty())
}

/// What runs the turn that process `pid` of the machine named `machine`
/// marked, last refreshed at `refreshed`, as long as that counts.
fn counts(machine: &str, pid: i64, refreshed: SystemTime, host: Option<&str>) -> Option<Holder> {
    let age = age_of(refreshed);
    if host::is_other_host(Some(machine), host) {
        return (age <= STALE_ELSEWHERE).then_some(Holder::Elsewhere);
    }
    (age <= STALE_HERE && process::started_by(pid, refreshed)).then_some(Holder::Here(pid))
}

/// How long ago `at` was. A time ahead of this clock's is now.
fn age_of(at: SystemTime) -> Duration {
    SystemTime::now().duration_since(at).unwrap_or_default()
}

/// What Kilo's database says of a session.
struct Described {
    /// The folder it works in.
    cwd: Option<String>,
    /// The title Kilo generated or the user set.
    title: Option<String>,
    /// Whether another session spawned it.
    child: bool,
}

/// What Kilo's database at `db` says of the sessions in `running`. Empty
/// when there is no such file. An error when it can't be read, or isn't the
/// table this version of Kilo writes.
async fn described(
    db: &Path,
    running: &[(String, Holder)],
) -> Result<HashMap<String, Described>, String> {
    let ids: BTreeSet<&str> = running.iter().map(|(id, _)| id.as_str()).collect();
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql =
        format!("SELECT id, parent_id, directory, title FROM session WHERE id IN ({placeholders})");
    type Row = (String, Option<String>, Option<String>, Option<String>);
    let rows = sqlite::read(db, async |conn| {
        // Safe: only `?` placeholders are formatted in; the ids are bound.
        let mut query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql));
        for id in ids {
            query = query.bind(id);
        }
        query
            .fetch_all(conn)
            .await
            .map_err(|e| format!("could not query them: {e}"))
    })
    .await?
    .unwrap_or_default();
    let text = |value: Option<String>| {
        value
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    Ok(rows
        .into_iter()
        .map(|(id, parent, directory, title)| {
            let session = Described {
                // As it stands: a folder's name may start or end in a space.
                cwd: directory
                    .filter(|folder| !folder.is_empty())
                    .map(|folder| as_spelled_here(&folder)),
                title: text(title).filter(|title| !is_default_title(title)),
                child: text(parent).is_some(),
            };
            (id, session)
        })
        .collect())
}

/// `folder`, as Kilo stores one, as this system spells it: Kilo stores
/// `C:\x` as `C:/x`.
fn as_spelled_here(folder: &str) -> String {
    let bytes = folder.as_bytes();
    let windows = folder.starts_with("//")
        || (bytes.first().is_some_and(u8::is_ascii_alphabetic) && folder.get(1..3) == Some(":/"));
    if cfg!(windows) && windows {
        folder.replace('/', "\\")
    } else {
        folder.to_string()
    }
}

/// Whether `title` is the one Kilo gives a session before it generates one:
/// `New session - ` or `Child session - `, and a time as JavaScript writes
/// it (`toISOString`).
fn is_default_title(title: &str) -> bool {
    const FORM: &[u8] = b"0000-00-00T00:00:00.000Z";
    ["New session - ", "Child session - "]
        .iter()
        .filter_map(|prefix| title.strip_prefix(prefix))
        .any(|time| {
            time.len() == FORM.len()
                && time.bytes().zip(FORM).all(|(byte, &form)| {
                    if form == b'0' {
                        byte.is_ascii_digit()
                    } else {
                        byte == form
                    }
                })
        })
}

/// Session `id`, whose turn `holder` runs, as the listing has it. `None`
/// for one another session spawned.
///
/// A row may be made of it when a process on this machine runs the turn,
/// and Kilo's database gives it a folder. Without that it is open all the
/// same: a row it has already stays open.
fn live_session(id: String, holder: Holder, session: Option<&Described>) -> Option<LiveSession> {
    if session.is_some_and(|session| session.child) {
        return None;
    }
    let pid = match holder {
        Holder::Here(pid) => Some(pid),
        Holder::Elsewhere => None,
    };
    let here = pid.is_some();
    let cwd = session
        .and_then(|session| session.cwd.clone())
        .unwrap_or_default();
    Some(LiveSession {
        tool: TOOL,
        upstream_id: id,
        surfaceable: here && !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state: ExternalState::Working,
        pid,
        short_id: None,
        name: session.and_then(|session| session.title.clone()),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: here,
    })
}
