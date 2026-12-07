//! What the other agents working in a session's project are doing, so an
//! agent knows before it works: what each was asked last, which files it
//! edited lately, where it works (the same folder, or a worktree of its
//! own) and whether it is at work now.
//!
//! Two ways out:
//!   - [`turn_note`]: a short note put before a turn's prompt, the user's
//!     turns' and a dispatched task's alike. A session gets it again only
//!     when it changed since the last one it got, so a quiet project costs
//!     nothing after the first turn. The note is never stored with the
//!     message, and the user doesn't see it.
//!   - [`peers`]: the same facts for `list_agents`, which also gives one
//!     agent's recent activity on request (`services::agent_messages`).
//!
//! "The same project" is the same project folder, or one inside the other
//! when the outer one is a git repository, so an agent in a repo's
//! subfolder counts. Only the user's own sessions count, those
//! `list_agents` names, and of them only the ones active in the last
//! [`ACTIVE_HOURS`]: not archived ones, not Fleet's own. What each one did
//! comes from the activity ledger (`services::activity_logger`), which
//! every agent's tools write to.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::models::session::Session;
use crate::services::cli_sessions::ROSTER_ELIGIBLE_SQL;

/// How long after its last message or tool an agent still counts as
/// working in the project.
pub const ACTIVE_HOURS: i64 = 24;

/// The most agents a note names; the rest are counted.
const NOTE_PEERS_MAX: usize = 8;

/// The most files a note lists for one agent; the rest are counted.
const NOTE_FILES_MAX: usize = 6;

/// The longest "last asked", in characters.
const ASKED_CHARS: usize = 160;

/// The most sessions looked at for one session's peers.
const CANDIDATES_MAX: i64 = 200;

/// The note a session gets once, when the agents it was told about are
/// gone.
const NO_PEERS_NOTE: &str = "<other-agents>\nFrom Fleetify, not from the user: no other agent is working in this project now.\n</other-agents>";

/// Another agent of a session's project.
#[derive(Debug, Clone)]
pub struct Peer {
    pub id: String,
    pub title: String,
    /// The provider it runs on, e.g. `claude-code`.
    pub agent: String,
    /// `running` while it is at work, else `idle` or the like.
    pub status: String,
    pub activity: Activity,
}

/// Where a peer works and what it did lately.
#[derive(Debug, Clone, Serialize)]
pub struct Activity {
    /// The branch of its own worktree, when it works in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// It works in the very folder the asking session works in, so the two
    /// edit the same files.
    pub same_folder: bool,
    /// The last thing it was asked (by the user, or by Fleet), on one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_asked: Option<String>,
    /// The files it edited in the last [`ACTIVE_HOURS`], relative to the
    /// folder it works in, newest first: at most the number asked for.
    pub edited_lately: Vec<String>,
    /// How many files it edited in that time, all of them.
    pub edited_count: usize,
    /// When it last wrote a message or used a tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_active: Option<DateTime<Utc>>,
}

/// Whether two project folders are the same project: the same folder, or
/// one inside the other when the outer one is a git repository (so a
/// session opened on a home folder isn't a peer of every project under it).
pub fn same_project(a: &str, b: &str) -> bool {
    let trim = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    let (a, b) = (trim(a), trim(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let inside = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with(['/', '\\']))
            && std::path::Path::new(outer).join(".git").exists()
    };
    a == b || inside(&a, &b) || inside(&b, &a)
}

/// The folder a session's agent works in: its worktree, else its project.
pub fn work_dir(s: &Session) -> &str {
    s.worktree_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .unwrap_or(&s.project_path)
}

/// The other agents of `session`'s project, at work first, then the most
/// recently active. Each lists at most `files_max` of its files.
pub async fn peers(pool: &SqlitePool, session: &Session, files_max: usize) -> Vec<Peer> {
    if session.project_path.trim().is_empty() {
        return Vec::new();
    }
    let candidates = match session.user_id.as_deref() {
        Some(uid) => {
            sqlx::query_as::<_, Session>(&format!(
                "SELECT * FROM sessions WHERE user_id = ? AND archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {CANDIDATES_MAX}"
            ))
            .bind(uid)
            .bind(&session.id)
            .fetch_all(pool)
            .await
        }
        None => {
            sqlx::query_as::<_, Session>(&format!(
                "SELECT * FROM sessions WHERE archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} ORDER BY created_at DESC LIMIT {CANDIDATES_MAX}"
            ))
            .bind(&session.id)
            .fetch_all(pool)
            .await
        }
    }
    .unwrap_or_default();

    let since = Utc::now() - chrono::Duration::hours(ACTIVE_HOURS);
    let mine = work_dir(session).to_string();
    let mut out = Vec::new();
    for s in candidates
        .into_iter()
        .filter(|s| !s.is_fleet() && same_project(&s.project_path, &session.project_path))
    {
        // A turn in flight wrote its prompt when it started, so an agent at
        // work counts too. A status left `running` by a crash doesn't keep
        // an agent here for good.
        let last_active = last_active(pool, &s.id).await;
        if last_active.is_none_or(|t| t < since) {
            continue;
        }
        let (edited_lately, edited_count) = edited_files(pool, &s, since, files_max).await;
        let own_worktree = s.worktree_path.as_deref().is_some_and(|p| !p.is_empty());
        out.push(Peer {
            activity: Activity {
                same_folder: same_dir(work_dir(&s), &mine),
                branch: own_worktree
                    .then(|| s.worktree_branch.clone())
                    .flatten()
                    .filter(|b| !b.is_empty()),
                last_asked: last_asked(pool, &s.id).await,
                edited_lately,
                edited_count,
                last_active,
            },
            id: s.id,
            title: s.title,
            agent: s.tool,
            status: s.status,
        });
    }
    out.sort_by(|a, b| {
        (b.status == "running")
            .cmp(&(a.status == "running"))
            .then(b.activity.last_active.cmp(&a.activity.last_active))
    });
    out
}

fn same_dir(a: &str, b: &str) -> bool {
    let trim = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    trim(a) == trim(b)
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// When the session last wrote a message or used a tool.
async fn last_active(pool: &SqlitePool, session_id: &str) -> Option<DateTime<Utc>> {
    let (msg, act) = sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "SELECT (SELECT MAX(timestamp) FROM messages WHERE session_id = ?), \
                (SELECT MAX(ts) FROM session_activity WHERE session_id = ?)",
    )
    .bind(session_id)
    .bind(session_id)
    .fetch_one(pool)
    .await
    .ok()?;
    [msg, act]
        .iter()
        .flatten()
        .filter_map(|t| parse_ts(t))
        .max()
}

/// A stored message's text: its text blocks, or the content as it is when
/// it isn't a list of blocks.
fn message_text(content: &str) -> String {
    match serde_json::from_str::<Value>(content) {
        Ok(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => content.to_string(),
    }
}

/// The text of the session's last request, by the user or by Fleet, on one
/// line and at most [`ASKED_CHARS`] long. Messages the app sends of its own
/// (another agent's message, reports, histories: they start with a
/// `[fleet:…]` marker) aren't requests.
pub async fn last_asked(pool: &SqlitePool, session_id: &str) -> Option<String> {
    asked(pool, session_id, 1).await.into_iter().next()
}

/// The session's last `n` requests, newest first ([`last_asked`]).
pub async fn asked(pool: &SqlitePool, session_id: &str, n: usize) -> Vec<String> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT content FROM messages WHERE session_id = ? AND role = 'user' \
         ORDER BY timestamp DESC LIMIT 20",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.iter()
        .map(|c| message_text(c))
        .filter(|t| !t.trim_start().starts_with("[fleet:"))
        .filter_map(|t| one_line(&t))
        .take(n)
        .collect()
}

/// `text` on one line, at most [`ASKED_CHARS`] long. A task Fleet gave
/// keeps its task and loses the team context it ends with.
fn one_line(text: &str) -> Option<String> {
    let task = text.split("\n---\n").next().unwrap_or(text);
    let line = task.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    Some(if line.chars().count() > ASKED_CHARS {
        let cut: String = line.chars().take(ASKED_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line
    })
}

/// The distinct files `s` edited since `since`, newest first and relative to
/// the folder it works in: the first `max` of them, and how many there are.
async fn edited_files(
    pool: &SqlitePool,
    s: &Session,
    since: DateTime<Utc>,
    max: usize,
) -> (Vec<String>, usize) {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT summary FROM session_activity WHERE session_id = ? AND kind = 'file_edit' \
         AND ts >= ? ORDER BY ts DESC LIMIT 500",
    )
    .bind(&s.id)
    .bind(since.to_rfc3339())
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let dirs = [work_dir(s), s.project_path.as_str()];
    let mut files: Vec<String> = Vec::new();
    // A tool that named no file is summed up as "(Edit)" and the like.
    for path in rows
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty() && !r.starts_with('('))
    {
        let rel = relative(path, &dirs);
        if !files.contains(&rel) {
            files.push(rel);
        }
    }
    let count = files.len();
    files.truncate(max);
    (files, count)
}

/// `path` relative to the first of `dirs` it is inside, else as it is.
fn relative(path: &str, dirs: &[&str]) -> String {
    for dir in dirs {
        let dir = dir.trim_end_matches(['/', '\\']);
        if dir.is_empty() {
            continue;
        }
        if let Some(rest) = path.strip_prefix(dir) {
            if let Some(rel) = rest.strip_prefix(['/', '\\']) {
                if !rel.is_empty() {
                    return rel.to_string();
                }
            }
        }
    }
    path.to_string()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The note each session got last, as a hash. In this process only: after
/// a restart, a session gets its note again on its first turn.
fn last_notes() -> &'static Mutex<HashMap<String, u64>> {
    static LAST: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    LAST.get_or_init(Mutex::default)
}

/// The note for `session`'s next turn, to go before its prompt: what the
/// other agents of its project are doing, when that changed since the last
/// note it got. `None` when there is nothing new to tell, and for Fleet's
/// own session, which runs no project's work. A session whose conversation
/// starts over after a compaction gets the note again even if unchanged.
pub async fn turn_note(pool: &SqlitePool, session: &Session) -> Option<String> {
    if session.is_fleet() || session.project_path.trim().is_empty() {
        return None;
    }
    let peers = peers(pool, session, NOTE_FILES_MAX).await;
    let note = render_note(&peers);
    let fresh = session.compact_reseed_pending;
    let mut last = lock(last_notes());
    match note {
        Some(text) => {
            let mut h = DefaultHasher::new();
            text.hash(&mut h);
            let h = h.finish();
            if !fresh && last.get(&session.id) == Some(&h) {
                return None;
            }
            last.insert(session.id.clone(), h);
            Some(text)
        }
        // The agents it was told about are gone: it hears that once.
        None => last
            .remove(&session.id)
            .filter(|_| !fresh)
            .map(|_| NO_PEERS_NOTE.to_string()),
    }
}

/// The note that names `peers`, or `None` when there are none.
fn render_note(peers: &[Peer]) -> Option<String> {
    if peers.is_empty() {
        return None;
    }
    let mut out = String::from(
        "<other-agents>\nFrom Fleetify, not from the user: other agents are working in this \
         project too. This note comes again only when something in it changes.\n",
    );
    for p in peers.iter().take(NOTE_PEERS_MAX) {
        let a = &p.activity;
        let place = if a.same_folder {
            "works in your folder".to_string()
        } else if let Some(b) = &a.branch {
            format!("works in its own worktree, on branch {b}")
        } else {
            "works in the project folder".to_string()
        };
        let state = if p.status == "running" {
            "at work now"
        } else {
            "idle"
        };
        out.push_str(&format!(
            "- \"{}\" ({}): {place}, {state}\n",
            p.title, p.agent
        ));
        if let Some(asked) = &a.last_asked {
            out.push_str(&format!("  Last asked: {asked}\n"));
        }
        if !a.edited_lately.is_empty() {
            out.push_str(&format!("  Edited lately: {}", a.edited_lately.join(", ")));
            let more = a.edited_count.saturating_sub(a.edited_lately.len());
            if more > 0 {
                out.push_str(&format!(" and {more} more"));
            }
            out.push('\n');
        }
    }
    if peers.len() > NOTE_PEERS_MAX {
        out.push_str(&format!(
            "- and {} more agents\n",
            peers.len() - NOTE_PEERS_MAX
        ));
    }
    if peers.iter().any(|p| p.activity.same_folder) {
        out.push_str(
            "An agent in your folder edits the same files you do: stay off what it is working \
             on, or ask it first. ",
        );
    }
    out.push_str(
        "Read a file again before you edit one another agent edited, and don't undo or \
         reformat changes you didn't make. If you have the list_agents and send_message tools, \
         list_agents shows more of what an agent did, and send_message tells or asks it \
         something.\n</other-agents>",
    );
    Some(out)
}
