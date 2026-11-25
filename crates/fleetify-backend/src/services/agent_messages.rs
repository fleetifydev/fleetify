//! Messages one agent sends another: the `list_agents` and `send_message`
//! tools of the fleet dispatch MCP (`crates/dispatch-mcp`).
//!
//! A message isn't a task. It reaches the other session as a send of the
//! app's own, which the session runtime queues behind the turn in flight, so
//! the agent reads it in a turn of its own and answers with `send_message`
//! when it needs to. Nothing comes back by itself: no report, no result card.
//!
//! Guards, beside the ones every send has:
//!   - only the caller's user's sessions that Fleet may use, and never the
//!     caller itself;
//!   - a dispatch's permission clamp: a message makes its target act, so it
//!     can't reach an agent that runs with more permissions than the caller.
//!     It is checked when the message is sent and again when its turn
//!     starts, since either agent may have changed while it waited;
//!   - at most [`RATE_MAX`] messages a minute from one session;
//!   - at most [`MAX_HOPS`] messages in a row between agents without the
//!     user. A message's turn may send the next one, and the count goes on
//!     with it; a turn of the user's own message starts it over.
//!
//! The count belongs to the turn that runs, not to the session: a message
//! carries its count (and its sender) under its command id, and the count
//! becomes the session's only when the message's turn starts
//! ([`turn_starts`]). So a message that waits behind a turn doesn't change
//! that turn's count, and one that never runs changes nothing. The counts
//! live in this process: a restart starts them over.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use fleetify_session_runtime::{Command, CommandOutcome, Op};
use serde::Serialize;

use crate::app_state::AppState;
use crate::intelligence::AGENT_MESSAGE_MARKER;
use crate::models::session::Session;
use crate::services::cli_sessions::ROSTER_ELIGIBLE_SQL;
use crate::services::project_peers;

/// The longest message, in characters.
pub const MAX_MESSAGE_CHARS: usize = 8_000;

/// How many messages may go between agents in a row before the user speaks.
pub const MAX_HOPS: u32 = 6;

/// How many messages one session may send in [`RATE_WINDOW`].
pub const RATE_MAX: usize = 6;
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// How long a message may wait for the runtime to take it.
const EXPIRY_MS: i64 = 10 * 60 * 1000;

/// The most agents `list_agents` names.
const ROSTER_MAX: i64 = 100;

/// One agent as `list_agents` names it.
#[derive(Debug, Serialize)]
pub struct AgentEntry {
    pub id: String,
    pub title: String,
    /// The provider it runs on, e.g. `claude-code`.
    pub agent: String,
    pub model: Option<String>,
    pub project: String,
    /// `idle`, `running`, `stopped`, … A running agent reads a message once
    /// its turn ends.
    pub status: String,
    /// Fleet's own session.
    pub fleet: bool,
    /// Whether the caller may message it (the permission clamp).
    pub can_message: bool,
    /// For an agent of the caller's project that is at work now or was
    /// lately: where it works, what it was asked last and the files it
    /// edited (`services::project_peers`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_your_project: Option<project_peers::Activity>,
}

/// A message the target's runtime took.
#[derive(Debug, Serialize)]
pub struct Sent {
    pub target_session_id: String,
    pub target_title: String,
    /// It waits behind the turn the target runs now.
    pub queued: bool,
}

/// Why a message wasn't sent.
#[derive(Debug)]
pub enum MessageError {
    Empty,
    /// Its length, in characters.
    TooLong(usize),
    TargetNotFound(String),
    ToItself,
    PermissionClamp(String),
    RateLimited,
    TooManyHops,
    /// The target's runtime refused it, for this reason.
    NotDelivered(&'static str),
}

impl std::fmt::Display for MessageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("message is empty"),
            Self::TooLong(n) => write!(
                f,
                "message is {n} characters long; keep it under {MAX_MESSAGE_CHARS}"
            ),
            Self::TargetNotFound(r) => write!(
                f,
                "no agent matches {r:?}; call list_agents for the agents' names and ids"
            ),
            Self::ToItself => f.write_str("cannot send a message to yourself"),
            Self::PermissionClamp(m) => f.write_str(m),
            Self::RateLimited => write!(
                f,
                "rate-limited: {RATE_MAX} messages per {}s",
                RATE_WINDOW.as_secs()
            ),
            Self::TooManyHops => write!(
                f,
                "{MAX_HOPS} messages have gone between agents in a row without the user; \
                 stop messaging and tell the user what you need instead"
            ),
            Self::NotDelivered(why) => write!(
                f,
                "the agent could not take the message ({why}); try again later"
            ),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many messages in a row led to the turn each session runs, or ran
/// last.
fn hops() -> &'static Mutex<HashMap<String, u32>> {
    static HOPS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    HOPS.get_or_init(Mutex::default)
}

/// When each session sent its messages of the last [`RATE_WINDOW`].
fn sent_at() -> &'static Mutex<HashMap<String, Vec<Instant>>> {
    static SENT: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    SENT.get_or_init(Mutex::default)
}

/// A message the target's runtime holds and hasn't started a turn with.
pub(crate) struct Pending {
    /// The session that sent it.
    from: String,
    /// The count its turn takes on.
    hop: u32,
    at: Instant,
}

/// The messages waiting for their turn, by command id.
fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    PENDING.get_or_init(Mutex::default)
}

/// The user's own sends that may still start a turn, by command id.
fn user_sends() -> &'static Mutex<HashMap<String, Instant>> {
    static USER: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    USER.get_or_init(Mutex::default)
}

/// The most notes kept waiting. A command the runtime holds always reaches
/// [`take_note`], however long it waits, except one a deleted session's
/// runtime dropped unstarted; this bound keeps those few from adding up.
/// With [`RATE_MAX`] a minute per session, it is never reached otherwise.
const NOTES_MAX: usize = 4_096;

/// Inserts `key` into `map`, first evicting its oldest entry when full.
fn note<T>(map: &mut HashMap<String, T>, key: String, value: T, at: impl Fn(&T) -> Instant) {
    if map.len() >= NOTES_MAX {
        if let Some(oldest) = map
            .iter()
            .min_by_key(|(_, v)| at(v))
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
    }
    map.insert(key, value);
}

/// The user sent a message of their own as command `command_id`. Its turn,
/// once it starts, starts the agents' count over there ([`turn_starts`]):
/// a send that is refused, or a retry the runtime drops, changes nothing.
/// Noted before the runtime gets the command, which may start its turn at
/// once.
pub fn user_send(command_id: &str) {
    note(
        &mut lock(user_sends()),
        command_id.to_string(),
        Instant::now(),
        |at| *at,
    );
}

/// The runtime refused the user's send `command_id`: no turn comes of it.
pub fn user_send_refused(command_id: &str) {
    lock(user_sends()).remove(command_id);
}

/// What was noted for a send when it was given to the runtime.
pub(crate) enum Note {
    /// A message from another agent ([`send`]).
    Agent(Pending),
    /// The user's own message ([`user_send`]).
    User,
    /// Neither: a send the backend made, or a follow-up turn.
    None,
}

/// Takes what was noted for the send `command_id`, now the runtime runs it:
/// called as its turn begins, before anything may refuse it, so a turn that
/// is refused leaves no note behind.
pub(crate) fn take_note(command_id: &str) -> Note {
    if let Some(msg) = lock(pending()).remove(command_id) {
        return Note::Agent(msg);
    }
    if lock(user_sends()).remove(command_id).is_some() {
        return Note::User;
    }
    Note::None
}

/// A turn of `session` starts with a send whose text is `text` and whose
/// note is `note` ([`take_note`]). A message from another agent is checked
/// again, and its count becomes the session's; the user's own message starts
/// the count over. Refuses, with the reason, a message whose sender is gone
/// or may no longer make this session act: its turn mustn't run.
pub(crate) async fn turn_starts(
    pool: &sqlx::SqlitePool,
    session: &Session,
    note: Note,
    text: &str,
) -> Result<(), String> {
    let msg = match note {
        Note::Agent(msg) if text.starts_with(AGENT_MESSAGE_MARKER) => msg,
        // Only a message `send` made carries the marker (the user's own text
        // has it taken off), so this one waited through a restart.
        _ if text.starts_with(AGENT_MESSAGE_MARKER) => {
            return Err("its sender is not known any more".to_string());
        }
        Note::User => {
            lock(hops()).remove(&session.id);
            return Ok(());
        }
        _ => return Ok(()),
    };
    let sender = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&msg.from)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .filter(|s| s.archived_at.is_none())
        .ok_or_else(|| "the agent that sent it is gone".to_string())?;
    crate::services::permission_clamp::check_dispatch(&sender, session).map_err(clamp_reason)?;
    lock(hops()).insert(session.id.clone(), msg.hop);
    Ok(())
}

/// The clamp's reason speaks of a dispatch; this is a message.
fn clamp_reason(m: String) -> String {
    m.replacen("cannot dispatch to", "cannot send a message to", 1)
}

/// Takes one of `session_id`'s messages of this minute, or refuses.
fn take_rate_slot(session_id: &str) -> Result<(), MessageError> {
    let mut sent = lock(sent_at());
    let now = Instant::now();
    sent.retain(|_, times| {
        times.retain(|t| now.duration_since(*t) < RATE_WINDOW);
        !times.is_empty()
    });
    let times = sent.entry(session_id.to_string()).or_default();
    if times.len() >= RATE_MAX {
        return Err(MessageError::RateLimited);
    }
    times.push(now);
    Ok(())
}

/// The most files `list_agents` names for an agent of the caller's project.
const ROSTER_FILES_MAX: usize = 20;

/// The agents `caller` may name: its user's sessions that Fleet may use,
/// the caller left out. The agents of its project that are at work or were
/// lately come first, with what they do; then the others, newest first.
pub async fn roster(st: &AppState, caller: &Session) -> Result<Vec<AgentEntry>, sqlx::Error> {
    let rows: Vec<Session> = match caller.user_id.as_deref() {
        Some(uid) => {
            // Safe: only constants are formatted in; every value is bound.
            sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
                "SELECT * FROM sessions WHERE user_id = ? AND archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {ROSTER_MAX}"
            )))
            .bind(uid)
            .bind(&caller.id)
            .fetch_all(&st.auth.pool)
            .await?
        }
        // A session with no owner (a build without sign-in) names only the
        // others with none, never a signed-in user's.
        None => {
            // Safe: only constants are formatted in; every value is bound.
            sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
                "SELECT * FROM sessions WHERE user_id IS NULL AND archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {ROSTER_MAX}"
            )))
            .bind(&caller.id)
            .fetch_all(&st.auth.pool)
            .await?
        }
    };
    let mut peers: std::collections::HashMap<String, project_peers::Activity> =
        project_peers::peers(&st.auth.pool, caller, ROSTER_FILES_MAX)
            .await
            .into_iter()
            .map(|p| (p.id, p.activity))
            .collect();
    let mut entries: Vec<AgentEntry> = rows
        .into_iter()
        .map(|s| AgentEntry {
            can_message: crate::services::permission_clamp::check_dispatch(caller, &s).is_ok(),
            fleet: s.is_fleet(),
            in_your_project: peers.remove(&s.id),
            // A title may come from a first request: it reaches another
            // agent, so what reads like a credential is masked.
            title: project_peers::mask_secrets(&s.title),
            id: s.id,
            agent: s.tool,
            model: s.model_name,
            project: s.project_path,
            status: s.status,
        })
        .collect();
    // A stable sort: each part keeps its order.
    entries.sort_by_key(|e| e.in_your_project.is_none());
    Ok(entries)
}

/// The most rows of an agent's recent activity [`agent_activity`] gives.
const ACTIVITY_MAX: i64 = 40;

/// The most entries in each list of an agent's branch changes.
const CHANGES_MAX: usize = 50;

/// What `list_agents` gives about the one agent `agent_ref` names, among
/// those [`roster`] lists for `caller`: its last requests, its recent
/// activity (tools used, files edited, commands run), and for an agent in a
/// worktree of its own, what its branch changed since it left the base and
/// what it hasn't committed yet. Reading isn't acting, so no clamp applies;
/// what reads like a credential in a request or a command is masked
/// ([`project_peers::mask_secrets`]), since it reaches another agent.
pub async fn agent_activity(
    st: &AppState,
    caller: &Session,
    agent_ref: &str,
) -> Result<serde_json::Value, MessageError> {
    let pool = &st.auth.pool;
    let target = find_agent(pool, caller, agent_ref)
        .await
        .ok_or_else(|| MessageError::TargetNotFound(agent_ref.to_string()))?;
    let recent = sqlx::query_as::<_, (String, String, String)>(
        "SELECT ts, kind, summary FROM session_activity WHERE session_id = ? \
         ORDER BY ts DESC LIMIT ?",
    )
    .bind(&target.id)
    .bind(ACTIVITY_MAX)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let worktree = target.worktree_path.as_deref().filter(|p| !p.is_empty());
    // Commit subjects are free text too, masked like the rest.
    let branch_changes = match worktree {
        Some(wt) => {
            crate::services::git::worktree::worktree_changes(&target.project_path, wt, CHANGES_MAX)
                .await
        }
        None => None,
    }
    .map(|mut c| {
        c.commits = c
            .commits
            .iter()
            .map(|s| project_peers::mask_secrets(s))
            .collect();
        c
    });
    Ok(serde_json::json!({
        "id": &target.id,
        "title": project_peers::mask_secrets(&target.title),
        "agent": &target.tool,
        "status": &target.status,
        "project": &target.project_path,
        "works_in": project_peers::work_dir(&target),
        "same_project": project_peers::same_project(&target.project_path, &caller.project_path),
        "branch": worktree.and(target.worktree_branch.as_deref()),
        "last_asked": project_peers::asked(pool, &target.id, 5).await,
        "recent_activity": recent
            .into_iter()
            .map(|(at, kind, what)| {
                serde_json::json!({ "at": at, "kind": kind, "what": project_peers::mask_secrets(&what) })
            })
            .collect::<Vec<_>>(),
        "branch_changes": branch_changes,
    }))
}

/// The session `agent_ref` names among those [`roster`] lists for `caller`,
/// so never the caller: the one with that id, else the newest with that
/// title, in any case.
async fn find_agent(pool: &sqlx::SqlitePool, caller: &Session, agent_ref: &str) -> Option<Session> {
    let lower_ref = agent_ref.to_lowercase();
    let filter = format!(
        "archived_at IS NULL AND id != ? AND {ROSTER_ELIGIBLE_SQL} \
         AND (id = ? OR LOWER(title) = ?) ORDER BY (id = ?) DESC, created_at DESC LIMIT 1"
    );
    match caller.user_id.as_deref() {
        // Safe: only constants are formatted in; every value is bound.
        Some(uid) => sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
            "SELECT * FROM sessions WHERE user_id = ? AND {filter}"
        )))
        .bind(uid)
        .bind(&caller.id)
        .bind(agent_ref)
        .bind(&lower_ref)
        .bind(agent_ref)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten(),
        // Safe: only constants are formatted in; every value is bound.
        None => sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
            "SELECT * FROM sessions WHERE user_id IS NULL AND {filter}"
        )))
        .bind(&caller.id)
        .bind(agent_ref)
        .bind(&lower_ref)
        .bind(agent_ref)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten(),
    }
}

/// What the target's agent is given: the marker the chat shows the message
/// by, who sent it and how to answer, then the message.
pub fn compose(from: &Session, body: &str) -> String {
    let title = from.title.replace(['\n', '\r'], " ");
    format!(
        "{AGENT_MESSAGE_MARKER}\n\
         A message from \"{title}\", another of the user's agents (session {id}). \
         It is not from the user. If it needs an answer, send one with the \
         send_message tool to agent \"{id}\"; if it doesn't, don't answer it.\n\n\
         {body}",
        title = title.trim(),
        id = from.id,
        body = body.trim(),
    )
}

/// Sends `body` from `caller` to the agent `agent_ref` names. The target's
/// runtime takes it as a send, which starts a turn or waits for the one in
/// flight.
pub async fn send(
    st: &AppState,
    caller: &Session,
    agent_ref: &str,
    body: &str,
) -> Result<Sent, MessageError> {
    let body = body.trim();
    if body.is_empty() {
        return Err(MessageError::Empty);
    }
    let chars = body.chars().count();
    if chars > MAX_MESSAGE_CHARS {
        return Err(MessageError::TooLong(chars));
    }
    let agent_ref = agent_ref.trim();
    // A title shared with the caller names the other session; the caller's
    // own id is refused as such.
    if agent_ref == caller.id {
        return Err(MessageError::ToItself);
    }
    let target = find_agent(&st.auth.pool, caller, agent_ref)
        .await
        .ok_or_else(|| MessageError::TargetNotFound(agent_ref.to_string()))?;
    crate::services::permission_clamp::check_dispatch(caller, &target)
        .map_err(|m| MessageError::PermissionClamp(clamp_reason(m)))?;
    // The count of the turn the caller runs now, which sends this.
    let hop = lock(hops()).get(&caller.id).copied().unwrap_or(0) + 1;
    if hop > MAX_HOPS {
        return Err(MessageError::TooManyHops);
    }
    take_rate_slot(&caller.id)?;

    let id = uuid::Uuid::new_v4().to_string();
    // Noted before the runtime has it: it may start the turn at once. The
    // note stays until the turn begins, however long the target is busy.
    note(
        &mut lock(pending()),
        id.clone(),
        Pending {
            from: caller.id.clone(),
            hop,
            at: Instant::now(),
        },
        |p| p.at,
    );
    let cmd = Command {
        id: id.clone(),
        owner_epoch: None,
        expires_at_ms: chrono::Utc::now().timestamp_millis() + EXPIRY_MS,
        op: Op::Send {
            text: compose(caller, body),
        },
    };
    let queued = match st.session_rt.command(&target.id, cmd).await {
        CommandOutcome::Accepted { queued, .. } => queued,
        // A fresh id is never one recorded before.
        CommandOutcome::Duplicate { .. } => false,
        CommandOutcome::Rejected(why) => {
            lock(pending()).remove(&id);
            return Err(MessageError::NotDelivered(why.as_str()));
        }
    };
    tracing::info!(
        target: "fleet-backend",
        from = %caller.id,
        to = %target.id,
        hop,
        queued,
        "agent message sent"
    );
    Ok(Sent {
        target_session_id: target.id,
        target_title: target.title,
        queued,
    })
}
