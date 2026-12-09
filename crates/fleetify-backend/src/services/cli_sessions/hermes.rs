//! The Hermes Agent adapter: which Hermes sessions are open, and where.
//!
//! Hermes writes each session a process holds into its active-session
//! registry, `runtime/active_sessions.json` in its home (`~/.hermes`, or
//! `%LOCALAPPDATA%\hermes` on Windows; `$HERMES_HOME` where it is set), and
//! one more in each of its profiles' homes (`profiles/<name>/`):
//! hermes-agent 1.0.0's `hermes_cli/active_sessions.py`. Each entry names
//! the session, the surface that holds it, the process, and when that
//! started. Hermes rewrites the file in one step, under a lock of its own,
//! and an entry whose process ended stays until the next rewrite: so an
//! entry counts only while its process runs and started no later than
//! Hermes says ([`process::started_by`]). `hermes` is never run here, its
//! files are only read.
//!
//! The surface says what holds the session:
//!
//! - `cli`, the classic terminal CLI, for as long as it runs, and `tui`,
//!   Hermes's terminal UI: a terminal.
//! - `gateway:<platform>`, a turn Hermes's gateway runs, for as long as it
//!   runs: in a messaging app, or for a client on this machine
//!   (`gateway:local`), under the session's routing key, which `state.db`
//!   ties to the session. A turn of a terminal's session counts as the
//!   terminal's. One whose session `state.db` can't name leaves what is
//!   open unknown: it may be of a session that has a row.
//! - Any other (the desktop app, one a newer Hermes adds): something
//!   Fleetify has no name for. The session is open all the same, and no row
//!   is made of it.
//!
//! A session's folder, title and source come from the home's `state.db`,
//! opened read-only and only while something there is open. A title Hermes
//! took from the first message (`derived`) is left out. A new session of
//! the classic CLI holds its entry under an id the CLI made up before the
//! gateway gave the session its own, which `state.db` doesn't know: it is
//! open all the same, with no folder, and its row comes from its turns.
//!
//! A gateway entry is a turn at work. Hermes writes down that a turn waits
//! on the user only a minute late, so such a turn counts as working. Any
//! other entry is idle.
//!
//! Fleetify's own runs (`hermes acp`) never register: their turns run in the
//! gateway, in sessions `state.db` has as `acp`'s, which get no row, and the
//! id their row keeps leaves them out. The gateway serves every client, so
//! its process says nothing of whose turn it runs.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};
use sqlx::sqlite::SqliteConnection;
use sqlx::{Connection, SqlitePool};

use super::{
    off_runtime, own, process, spawned, sqlite, AccountListing, ExternalState, ExternalWhere,
    LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "hermes-agent";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Hermes Agent";

/// The files that make a folder under `profiles/` a profile of Hermes's,
/// as Hermes tells them (`_PROFILE_IDENTITY_MARKERS`).
const PROFILE_MARKERS: [&str; 6] = [
    "config.yaml",
    ".env",
    "SOUL.md",
    "profile.yaml",
    "auth.json",
    "state.db",
];

/// What is open under the System account, the one listing: a `hermes` the
/// user runs keeps its registry in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let sessions = match open_sessions(hermes_root()).await {
        Ok(sessions) => own::leave_out(pool, sessions, since).await,
        Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Hermes Agent's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Hermes's root home, the one its profiles are under: `$HERMES_HOME`, or
/// the folder above `profiles` when that names a profile's home; else
/// `~/.hermes`, and `%LOCALAPPDATA%\hermes` on Windows, each with
/// `$HERMES_DATA_DIR_SUFFIX` after it.
fn hermes_root() -> PathBuf {
    if let Some(home) = std::env::var("HERMES_HOME")
        .ok()
        .map(|home| home.trim().to_string())
        .filter(|home| !home.is_empty())
    {
        let home = expand_home(&home);
        let profiles = home.parent();
        if profiles.and_then(Path::file_name) == Some("profiles".as_ref()) {
            if let Some(root) = profiles.and_then(Path::parent) {
                return root.to_path_buf();
            }
        }
        return home;
    }
    let suffix = std::env::var("HERMES_DATA_DIR_SUFFIX").unwrap_or_default();
    if cfg!(windows) {
        let base = std::env::var("LOCALAPPDATA")
            .ok()
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| fleetify_core::user_home().join("AppData").join("Local"));
        base.join(format!("hermes{suffix}"))
    } else {
        fleetify_core::user_home().join(format!(".hermes{suffix}"))
    }
}

/// `path` with a leading `~` read as the home folder, as Hermes reads it.
fn expand_home(path: &str) -> PathBuf {
    if path == "~" {
        return fleetify_core::user_home();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => fleetify_core::user_home().join(rest),
        None => PathBuf::from(path),
    }
}

/// One entry of a registry whose process holds its session now.
struct Lease {
    /// The session, or, for a gateway's turn, its routing key.
    session_id: String,
    surface: String,
    pid: i64,
}

impl Lease {
    /// Whether the gateway holds it, for a turn it runs.
    fn of_gateway(&self) -> bool {
        self.surface.starts_with("gateway:")
    }
}

/// The sessions open in Hermes's homes under `root`. Nothing when Hermes
/// has no registry there. An error when a registry can't be read, or isn't
/// one this version of Hermes writes (Hermes refuses to go on with such a
/// registry too), or a turn the gateway runs can't be tied to its session:
/// what is open is unknown then.
async fn open_sessions(root: PathBuf) -> Result<Vec<LiveSession>, String> {
    let held = off_runtime(move || held_leases(&root)).await??;
    let mut open = Vec::new();
    for (home, leases) in held {
        let gateway = leases.iter().any(Lease::of_gateway);
        let described = match described(&home.join("state.db"), &leases).await {
            Ok(described) => described,
            // A gateway's entry names its turn's routing key: which session
            // that is, one with a row maybe, only state.db says.
            Err(why) if gateway => {
                return Err(format!(
                    "could not read whose turns Hermes's gateway runs: {why}"
                ));
            }
            // A terminal's entry names its session: open whatever state.db
            // says of it, it is listed without a folder, and gets no row.
            Err(why) => {
                tracing::debug!(
                    "could not read Hermes's sessions, so no row is made for what is open: {why}"
                );
                HashMap::new()
            }
        };
        for lease in leases {
            let session = described.get(&(lease.of_gateway(), lease.session_id.clone()));
            if lease.of_gateway() && session.is_none() {
                return Err(
                    "a turn Hermes's gateway runs is of a session its state.db doesn't name"
                        .to_string(),
                );
            }
            open.push(live_session(lease, session));
        }
    }
    Ok(open)
}

/// The entries whose processes hold their sessions now, home by home: the
/// root's, and each live profile's ([`homes`]). Only the homes with such an
/// entry are in it.
fn held_leases(root: &Path) -> Result<Vec<(PathBuf, Vec<Lease>)>, String> {
    let mut held = Vec::new();
    for home in homes(root)? {
        let leases = leases(&home)?;
        if !leases.is_empty() {
            held.push((home, leases));
        }
    }
    Ok(held)
}

/// The homes whose registries Hermes sweeps: `root`, and each profile under
/// it that Hermes counts as one (`named_profile_is_live`): a folder with a
/// file that marks a profile, and no tombstone in `profiles/.deleted/`. An
/// error when the profiles can't be looked through, or one can't be told a
/// profile or not: a folder that can't be looked into may hold sessions
/// that are open.
fn homes(root: &Path) -> Result<Vec<PathBuf>, String> {
    let unreadable = |e: std::io::Error| format!("could not read Hermes's profiles: {e}");
    let mut homes = vec![root.to_path_buf()];
    let profiles = root.join("profiles");
    let entries = match std::fs::read_dir(&profiles) {
        Ok(entries) => entries,
        Err(e) if is_absence(&e) => return Ok(homes),
        Err(e) => return Err(unreadable(e)),
    };
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let home = entry.path();
        if !is_folder(&home).map_err(unreadable)? {
            continue;
        }
        let mut marked = false;
        for marker in PROFILE_MARKERS {
            if is_marker(&home.join(marker)).map_err(unreadable)? {
                marked = true;
                break;
            }
        }
        if marked && !is_there(&profiles.join(".deleted").join(&name)).map_err(unreadable)? {
            homes.push(home);
        }
    }
    Ok(homes)
}

/// Whether `path` is a folder, a link to one included. Not when nothing is
/// there. An error when that can't be told.
fn is_folder(path: &Path) -> std::io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(e) if is_absence(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `path` marks a profile, as Hermes counts one: a file, or a link
/// to anything. Not when nothing is there. An error when that can't be
/// told.
fn is_marker(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file() || meta.file_type().is_symlink()),
        Err(e) if is_absence(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether something is at `path`, following a link. An error when that
/// can't be told.
fn is_there(path: &Path) -> std::io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if is_absence(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `e` says nothing is at a path: no such entry, or a file where a
/// folder on the way to it should be.
fn is_absence(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The entries of `home`'s registry whose processes hold their sessions
/// now. None when there is no registry. An error when it can't be read, or
/// isn't the registry this version of Hermes writes, as Hermes's own strict
/// read has it: an entry without a lease, a session or a process, two that
/// share a lease, a field of another type.
fn leases(home: &Path) -> Result<Vec<Lease>, String> {
    let path = home.join("runtime").join("active_sessions.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("could not read Hermes's active sessions: {e}")),
    };
    let unread = || "Hermes's active sessions aren't a registry this version reads".to_string();
    // Hermes reads the file as `utf-8-sig`: a byte-order mark may lead.
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let registry: Value = serde_json::from_slice(text).map_err(|_| unread())?;
    let entries = match &registry {
        Value::Object(registry) => registry.get("entries"),
        bare => Some(bare),
    };
    let Some(Value::Array(entries)) = entries else {
        return Err(unread());
    };
    let mut leases_seen = HashSet::new();
    let mut held = Vec::new();
    for entry in entries {
        let entry = entry.as_object().ok_or_else(unread)?;
        held.extend(lease(entry, &mut leases_seen).ok_or_else(unread)?);
    }
    Ok(held)
}

/// One registry entry, when its process holds its session now. The outer
/// `None` when the entry isn't one this version of Hermes writes. The lease
/// id, which keys Hermes's session-attach checks, is only compared with the
/// others in `leases_seen`, never kept past the read.
fn lease(entry: &Map<String, Value>, leases_seen: &mut HashSet<String>) -> Option<Option<Lease>> {
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
    };
    if !leases_seen.insert(text("lease_id")?.to_string()) {
        return None;
    }
    let session_id = text("session_id")?.to_string();
    let pid = registry_pid(entry.get("pid")?).filter(|&pid| pid > 0)?;
    let surface = match entry.get("surface") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(surface)) => surface.clone(),
        Some(_) => return None,
    };
    if !matches!(
        entry.get("track_liveness"),
        None | Some(Value::Null | Value::Bool(_))
    ) || !matches!(
        entry.get("metadata"),
        None | Some(Value::Null | Value::Object(_))
    ) {
        return None;
    }
    let process_start = match entry.get("process_start_time") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.is_empty() => None,
        Some(value) => Some(seconds(value)?),
    };
    // When its process started, else when it took the session: an entry
    // that says neither can't be told from one whose pid went to another
    // process since.
    let at = process_start.or_else(|| entry.get("started_at").and_then(seconds))?;
    Some(process::started_by(pid, at).then_some(Lease {
        session_id,
        surface,
        pid,
    }))
}

/// A registry's pid, as Hermes reads it: a whole number, or text that is
/// one. `None` for anything else.
fn registry_pid(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// A moment as Hermes writes it: seconds from the Unix epoch, as a number
/// or as text. `None` for anything else, and for a number that is negative,
/// not finite, or past what the system holds as a moment.
fn seconds(value: &Value) -> Option<SystemTime> {
    let seconds = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    SystemTime::UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(seconds).ok()?)
}

/// What a home's `state.db` says of a session.
struct Described {
    /// Its id. A gateway's entry names its routing key instead.
    id: String,
    cwd: Option<String>,
    /// The title Hermes generated, or the user set.
    title: Option<String>,
    /// The client that made it: `cli`, `tui`, `acp`, a messaging platform.
    origin: Option<String>,
}

/// The columns of `sessions` read, beside its `id`. A read-only open skips
/// Hermes's own migrations, so an older `state.db` may lack some: it is
/// read without them.
const COLUMNS: [&str; 5] = ["cwd", "title", "title_source", "created_source", "source"];

/// A row of `sessions`, with [`COLUMNS`] in their order.
type Row = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// What `state.db` at `db` says of the sessions `leases` name, read through
/// a read-only connection, each by how its entry names it (whether a
/// gateway holds it, and its id or routing key). Empty when there is no
/// such file, or no table this reads. An error when it can't be opened or
/// read in time.
async fn described(
    db: &Path,
    leases: &[Lease],
) -> Result<HashMap<(bool, String), Described>, String> {
    let Some(mut conn) = sqlite::open_read_only(db).await? else {
        return Ok(HashMap::new());
    };
    let read = tokio::time::timeout(sqlite::READ_TIMEOUT, describe_all(&mut conn, leases)).await;
    let _ = conn.close().await;
    read.map_err(|_| "reading them took too long".to_string())?
}

/// [`described`] on an open connection.
async fn describe_all(
    conn: &mut SqliteConnection,
    leases: &[Lease],
) -> Result<HashMap<(bool, String), Described>, String> {
    let unreadable = |e: sqlx::Error| format!("could not read them: {e}");
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('sessions')")
        .fetch_all(&mut *conn)
        .await
        .map_err(unreadable)?;
    let has = |column: &str| columns.iter().any(|name| name == column);
    if !has("id") {
        return Ok(HashMap::new());
    }
    let picked: Vec<String> = COLUMNS
        .iter()
        .map(|column| {
            if has(column) {
                (*column).to_string()
            } else {
                format!("NULL AS {column}")
            }
        })
        .collect();
    let select = format!("SELECT id, {} FROM sessions", picked.join(", "));
    // The routing key's newest session, as Hermes picks it.
    let by_key = has("session_key").then(|| {
        let newest = if has("started_at") {
            " ORDER BY started_at DESC"
        } else {
            ""
        };
        format!("{select} WHERE session_key = ?{newest} LIMIT 1")
    });
    let by_id = format!("{select} WHERE id = ? LIMIT 1");
    let mut described = HashMap::new();
    for lease in leases {
        let sql = if lease.of_gateway() {
            match &by_key {
                Some(sql) => sql,
                None => continue,
            }
        } else {
            &by_id
        };
        let row: Option<Row> = sqlx::query_as(sql)
            .bind(&lease.session_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(unreadable)?;
        let Some((id, cwd, title, title_source, created_source, source)) = row else {
            continue;
        };
        let text = |value: Option<String>| {
            value
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        let title = matches!(title_source.as_deref(), Some("llm" | "user"))
            .then(|| text(title))
            .flatten();
        described.insert(
            (lease.of_gateway(), lease.session_id.clone()),
            Described {
                id,
                cwd: text(cwd),
                title,
                origin: text(created_source).or_else(|| text(source)),
            },
        );
    }
    Ok(described)
}

/// `lease` as the listing has it, with what `state.db` says of its session.
///
/// A row may be made of it when a terminal holds it (its surface, or for a
/// gateway's turn the client that made the session: `cli` or `tui`), it is
/// a session of such a client, and it gives a folder. Without that it is
/// open all the same: a row it has already stays open.
fn live_session(lease: Lease, session: Option<&Described>) -> LiveSession {
    let gateway = lease.of_gateway();
    let origin = session.and_then(|session| session.origin.as_deref());
    let made_in_terminal = matches!(origin, Some("cli" | "tui"));
    let terminal = match lease.surface.as_str() {
        "cli" | "tui" => true,
        _ => gateway && made_in_terminal,
    };
    let cwd = session
        .and_then(|session| session.cwd.clone())
        .unwrap_or_default();
    LiveSession {
        tool: TOOL,
        upstream_id: match session {
            Some(session) if gateway => session.id.clone(),
            _ => lease.session_id,
        },
        surfaceable: terminal && made_in_terminal && !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state: if gateway {
            ExternalState::Working
        } else {
            ExternalState::Idle
        },
        pid: Some(lease.pid),
        short_id: None,
        name: session.and_then(|session| session.title.clone()),
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: terminal,
    }
}
