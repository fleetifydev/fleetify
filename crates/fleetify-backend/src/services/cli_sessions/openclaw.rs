//! The OpenClaw adapter: which OpenClaw sessions its gateway runs a turn
//! for right now.
//!
//! Every OpenClaw surface (its terminal UI, the web UI, the apps, the
//! messaging channels, `openclaw acp`) runs its sessions inside the gateway,
//! and only the gateway knows which of them a client has in front of it. It
//! tells that to a client that presents its token, which Fleetify doesn't
//! read. So this goes by what OpenClaw keeps on disk (openclaw 2026.12.5),
//! under its state folder, `~/.openclaw` (`$OPENCLAW_STATE_DIR`, or
//! `~/.openclaw-<profile>` for `$OPENCLAW_PROFILE`, where set):
//!
//! - Whether the gateway runs: the lock its process holds on the state,
//!   `tmp/openclaw-<uid>/state.<hash>.lock` in the state folder
//!   (`%USERPROFILE%\AppData\Local\OpenClaw\locks\openclaw-state-owners\` on
//!   Windows), which names its process, when it took the lock, and whose
//!   time it renews every 15 s (`gateway-lock-payload.ts`). It counts while
//!   that process runs and started no later than it took the lock
//!   ([`process::started_by`]), and the lock was renewed in the last 90 s.
//! - Which sessions it runs a turn for: each agent's database,
//!   `agents/<agent>/agent/openclaw-agent.sqlite`, opened read-only and only
//!   while the gateway runs, where a session whose entry names a run and no
//!   status has one at work (`session-restart-resume-discovery.ts`). Only
//!   the fields named here are read from an entry, which also keeps message
//!   text. An entry that isn't a JSON object can't say whether its run
//!   ended: what runs is unknown then.
//! - Which of those waits on the user: an approval that is pending for it,
//!   in the state's own database (`operator_approvals`).
//!
//! So a session counts while a turn of it runs, working or waiting; one at
//! rest in the terminal UI isn't listed, as an OpenCode session at rest
//! isn't. While a process other than the gateway holds the state (a local
//! `openclaw chat`), or the gateway is still starting, what runs is unknown.
//!
//! A session an operator made (the terminal UI, the web UI, an app) counts
//! as a terminal's: OpenClaw records no more of which one it was. One a
//! channel, a schedule or another session made is open all the same, and
//! gets no row. The title is the label the user gave it.
//!
//! Fleetify's own runs (`openclaw acp`) are sessions the ACP bridge keys by
//! the id it gives Fleetify (`acp-bridge:<id>`): open all the same, and
//! never given a row, and that id, which their row keeps, leaves them out.
//! The gateway serves every client, so its process tells nothing of whose
//! turn it runs.

use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use sqlx::sqlite::SqliteConnection;
use sqlx::{Connection, SqlitePool};

use super::{
    off_runtime, own, process, spawned, sqlite, AccountListing, ExternalState, ExternalWhere,
    LiveSession,
};
use crate::models::account::SYSTEM_ACCOUNT_ID;

/// The provider, as in `sessions.tool`.
pub(super) const TOOL: &str = "openclaw";

/// The provider's name, as Settings shows it.
pub(super) const LABEL: &str = "OpenClaw";

/// How long a lock may go without its holder renewing it before OpenClaw
/// counts it stale (`GATEWAY_OWNER_HEARTBEAT_STALE_MS`).
const HEARTBEAT_STALE: Duration = Duration::from_secs(90);

/// What the ACP bridge keys a session it made by, before the id it gave
/// the client: `agent:<agent>:acp-bridge:<id>`.
const ACP_BRIDGE: &str = ":acp-bridge:";

/// What is open under the System account, the one listing: the gateway of
/// the user's own OpenClaw keeps its state in the home folder. An account
/// added in Fleetify is a home of Fleetify's own, which only Fleetify's runs
/// use. A listing that fails says why, at debug level: the poller says it
/// louder when it starts to fail.
pub async fn list_live(pool: &SqlitePool) -> Vec<AccountListing> {
    let since = spawned::since_now();
    let sessions = match at_work(state_dir()).await {
        Ok(sessions) => own::leave_out(pool, sessions, since).await,
        Err(why) => Err(why),
    };
    if let Err(why) = &sessions {
        tracing::debug!("a listing of OpenClaw's sessions failed: {why}");
    }
    vec![AccountListing {
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        sessions,
    }]
}

/// OpenClaw's state folder, as it resolves it on every system:
/// `$OPENCLAW_STATE_DIR`, else `.openclaw-<profile>` for a profile
/// `$OPENCLAW_PROFILE` names (`default` names none), else `.openclaw`, in
/// `$OPENCLAW_HOME` or the home folder.
fn state_dir() -> PathBuf {
    let env = |key: &str| {
        std::env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    if let Some(dir) = env("OPENCLAW_STATE_DIR") {
        return expand_home(&dir);
    }
    let home = env("OPENCLAW_HOME")
        .map(|home| expand_home(&home))
        .unwrap_or_else(fleetify_core::user_home);
    match env("OPENCLAW_PROFILE").filter(|profile| is_profile(profile)) {
        Some(profile) => home.join(format!(".openclaw-{profile}")),
        None => home.join(".openclaw"),
    }
}

/// Whether `name` is a profile OpenClaw keeps a state folder of its own
/// for: a name it accepts, other than `default`.
fn is_profile(name: &str) -> bool {
    let mut chars = name.chars();
    !name.eq_ignore_ascii_case("default")
        && name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `path` with a leading `~` read as the home folder.
fn expand_home(path: &str) -> PathBuf {
    if path == "~" {
        return fleetify_core::user_home();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => fleetify_core::user_home().join(rest),
        None => PathBuf::from(path),
    }
}

/// Who holds OpenClaw's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Its gateway, which runs, as this process.
    Gateway(i64),
    /// Nothing that runs a session: no process, one that ended, or a
    /// maintenance run.
    NoGateway,
}

/// The sessions OpenClaw's gateway runs a turn for, in the state folder
/// `state`. Nothing while no gateway runs. An error when what holds the
/// state, what the gateway runs, or which of that waits on the user, can't
/// be read or told: what is open is unknown then.
async fn at_work(state: PathBuf) -> Result<Vec<LiveSession>, String> {
    let dir = state.clone();
    let Owner::Gateway(pid) = off_runtime(move || owner(&dir)).await?? else {
        return Ok(Vec::new());
    };
    let dir = state.clone();
    let databases = off_runtime(move || agent_databases(&dir)).await??;
    let mut running = Vec::new();
    for db in databases {
        running.extend(running_in(&db).await?);
    }
    if running.is_empty() {
        return Ok(Vec::new());
    }
    // Read as none, an approval that can't be read would show a session
    // that waits on the user as working.
    let waiting = waiting(&state.join("state").join("openclaw.sqlite"))
        .await
        .map_err(|why| format!("could not tell which OpenClaw sessions wait on the user: {why}"))?;
    Ok(running
        .into_iter()
        .map(|session| {
            let waits = waiting.contains(&session.key);
            live_session(session, pid, waits)
        })
        .collect())
}

/// The folder OpenClaw keeps the locks on `state` in: in the state folder,
/// per user, or on Windows one folder for every state folder.
fn lock_dir(state: &Path) -> PathBuf {
    if cfg!(windows) {
        return fleetify_core::user_home()
            .join("AppData")
            .join("Local")
            .join("OpenClaw")
            .join("locks")
            .join("openclaw-state-owners");
    }
    state.join("tmp").join(format!("openclaw-{}", user_id()))
}

/// The user this process runs as, as OpenClaw names its lock folder.
#[cfg(unix)]
fn user_id() -> u32 {
    // SAFETY: `getuid` takes nothing and can't fail.
    unsafe { libc::getuid() }
}

/// Windows names no user in the lock folder ([`lock_dir`]).
#[cfg(not(unix))]
fn user_id() -> u32 {
    0
}

/// A lock on OpenClaw's state, as far as this reads it.
#[derive(Deserialize)]
struct Lock {
    pid: i64,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default, rename = "stateDir")]
    state_dir: Option<String>,
    #[serde(default, rename = "startupPhase")]
    startup_phase: Option<String>,
}

/// What holds the state folder `state`, going by the locks on it
/// (`state.<hash>.lock` in [`lock_dir`]). An error when a lock on it can't
/// be read, or isn't one this version of OpenClaw writes, or when it was
/// last renewed can't be told, or a process holds it that runs no gateway
/// this can read (a local `openclaw chat`), or the gateway is still
/// starting.
fn owner(state: &Path) -> Result<Owner, String> {
    let unreadable = |e: std::io::Error| format!("could not read OpenClaw's state locks: {e}");
    let entries = match std::fs::read_dir(lock_dir(state)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Owner::NoGateway),
        Err(e) => return Err(unreadable(e)),
    };
    let ours = fleetify_core::canonicalize_or_keep(state);
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        let name = entry.file_name();
        let is_owner_lock = name
            .to_str()
            .is_some_and(|name| name.starts_with("state.") && name.ends_with(".lock"));
        if !is_owner_lock {
            continue;
        }
        let (bytes, renewed) = match read_lock(&entry.path()) {
            Ok(Some(read)) => read,
            // Let go since the folder was read.
            Ok(None) => continue,
            Err(e) => return Err(unreadable(e)),
        };
        let unread = || "an OpenClaw state lock isn't one this version reads".to_string();
        let lock: Lock = serde_json::from_slice(&bytes).map_err(|_| unread())?;
        // On Windows the folder holds every state folder's locks.
        let whose = lock
            .state_dir
            .as_deref()
            .map(|dir| fleetify_core::canonicalize_or_keep(Path::new(dir)));
        if whose.is_some_and(|whose| !same_folder(&whose, &ours)) {
            continue;
        }
        let taken = chrono::DateTime::parse_from_rfc3339(&lock.created_at)
            .map(SystemTime::from)
            .map_err(|_| unread())?;
        // A lock on this state whose renewal can't be told isn't a stale
        // one: whether a gateway runs is unknown then.
        let renewed = renewed.map_err(|e| {
            format!("could not tell when OpenClaw's state lock was last renewed: {e}")
        })?;
        // A time ahead of this clock's counts as renewed now.
        let renewed_lately = SystemTime::now()
            .duration_since(renewed)
            .unwrap_or_default()
            < HEARTBEAT_STALE;
        if !renewed_lately || !process::started_by(lock.pid, taken) {
            continue;
        }
        return match lock.role.as_deref() {
            None | Some("gateway") if lock.startup_phase.is_some() => {
                Err("OpenClaw's gateway is still starting".to_string())
            }
            None | Some("gateway") => Ok(Owner::Gateway(lock.pid)),
            Some("sqlite-maintenance" | "skill-workshop-apply") => Ok(Owner::NoGateway),
            Some(_) => Err("a process other than OpenClaw's gateway holds its state, \
                 and what it runs can't be read"
                .to_string()),
        };
    }
    Ok(Owner::NoGateway)
}

/// The lock at `path`, and when its holder last renewed it, both read
/// through one handle, so the time goes with the payload read. `None` when
/// the lock is gone. An error when it can't be read. The time stays a
/// result of its own: it counts only for a lock on this state folder.
fn read_lock(path: &Path) -> std::io::Result<Option<(Vec<u8>, std::io::Result<SystemTime>)>> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let renewed = file.metadata().and_then(|meta| meta.modified());
    Ok(Some((bytes, renewed)))
}

/// Whether `a` and `b` are one folder, both as the disk resolves them. On
/// Windows, whose paths ignore case, case doesn't count.
fn same_folder(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// Each agent's database under `state`: `agents/<agent>/agent/openclaw-agent.sqlite`.
/// None before OpenClaw has an agent. An error when the agents can't be
/// looked through. An agent kept in a folder of its own (`agentDir` in
/// OpenClaw's settings) isn't found.
fn agent_databases(state: &Path) -> Result<Vec<PathBuf>, String> {
    let unreadable = |e: std::io::Error| format!("could not read OpenClaw's agents: {e}");
    let entries = match std::fs::read_dir(state.join("agents")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let mut databases = Vec::new();
    for entry in entries {
        let entry = entry.map_err(unreadable)?;
        if entry.file_type().map_err(unreadable)?.is_dir() {
            databases.push(entry.path().join("agent").join("openclaw-agent.sqlite"));
        }
    }
    Ok(databases)
}

/// A session the gateway runs a turn for, as its agent's database has it.
struct Running {
    key: String,
    label: Option<String>,
    created_via: Option<String>,
    cwd: Option<String>,
}

/// The sessions of the agent database at `db` that have a run at work: an
/// entry that names a run and no status, as the gateway's own check after a
/// restart has it. Only the fields named are taken from an entry. Empty
/// when there is no such file. An error when it can't be read in time, or
/// isn't the table this version of OpenClaw writes, or the entry of a
/// session that isn't archived isn't a JSON object: whether that session's
/// run ended is unknown then.
async fn running_in(db: &Path) -> Result<Vec<Running>, String> {
    let unreadable = |why: String| format!("could not read an OpenClaw agent's sessions: {why}");
    let Some(mut conn) = sqlite::open_read_only(db).await.map_err(unreadable)? else {
        return Ok(Vec::new());
    };
    let object =
        "CASE WHEN json_valid(entry_json) THEN json_type(entry_json) = 'object' ELSE 0 END";
    let field = |path: &str| {
        format!("CASE WHEN json_valid(entry_json) THEN json_extract(entry_json, '$.{path}') END")
    };
    // The sessions at work, and any whose entry this can't read, in one
    // statement: one snapshot.
    let sql = format!(
        "SELECT session_key, label, created_via, {cwd}, {workspace}, {object} FROM session_nodes \
         WHERE archived_at IS NULL \
         AND (NOT ({object}) OR ({run} IS NOT NULL AND {status} IS NULL))",
        cwd = field("spawnedCwd"),
        workspace = field("spawnedWorkspaceDir"),
        run = field("lifecycleRunId"),
        status = field("status"),
    );
    type Row = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    );
    let read = tokio::time::timeout(
        sqlite::READ_TIMEOUT,
        sqlx::query_as::<_, Row>(&sql).fetch_all(&mut conn),
    )
    .await;
    let _ = conn.close().await;
    let rows = read
        .map_err(|_| unreadable("it took too long".to_string()))?
        .map_err(|e| unreadable(e.to_string()))?;
    if rows.iter().any(|(.., object)| *object == 0) {
        return Err(unreadable(
            "a session's entry isn't one this version reads".to_string(),
        ));
    }
    let text = |value: Option<String>| {
        value
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    Ok(rows
        .into_iter()
        .filter(|(key, ..)| !key.is_empty())
        .map(|(key, label, created_via, cwd, workspace, _)| Running {
            key,
            label: text(label),
            created_via: text(created_via),
            cwd: text(cwd).or_else(|| text(workspace)),
        })
        .collect())
}

/// The sessions an approval waits for, in OpenClaw's state database at
/// `db`: those a pending approval names. Only that is read of it. None
/// when there is no such file. An error when it can't be read.
async fn waiting(db: &Path) -> Result<HashSet<String>, String> {
    let Some(mut conn) = sqlite::open_read_only(db).await? else {
        return Ok(HashSet::new());
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let read = tokio::time::timeout(sqlite::READ_TIMEOUT, waiting_on(&mut conn, now)).await;
    let _ = conn.close().await;
    read.map_err(|_| "reading them took too long".to_string())?
}

/// [`waiting`] on an open connection, as of `now` (ms from the epoch).
async fn waiting_on(conn: &mut SqliteConnection, now: i64) -> Result<HashSet<String>, String> {
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT source_session_key FROM operator_approvals \
         WHERE status = 'pending' AND source_session_key IS NOT NULL AND expires_at_ms > ?",
    )
    .bind(now)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("could not read them: {e}"))?;
    Ok(keys.into_iter().collect())
}

/// `session`, run by the gateway's process `pid`, as the listing has it.
///
/// A session the ACP bridge made goes by the id it gave its client. A row
/// may be made of one an operator made that gives a folder.
fn live_session(session: Running, pid: i64, waits: bool) -> LiveSession {
    let bridged = session
        .key
        .split_once(ACP_BRIDGE)
        .map(|(_, id)| id.to_string())
        .filter(|id| !id.is_empty());
    let terminal = bridged.is_none() && session.created_via.as_deref() == Some("operator");
    let cwd = session.cwd.unwrap_or_default();
    LiveSession {
        tool: TOOL,
        upstream_id: bridged.unwrap_or(session.key),
        surfaceable: terminal && !cwd.is_empty(),
        cwd,
        where_: ExternalWhere::Terminal,
        state: if waits {
            ExternalState::NeedsYou
        } else {
            ExternalState::Working
        },
        pid: Some(pid),
        short_id: None,
        name: session.label,
        account_id: Some(SYSTEM_ACCOUNT_ID.to_string()),
        transcript: None,
        known_kind: terminal,
    }
}
