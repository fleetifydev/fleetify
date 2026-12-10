//! What the other agents working in a session's project are doing, so an
//! agent knows before it works: what each was asked last, which files it
//! edited lately, where it works (the same folder, or a worktree of its
//! own) and whether it is at work now.
//!
//! Two ways out:
//!   - [`turn_note`]: a short note put before a turn's prompt, the user's
//!     turns' and a dispatched task's alike. An agent that goes on with the
//!     same conversation (Claude Code, Codex) gets it again only when it
//!     changed since the last one it received, so a quiet project costs
//!     nothing after the first turn; any other agent gets it every turn. The note is never stored with the message,
//!     and the user doesn't see it.
//!   - [`peers`]: the same facts for `list_agents`, which also gives one
//!     agent's recent activity on request (`services::agent_messages`).
//!
//! "The same project" is the same project folder, or one inside the other
//! when the outer one is a git repository, so an agent in a repo's
//! subfolder counts. Only the user's own sessions count, those
//! `list_agents` names, and of them only the ones active in the last
//! [`ACTIVE_HOURS`]: not archived ones, not Fleet's own. A session with no
//! owner sees only others with none. What each one did comes from the
//! activity ledger (`services::activity_logger`), which every agent's tools
//! write to. Text that goes from one session to another passes through
//! [`mask_secrets`] first.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Utc};
use regex::Regex;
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

/// The most recently active sessions looked at for one session's peers.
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
    let since = Utc::now() - chrono::Duration::hours(ACTIVE_HOURS);
    let since_ts = since.to_rfc3339();
    // Active ones only, before the limit: newer sessions of other projects
    // mustn't crowd out a peer that works now.
    let active = "(EXISTS (SELECT 1 FROM messages m WHERE m.session_id = sessions.id \
                  AND m.timestamp >= ?) \
                  OR EXISTS (SELECT 1 FROM session_activity a WHERE a.session_id = sessions.id \
                  AND a.ts >= ?))";
    let candidates = match session.user_id.as_deref() {
        Some(uid) => {
            // Safe: only constants are formatted in; every value is bound.
            sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
                "SELECT * FROM sessions WHERE user_id = ? AND archived_at IS NULL AND id != ? \
                 AND {ROSTER_ELIGIBLE_SQL} AND {active} \
                 ORDER BY created_at DESC LIMIT {CANDIDATES_MAX}"
            )))
            .bind(uid)
            .bind(&session.id)
            .bind(&since_ts)
            .bind(&since_ts)
            .fetch_all(pool)
            .await
        }
        // A session with no owner (a build without sign-in) sees only the
        // others with none, never a signed-in user's.
        None => {
            // Safe: only constants are formatted in; every value is bound.
            sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(format!(
                "SELECT * FROM sessions WHERE user_id IS NULL AND archived_at IS NULL \
                 AND id != ? AND {ROSTER_ELIGIBLE_SQL} AND {active} \
                 ORDER BY created_at DESC LIMIT {CANDIDATES_MAX}"
            )))
            .bind(&session.id)
            .bind(&since_ts)
            .bind(&since_ts)
            .fetch_all(pool)
            .await
        }
    }
    .unwrap_or_default();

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
            title: mask_secrets(&s.title),
            id: s.id,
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
        .filter_map(|t| one_line(&mask_secrets(&t)))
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
    // One row a file, by its latest edit: a file edited many times doesn't
    // push the others out.
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT summary FROM session_activity WHERE session_id = ? AND kind = 'file_edit' \
         AND ts >= ? GROUP BY summary ORDER BY MAX(ts) DESC",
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

/// The note each session received last, as a hash. In this process only:
/// after a restart, a session gets its note again on its first turn.
fn last_notes() -> &'static Mutex<HashMap<String, u64>> {
    static LAST: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    LAST.get_or_init(Mutex::default)
}

/// Whether `tool`'s agent goes on with the same conversation turn after
/// turn, so a note it received is still in front of it on the next one:
/// Claude Code (`--resume`) and Codex (its thread). Others (an HTTP agent,
/// whose conversation is built anew each turn; a CLI that starts a new one
/// each turn, or may) get the note on every turn.
fn keeps_conversation(tool: &str) -> bool {
    matches!(tool, "claude-code" | "codex-cli")
}

/// The note for a turn ([`turn_note`]). Its text goes before the prompt;
/// once the agent answers, which it does only after reading the prompt,
/// [`Note::delivered`] records it. A turn that stops before then leaves the
/// next one to tell it.
pub struct Note {
    pub text: String,
    session_id: String,
    /// What the session will have received: this note's hash, or `None`
    /// for the note that says the agents are gone. `None` here for an
    /// agent that doesn't keep its conversation: nothing to record.
    record: Option<Option<u64>>,
}

impl Note {
    /// The agent got the prompt the note went before.
    pub fn delivered(self) {
        let Some(record) = self.record else {
            return;
        };
        let mut last = lock(last_notes());
        match record {
            Some(h) => {
                last.insert(self.session_id, h);
            }
            None => {
                last.remove(&self.session_id);
            }
        }
    }
}

/// The note for `session`'s next turn, to go before its prompt: what the
/// other agents of its project are doing. An agent that keeps its own
/// conversation gets it only when it changed since the last one it
/// received, and again after a compaction starts its conversation over;
/// when the agents it heard of are gone, it hears that once. `None` when
/// there is nothing to tell, and for Fleet's own session, which runs no
/// project's work.
pub async fn turn_note(pool: &SqlitePool, session: &Session) -> Option<Note> {
    if session.is_fleet() || session.project_path.trim().is_empty() {
        return None;
    }
    let peers = peers(pool, session, NOTE_FILES_MAX).await;
    let text = render_note(&peers);
    if !keeps_conversation(&session.tool) {
        return text.map(|text| Note {
            text,
            session_id: session.id.clone(),
            record: None,
        });
    }
    let fresh = session.compact_reseed_pending;
    if fresh {
        // A compaction starts the conversation over: what the old one heard
        // is gone with it. (Should this turn not run, the next one only
        // tells it again.)
        lock(last_notes()).remove(&session.id);
    }
    let last = lock(last_notes()).get(&session.id).copied();
    match text {
        Some(text) => {
            let mut h = DefaultHasher::new();
            text.hash(&mut h);
            let h = h.finish();
            if !fresh && last == Some(h) {
                return None;
            }
            Some(Note {
                text,
                session_id: session.id.clone(),
                record: Some(Some(h)),
            })
        }
        // The agents it was told about are gone: it hears that once.
        None => last.filter(|_| !fresh).map(|_| Note {
            text: NO_PEERS_NOTE.to_string(),
            session_id: session.id.clone(),
            record: Some(None),
        }),
    }
}

/// Text that goes from one session to another (a title, a request, a
/// command it ran), with what looks like a credential masked: the password
/// of a URL; a value given to a name that says token, secret, password or
/// key (`NAME=value`, `"name": "value"`, `name: value`); the value after
/// such a flag; a `Bearer` or `Basic` credential; and tokens of well-known
/// shapes (GitHub, OpenAI-style `sk-`, Slack, AWS, PostHog).
pub fn mask_secrets(text: &str) -> String {
    static RULES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            (r"(?i)\b([a-z][a-z0-9+.-]*://)[^/\s:@]+:[^/\s@]+@", "${1}***@"),
            (
                r#"(?i)\b([a-z0-9_]*(?:token|secret|password|passwd|pwd|api_?key|access_?key|auth|credentials?)[a-z0-9_]*)=(?:"[^"]*"|'[^']*'|\S+)"#,
                "${1}=***",
            ),
            (
                r#"(?i)(--?(?:token|password|passwd|secret|api-?key|auth)(?:=|\s+))(?:"[^"]*"|'[^']*'|\S+)"#,
                "${1}***",
            ),
            (
                r#"(?i)("[a-z0-9_-]*(?:token|secret|password|passwd|pwd|api[_-]?key|access[_-]?key|auth|credentials?)[a-z0-9_-]*"\s*:\s*)"[^"]*""#,
                r#"${1}"***""#,
            ),
            (
                r#"(?i)\b([a-z0-9_-]*(?:token|secret|password|passwd|api[_-]?key|access[_-]?key|credentials?)[a-z0-9_-]*\s*:\s*)(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\s"',}]{6,})"#,
                "${1}***",
            ),
            (r"(?i)\b(bearer|basic)\s+[a-z0-9._~+/=-]{8,}", "${1} ***"),
            (
                r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{16,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|phc_[A-Za-z0-9]{20,})\b",
                "***",
            ),
        ]
        .into_iter()
        .filter_map(|(re, to)| Regex::new(re).ok().map(|re| (re, to)))
        .collect()
    });
    let mut out = text.to_string();
    for (re, to) in rules {
        out = re.replace_all(&out, *to).into_owned();
    }
    out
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
