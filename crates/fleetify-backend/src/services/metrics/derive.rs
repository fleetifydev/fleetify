//! Turns rebuilt from a session's messages, for the turns Fleetify did not measure as they ran: a
//! session that runs in a terminal (its transcript is mirrored into its messages), and every turn
//! from before `session_turns`. Only what the messages hold: when the turn started and ended, its
//! tool calls and their failures, its tokens and cost, its model, and how it ended.
//!
//! How it ended is read off its last word: stopped when the user interrupted it, an error when
//! its last reply is one its agent wrote in the model's place (Claude Code's `<synthetic>` API
//! errors), else ok. Its waits are its silences: a stretch of more than [`SILENCE`] with no
//! message (a permission prompt in a terminal, the computer asleep, an agent that hung) is
//! counted as waiting, not as the agent at work. A live turn needs neither rule: it knows.
//!
//! A turn is a prompt (a user message with text or an image, not one carrying tool results) and
//! what follows it up to the next prompt; one with no reply is no turn. Its row is keyed by its
//! first reply, which is the message a live turn writes too, so a turn Fleetify ran has one row
//! whichever way it got there, and the live one wins.
//!
//! Rows are only ever added or brought up to date, never removed: a turn that happened stays
//! counted when its messages go (a compaction, a rewind). A session is read again only when its
//! messages changed ([`sync`]).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use super::live;
use super::record::{
    self, input_counts_cache, parse_time, stamp, Outcome, Source, Tokens, TurnRecord,
};
use crate::services::claude_history::is_interruption_notice;
use crate::services::compactor::COMPACT_SUMMARY_MARKER;

/// The longest stretch with no message a turn's work is taken to hold (a long build, a slow
/// model): past it, the rest of the silence is waiting.
pub const SILENCE: chrono::Duration = chrono::Duration::minutes(30);

/// The version of the rules in this file. Part of every session's fingerprint: a change to the
/// rules takes a new one, and every session is read again under them.
const RULES: u32 = 1;

/// The model Claude Code names on a message it wrote itself in the model's place.
const SYNTHETIC: &str = "<synthetic>";

/// One message, as far as a turn is concerned.
#[derive(Debug, Clone)]
pub(crate) struct Msg {
    pub id: String,
    pub role: String,
    pub content: Value,
    pub model: Option<String>,
    pub usage: Option<Value>,
    pub cost: f64,
    pub at: DateTime<Utc>,
}

fn blocks(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn kind(b: &Value) -> Option<&str> {
    b.get("type").and_then(Value::as_str)
}

fn texts(m: &Msg) -> impl Iterator<Item = &str> {
    let whole = m.content.as_str();
    whole.into_iter().chain(
        blocks(&m.content)
            .iter()
            .filter(|b| kind(b) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str)),
    )
}

fn is_prompt(m: &Msg) -> bool {
    m.role == "user"
        && match &m.content {
            Value::String(s) => !s.trim().is_empty(),
            Value::Array(bs) => bs
                .iter()
                .any(|b| matches!(kind(b), Some("text") | Some("image"))),
            _ => false,
        }
}

/// A compaction's summary: the app's, not a turn's.
fn is_summary(m: &Msg) -> bool {
    texts(m).any(|t| t.starts_with(COMPACT_SUMMARY_MARKER))
}

fn tool_id(b: &Value) -> Option<String> {
    ["tool_id", "tool_use_id", "id"]
        .iter()
        .find_map(|k| b.get(*k).and_then(Value::as_str))
        .map(str::to_string)
}

/// The turns `msgs` (in order) hold. `skip`: the message of the turn running in Fleetify now,
/// which is its meter's. `open_last`: the session's last turn is still running elsewhere (in its
/// terminal), so it waits for its end. `from`: the session is a copy of another made then, so the
/// turns before it are the other's.
pub(crate) fn turns_of(
    session_id: &str,
    agent: &str,
    msgs: &[Msg],
    skip: Option<&str>,
    open_last: bool,
    from: Option<DateTime<Utc>>,
) -> Vec<TurnRecord> {
    let inclusive = input_counts_cache(agent);
    let msgs: Vec<&Msg> = msgs.iter().filter(|m| !is_summary(m)).collect();
    let starts: Vec<usize> = (0..msgs.len()).filter(|&i| is_prompt(msgs[i])).collect();
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let last = k + 1 == starts.len();
        if last && open_last {
            break;
        }
        let end = starts.get(k + 1).copied().unwrap_or(msgs.len());
        let prompt = msgs[s];
        let rest = &msgs[s + 1..end];
        let replies: Vec<&Msg> = rest
            .iter()
            .copied()
            .filter(|m| m.role == "assistant")
            .collect();
        let Some(first) = replies.first() else {
            continue;
        };
        if skip.is_some_and(|id| replies.iter().any(|m| m.id == id)) {
            continue;
        }
        if from.is_some_and(|f| prompt.at < f) {
            continue;
        }
        let started = prompt.at;
        let ended = rest
            .iter()
            .map(|m| m.at)
            .max()
            .unwrap_or(started)
            .max(started);
        let (mut at, mut silent) = (started, chrono::Duration::zero());
        for m in rest {
            if m.at - at > SILENCE {
                silent += m.at - at - SILENCE;
            }
            at = at.max(m.at);
        }

        let mut calls = HashSet::new();
        let mut failed = HashSet::new();
        for (i, b) in rest.iter().flat_map(|m| blocks(&m.content)).enumerate() {
            match kind(b) {
                Some("tool_use") => {
                    calls.insert(tool_id(b).unwrap_or_else(|| format!("#{i}")));
                }
                Some("tool_result") => {
                    let id = tool_id(b).unwrap_or_else(|| format!("#{i}"));
                    if b.get("is_error").and_then(Value::as_bool) == Some(true) {
                        failed.insert(id.clone());
                    }
                    calls.insert(id);
                }
                _ => {}
            }
        }

        let mut tokens: Option<Tokens> = None;
        let mut cost = 0.0;
        for m in &replies {
            if let Some(t) = m
                .usage
                .as_ref()
                .and_then(|u| Tokens::from_usage(u, inclusive))
            {
                tokens.get_or_insert_with(Tokens::default).add(&t);
            }
            cost += m.cost.max(0.0);
        }
        let stopped = rest
            .iter()
            .any(|m| m.role == "system" && texts(m).any(is_interruption_notice));
        let last = replies[replies.len() - 1];
        let broke = (last.model.as_deref() == Some(SYNTHETIC))
            .then(|| texts(last).collect::<Vec<_>>().join(" "))
            .filter(|t| !t.trim_start().starts_with("No response requested"));

        out.push(TurnRecord {
            id: first.id.clone(),
            session_id: session_id.to_string(),
            source: Source::Derived,
            agent: agent.to_string(),
            model: replies
                .iter()
                .rev()
                .find_map(|m| m.model.clone().filter(|x| !x.is_empty() && x != SYNTHETIC)),
            started_at: started,
            ended_at: ended,
            duration_ms: Some((ended - started).num_milliseconds().max(0) as u64),
            wait_ms: Some(silent.num_milliseconds().max(0) as u64),
            ttft_ms: None,
            api_ms: None,
            tool_ms: None,
            model_calls: None,
            tool_calls: calls.len() as u32,
            tool_errors: failed.len() as u32,
            denied: 0,
            retries: 0,
            tokens,
            cost_usd: (cost > 0.0 || tokens.is_some()).then_some(cost),
            context: None,
            outcome: Some(if stopped {
                Outcome::Stopped
            } else if broke.is_some() {
                Outcome::Error
            } else {
                Outcome::Ok
            }),
            stop_reason: None,
            error: broke.map(|t| t.chars().take(300).collect()),
        });
    }
    out
}

/// One session's messages, in the order they were written; a message whose time does not parse
/// takes the one before it.
async fn messages(pool: &SqlitePool, session_id: &str) -> sqlx::Result<Vec<Msg>> {
    let rows = sqlx::query(
        "SELECT id, role, content, model, usage_json, cost_usd, timestamp FROM messages \
         WHERE session_id = ? ORDER BY rowid",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    let mut prev: Option<DateTime<Utc>> = None;
    let mut out: Vec<(usize, Msg)> = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let ts: String = r.try_get("timestamp").unwrap_or_default();
        let Some(at) = parse_time(&ts).or(prev) else {
            continue;
        };
        prev = Some(at);
        let raw: String = r.try_get("content").unwrap_or_default();
        let content = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
        out.push((
            i,
            Msg {
                id: r.try_get("id").unwrap_or_default(),
                role: r.try_get("role").unwrap_or_default(),
                content,
                model: r.try_get("model").ok().flatten(),
                usage: r
                    .try_get::<Option<String>, _>("usage_json")
                    .ok()
                    .flatten()
                    .and_then(|u| serde_json::from_str(&u).ok()),
                cost: r.try_get::<f64, _>("cost_usd").unwrap_or(0.0),
                at,
            },
        ));
    }
    // by time, and as written where the times tie (rows come in from more than one writer)
    out.sort_by(|(i, a), (j, b)| a.at.cmp(&b.at).then(i.cmp(j)));
    Ok(out.into_iter().map(|(_, m)| m).collect())
}

/// What a session's rows are rebuilt from: its messages, and whether its last turn still runs in
/// its terminal.
struct Of {
    agent: String,
    open_last: bool,
    from: Option<DateTime<Utc>>,
}

/// Bring the derived turns of every session whose messages changed since the last time up to
/// date. Returns how many sessions were read. One at a time: a second caller waits, then finds
/// little left to do.
pub async fn sync(pool: &SqlitePool) -> usize {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    match sync_all(pool).await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(target: "metrics", "derived turns not brought up to date: {e}");
            0
        }
    }
}

async fn sync_all(pool: &SqlitePool) -> sqlx::Result<usize> {
    let sessions: HashMap<String, Of> =
        sqlx::query("SELECT id, tool, external_state, parent_id, created_at FROM sessions")
            .fetch_all(pool)
            .await?
            .iter()
            .filter_map(|r| {
                let id: String = r.try_get("id").ok()?;
                let parent: Option<String> = r.try_get("parent_id").ok().flatten();
                let created: Option<String> = r.try_get("created_at").ok().flatten();
                Some((
                    id,
                    Of {
                        agent: r.try_get("tool").unwrap_or_default(),
                        open_last: r
                            .try_get::<Option<String>, _>("external_state")
                            .ok()
                            .flatten()
                            .as_deref()
                            == Some("working"),
                        // a fork's messages up to its making are copies of its parent's
                        from: parent.and(created.as_deref().and_then(parse_time)),
                    },
                ))
            })
            .collect();
    let stored: HashMap<String, String> =
        sqlx::query("SELECT session_id, fingerprint FROM session_turns_sync")
            .fetch_all(pool)
            .await?
            .iter()
            .filter_map(|r| {
                Some((
                    r.try_get("session_id").ok()?,
                    r.try_get("fingerprint").ok()?,
                ))
            })
            .collect();
    // how many messages, the latest time and the latest row: any message added, removed or
    // finished moves one of them (the index on (session_id, timestamp) answers it alone)
    let current = sqlx::query(
        "SELECT session_id, COUNT(*) AS n, MAX(timestamp) AS ts, MAX(rowid) AS r \
         FROM messages GROUP BY session_id",
    )
    .fetch_all(pool)
    .await?;
    let mut read = 0;
    for row in &current {
        let sid: String = row.try_get("session_id")?;
        let Some(of) = sessions.get(&sid) else {
            continue;
        };
        let fingerprint = format!(
            "{RULES}|{}|{}|{}|{}",
            row.try_get::<i64, _>("n").unwrap_or(0),
            row.try_get::<Option<String>, _>("ts")
                .ok()
                .flatten()
                .unwrap_or_default(),
            row.try_get::<i64, _>("r").unwrap_or(0),
            if of.open_last { "open" } else { "" }
        );
        if stored.get(&sid) == Some(&fingerprint) {
            continue;
        }
        let msgs = messages(pool, &sid).await?;
        let skip = live::message_of(&sid);
        let turns = turns_of(
            &sid,
            &of.agent,
            &msgs,
            skip.as_deref(),
            of.open_last,
            of.from,
        );
        let mut tx = pool.begin().await?;
        for t in &turns {
            record::upsert_derived(&mut tx, t).await?;
        }
        sqlx::query(
            "INSERT OR REPLACE INTO session_turns_sync (session_id, fingerprint, synced_at) \
             VALUES (?,?,?)",
        )
        .bind(&sid)
        .bind(&fingerprint)
        .bind(stamp(Utc::now()))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        read += 1;
    }
    Ok(read)
}
