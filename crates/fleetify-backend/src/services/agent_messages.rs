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
//!     can't reach an agent that runs with more permissions than the caller;
//!   - at most [`RATE_MAX`] messages a minute from one session;
//!   - at most [`MAX_HOPS`] messages in a row between agents without the
//!     user. A message's turn may send the next one, and the count goes on
//!     with it; the user's own send to a session starts its count over.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use fleetify_session_runtime::{Command, CommandOutcome, Op};
use serde::Serialize;

use crate::app_state::AppState;
use crate::intelligence::AGENT_MESSAGE_MARKER;
use crate::models::session::Session;
use crate::services::cli_sessions::ROSTER_ELIGIBLE_SQL;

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

/// How many messages in a row led to each session's latest message.
fn hops() -> &'static Mutex<HashMap<String, u32>> {
    static HOPS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    HOPS.get_or_init(Mutex::default)
}

/// When each session sent its messages of the last [`RATE_WINDOW`].
fn sent_at() -> &'static Mutex<HashMap<String, Vec<Instant>>> {
    static SENT: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    SENT.get_or_init(Mutex::default)
}

/// The user sent `session_id` a message of their own: the agents' messages
/// count from zero again there.
pub fn user_spoke(session_id: &str) {
    lock(hops()).remove(session_id);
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

/// The agents `caller` may name: its user's sessions that Fleet may use,
/// the caller left out, newest first.
pub async fn roster(st: &AppState, caller: &Session) -> Result<Vec<AgentEntry>, sqlx::Error> {
    let rows: Vec<Session> = match caller.user_id.as_deref() {
        Some(uid) => {
            sqlx::query_as::<_, Session>(&format!(
                "SELECT * FROM sessions WHERE user_id = ? AND archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {ROSTER_MAX}"
            ))
            .bind(uid)
            .bind(&caller.id)
            .fetch_all(&st.auth.pool)
            .await?
        }
        None => {
            sqlx::query_as::<_, Session>(&format!(
                "SELECT * FROM sessions WHERE archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {ROSTER_MAX}"
            ))
            .bind(&caller.id)
            .fetch_all(&st.auth.pool)
            .await?
        }
    };
    Ok(rows
        .into_iter()
        .map(|s| AgentEntry {
            can_message: crate::services::permission_clamp::check_dispatch(caller, &s).is_ok(),
            fleet: s.is_fleet(),
            id: s.id,
            title: s.title,
            agent: s.tool,
            model: s.model_name,
            project: s.project_path,
            status: s.status,
        })
        .collect())
}

/// The session `agent_ref` names among those [`roster`] lists (the caller
/// aside): the one with that id, else the newest with that title, in any
/// case.
async fn find_agent(
    pool: &sqlx::SqlitePool,
    user_id: Option<&str>,
    agent_ref: &str,
) -> Option<Session> {
    let lower_ref = agent_ref.to_lowercase();
    let filter = format!(
        "archived_at IS NULL AND {ROSTER_ELIGIBLE_SQL} AND (id = ? OR LOWER(title) = ?) \
         ORDER BY (id = ?) DESC, created_at DESC LIMIT 1"
    );
    match user_id {
        Some(uid) => sqlx::query_as::<_, Session>(&format!(
            "SELECT * FROM sessions WHERE user_id = ? AND {filter}"
        ))
        .bind(uid)
        .bind(agent_ref)
        .bind(&lower_ref)
        .bind(agent_ref)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten(),
        None => sqlx::query_as::<_, Session>(&format!("SELECT * FROM sessions WHERE {filter}"))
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
    let target = find_agent(&st.auth.pool, caller.user_id.as_deref(), agent_ref)
        .await
        .ok_or_else(|| MessageError::TargetNotFound(agent_ref.to_string()))?;
    if target.id == caller.id {
        return Err(MessageError::ToItself);
    }
    // The clamp's reason speaks of a dispatch; this is a message.
    crate::services::permission_clamp::check_dispatch(caller, &target).map_err(|m| {
        MessageError::PermissionClamp(m.replacen(
            "cannot dispatch to",
            "cannot send a message to",
            1,
        ))
    })?;
    let hop = lock(hops()).get(&caller.id).copied().unwrap_or(0) + 1;
    if hop > MAX_HOPS {
        return Err(MessageError::TooManyHops);
    }
    take_rate_slot(&caller.id)?;

    let cmd = Command {
        id: uuid::Uuid::new_v4().to_string(),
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
        CommandOutcome::Rejected(why) => return Err(MessageError::NotDelivered(why.as_str())),
    };
    lock(hops()).insert(target.id.clone(), hop);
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
