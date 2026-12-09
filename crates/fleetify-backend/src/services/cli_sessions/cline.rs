//! The Cline adapter: which Cline CLI sessions are open.
//!
//! Cline records every session it runs in its database,
//! `~/.cline/data/db/sessions.db` (`$CLINE_DIR`, `$CLINE_DATA_DIR` and
//! `$CLINE_DB_DATA_DIR` move it where they are set), with the process that
//! runs it, when it started and its status (cline-cli 3.0.76's
//! `sqlite-db.ts` and `local-runtime-host.ts`): `running` while a turn
//! runs, `pending` while it waits on the user's approval of a tool, `idle`
//! between turns, and `completed`, `failed` or `cancelled` once it ended.
//! The database is opened read-only, and only the columns named here are
//! read: never the prompt it keeps. `cline` is never run here.
//!
//! A session that hasn't ended counts while its process runs and started
//! no later than the session did ([`process::started_by`]): a process that
//! crashed leaves its row as it was. A session the terminal UI runs in its
//! own process is found so, at work or at rest.
//!
//! The terminal UI may run its sessions in Cline's hub instead: a process
//! of its own, started once and left running, that keeps every session it
//! ran loaded, and registers itself in
//! `~/.cline/data/locks/hub/production.json`. Which of those sessions a
//! terminal still shows only the hub knows, and it tells only a client that
//! presents the token in that file, in answers that carry the sessions'
//! prompts. So the hub isn't asked: a session it runs counts while it is at
//! work (`running`, `pending`), and one at rest there isn't listed, as an
//! OpenCode session at rest isn't. Nor is a session resumed in another
//! process than the one that first ran it: its row keeps that one's pid.
//!
//! cline's title is the first line of the first prompt unless one was set,
//! and nothing tells the two apart, so none is read: a row is named after
//! its folder.
//!
//! Fleetify's own runs (`cline --acp`, in local mode) are left out by their
//! process, which Fleetify registers while it runs, or by the process it
//! started that one from (npm's `.cmd` launcher on Windows), and by the id
//! their row keeps. A session an editor runs over ACP (an id that ends in
//! `_cli`, which the terminal UI's don't) is open all the same, and gets no
//! row.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use sqlx::{Connection, SqlitePool};

use super::{
    off_runtime, own, process, spawned, sqlite, AccountListing, ExternalState, ExternalWhere,
    LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "cline-cli";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "Cline";

/// How many generations up from a session's process a run of Fleetify's is
/// looked for (`own::leave_out_lineage`): on Windows, Fleetify starts npm's
/// `.cmd` launcher, which starts cline as its child.
const OWN_GENERATIONS: usize = 1;

/// What is open under the System account, the one listing: a `cline` the
/// user runs keeps its sessions in the home folder. An account added in
/// Fleetify is a home of Fleetify's own, which only Fleetify's runs use. A
/// listing that fails says why, at debug level: the poller says it louder
/// when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let sessions = match open_sessions(paths()).await {
        Ok(sessions) => own::leave_out_lineage(pool, sessions, since, OWN_GENERATIONS).await,
        Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of Cline's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// Where cline keeps what this reads.
struct Paths {
    /// Its sessions database.
    db: PathBuf,
    /// Where its hub registers itself.
    hub: PathBuf,
}

/// Where cline keeps its sessions and registers its hub, as it resolves
/// them on every system: `$CLINE_DIR` stands for `~/.cline`,
/// `$CLINE_DATA_DIR` for its `data` folder, `$CLINE_DB_DATA_DIR` for the
/// database's folder, and `$CLINE_HUB_DISCOVERY_PATH` for the hub's file.
fn paths() -> Paths {
    let env = |key: &str| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let cline_dir = env("CLINE_DIR").unwrap_or_else(|| fleetify_core::user_home().join(".cline"));
    let data = env("CLINE_DATA_DIR").unwrap_or_else(|| cline_dir.join("data"));
    Paths {
        db: env("CLINE_DB_DATA_DIR")
            .unwrap_or_else(|| data.join("db"))
            .join("sessions.db"),
        hub: env("CLINE_HUB_DISCOVERY_PATH")
            .unwrap_or_else(|| data.join("locks").join("hub").join("production.json")),
    }
}

/// A session the database has as not ended.
struct Row {
    id: String,
    pid: i64,
    started_at: String,
    status: String,
    cwd: String,
}

/// The sessions open per cline's database and hub registration. Nothing
/// when cline has no database. An error when it, or the hub's registration,
/// can't be read, or a session can't be told open or closed: what is open
/// is unknown then.
async fn open_sessions(paths: Paths) -> Result<Vec<LiveSession>, String> {
    let rows = unended(&paths.db).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let hub = paths.hub;
    off_runtime(move || {
        let hubs = live_hubs(&hub)?;
        let mut open = Vec::new();
        for row in rows {
            open.extend(live_session(row, &hubs)?);
        }
        Ok(open)
    })
    .await?
}

/// The sessions cline's database at `db` has as not ended, without the ones
/// a session spawned for its team. Empty when there is no database. An
/// error when it can't be read in time, or isn't the table this version of
/// cline writes.
async fn unended(db: &Path) -> Result<Vec<Row>, String> {
    let unreadable = |why: String| format!("could not read Cline's sessions: {why}");
    let Some(mut conn) = sqlite::open_read_only(db).await.map_err(unreadable)? else {
        return Ok(Vec::new());
    };
    let query = sqlx::query_as::<_, (String, i64, String, String, String, i64)>(
        "SELECT session_id, pid, started_at, status, cwd, is_subagent FROM sessions \
         WHERE status IN ('idle', 'running', 'pending')",
    );
    let rows = tokio::time::timeout(sqlite::READ_TIMEOUT, query.fetch_all(&mut conn)).await;
    let _ = conn.close().await;
    let rows = rows
        .map_err(|_| unreadable("it took too long".to_string()))?
        .map_err(|e| unreadable(e.to_string()))?;
    Ok(rows
        .into_iter()
        .filter(|(id, .., subagent)| !id.is_empty() && *subagent == 0)
        .map(|(id, pid, started_at, status, cwd, _)| Row {
            id,
            pid,
            started_at,
            status,
            cwd,
        })
        .collect())
}

/// The hub's registration, as far as this reads it. The token it holds is
/// never read into it.
#[derive(Deserialize)]
struct HubRegistration {
    #[serde(default)]
    pid: Option<i64>,
    #[serde(rename = "startedAt")]
    started_at: String,
}

/// The processes of the hubs that run: the one registered at `registration`,
/// and one an update set aside beside it (`.superseded`), which goes on
/// serving. Each counts while its process runs and started no later than
/// it registered. An error when a registration is there and can't be read,
/// or isn't one this version of cline writes: which sessions a hub runs is
/// unknown then.
fn live_hubs(registration: &Path) -> Result<HashSet<i64>, String> {
    let mut set_aside = registration.as_os_str().to_owned();
    set_aside.push(".superseded");
    let mut hubs = HashSet::new();
    for path in [registration.to_path_buf(), PathBuf::from(set_aside)] {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("could not read Cline's hub registration: {e}")),
        };
        let registered: HubRegistration = serde_json::from_slice(&bytes)
            .map_err(|_| "Cline's hub registration isn't one this version reads".to_string())?;
        let Some(at) = moment(&registered.started_at) else {
            return Err("Cline's hub registration isn't one this version reads".to_string());
        };
        if let Some(pid) = registered.pid.filter(|&pid| process::started_by(pid, at)) {
            hubs.insert(pid);
        }
    }
    Ok(hubs)
}

/// A moment as cline writes it: RFC 3339 text (`toISOString`).
fn moment(text: &str) -> Option<SystemTime> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(SystemTime::from)
}

/// `row` as the listing has it, when its session is open: its process runs
/// as the one that started it, and, in a hub, it is at work. An error when
/// that can't be told: its start isn't a moment this reads, and a process
/// with its pid runs.
///
/// A row may be made of it when the terminal UI runs it and it gives a
/// folder.
fn live_session(row: Row, hubs: &HashSet<i64>) -> Result<Option<LiveSession>, String> {
    let Some(started) = moment(&row.started_at) else {
        if process::runs(row.pid) {
            return Err("a Cline session's start isn't one this version reads".to_string());
        }
        return Ok(None);
    };
    if !process::started_by(row.pid, started) {
        return Ok(None);
    }
    let state = match row.status.as_str() {
        "running" => ExternalState::Working,
        "pending" => ExternalState::NeedsYou,
        _ => ExternalState::Idle,
    };
    // At rest in a hub: whether a terminal still shows it is the hub's to
    // know.
    if hubs.contains(&row.pid) && state == ExternalState::Idle {
        return Ok(None);
    }
    let terminal = !row.id.ends_with("_cli");
    Ok(Some(LiveSession {
        tool: TOOL,
        surfaceable: terminal && !row.cwd.is_empty(),
        cwd: row.cwd,
        where_: ExternalWhere::Terminal,
        state,
        pid: Some(row.pid),
        short_id: None,
        name: None,
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: terminal,
        upstream_id: row.id,
    }))
}
