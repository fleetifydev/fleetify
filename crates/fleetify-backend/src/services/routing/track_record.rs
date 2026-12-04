//! Fleet's track record: what the user's own turns say about each agent and
//! model, which the built-in pick weighs (`routing::fleet_pick`).
//!
//! Every turn of `session_turns` (`services::metrics`) that ended in the last
//! [`WINDOW_DAYS`] days counts, wherever it ran: a session the user opened, a
//! task Fleet gave out, a session in a terminal. The prompt that started a
//! turn sets its class. That prompt is the session's latest user message with
//! text or an image before the turn, as `metrics::derive` reads a turn, and
//! its class is the complexity the built-in pick gives a task
//! (`fleet_pick::complexity`). Fleet's own plumbing is left out: a prompt
//! that starts with `[fleet:` (a reports turn, a compaction).
//!
//! The turns are summed up per class, agent and model, and per agent and
//! model over every class, as `/api/metrics` sums them up
//! (`metrics::stats::summarize`): the success rate with its 95% Wilson
//! interval, the usual active time and the cost per turn. A figure from fewer
//! than [`MIN_TURNS`] turns with a known end is not used.
//!
//! It is read from the database at most once every [`FRESH_FOR`], and stays
//! on the device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sqlx::{Row, SqlitePool};

use crate::services::metrics::record::{self, TurnRecord};
use crate::services::metrics::stats::{self, Summary};
use crate::services::routing::fleet_pick;
use crate::services::routing::traits::ComplexityHint;

/// How far back the record reads: agents, models and the work all change.
pub const WINDOW_DAYS: i64 = 30;

/// The fewest turns with a known end a figure is taken from.
pub const MIN_TURNS: u64 = 8;

/// How long a record is used before it is read again.
const FRESH_FOR: Duration = Duration::from_secs(600);

/// The most of a prompt read to class it: the classifier's rules need less.
const PROMPT_CHARS: usize = 4_000;

/// What the user's turns say about each agent's models.
#[derive(Debug, Default)]
pub struct TrackRecord {
    /// By the class of task, the agent and the model.
    by_class: HashMap<(ComplexityHint, String, String), Summary>,
    /// By the agent and the model, over every class.
    overall: HashMap<(String, String), Summary>,
}

/// Which turns a figure is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The turns of the task's own class.
    Class,
    /// All of the model's turns on that agent.
    Overall,
}

impl TrackRecord {
    /// The record of `tool`'s `model` for a task of `class`: from the turns of
    /// that class when there are enough of them, else from all its turns;
    /// `None` when it has too few either way.
    pub fn of(&self, class: ComplexityHint, tool: &str, model: &str) -> Option<(&Summary, Scope)> {
        let model = fleet_pick::norm(model);
        let enough = |s: &&Summary| s.success.is_some_and(|r| r.n >= MIN_TURNS);
        if let Some(s) = self
            .by_class
            .get(&(class, tool.to_string(), model.clone()))
            .filter(enough)
        {
            return Some((s, Scope::Class));
        }
        self.overall
            .get(&(tool.to_string(), model))
            .filter(enough)
            .map(|s| (s, Scope::Overall))
    }

    /// How many turns it was read from.
    pub fn turns(&self) -> u32 {
        self.overall.values().map(|s| s.turns).sum()
    }

    fn from_turns(turns: &[(TurnRecord, Option<ComplexityHint>)]) -> Self {
        let mut by_class: HashMap<(ComplexityHint, String, String), Vec<&TurnRecord>> =
            HashMap::new();
        let mut overall: HashMap<(String, String), Vec<&TurnRecord>> = HashMap::new();
        for (t, class) in turns {
            let Some(model) = t.model.as_deref().filter(|m| !m.is_empty()) else {
                continue;
            };
            let model = fleet_pick::norm(model);
            if let Some(c) = class {
                by_class
                    .entry((*c, t.agent.clone(), model.clone()))
                    .or_default()
                    .push(t);
            }
            overall.entry((t.agent.clone(), model)).or_default().push(t);
        }
        TrackRecord {
            by_class: by_class
                .into_iter()
                .map(|(k, v)| (k, stats::summarize(v)))
                .collect(),
            overall: overall
                .into_iter()
                .map(|(k, v)| (k, stats::summarize(v)))
                .collect(),
        }
    }
}

/// The track record, read again once it is older than [`FRESH_FOR`].
pub async fn get(pool: &SqlitePool) -> Arc<TrackRecord> {
    let kept = {
        let c = cache().lock().unwrap_or_else(|e| e.into_inner());
        c.as_ref()
            .filter(|(at, _)| at.elapsed() < FRESH_FOR)
            .map(|(_, r)| Arc::clone(r))
    };
    if let Some(r) = kept {
        return r;
    }
    let read = Arc::new(TrackRecord::from_turns(&read_turns(pool).await));
    *cache().lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), Arc::clone(&read)));
    read
}

/// The record last read, and when.
type Kept = Option<(Instant, Arc<TrackRecord>)>;

fn cache() -> &'static Mutex<Kept> {
    static RECORD: OnceLock<Mutex<Kept>> = OnceLock::new();
    RECORD.get_or_init(Default::default)
}

/// The turns that ended in the window, each with the class of its prompt
/// (`None`: no text to class it by). Fleet's own plumbing is left out.
async fn read_turns(pool: &SqlitePool) -> Vec<(TurnRecord, Option<ComplexityHint>)> {
    let since = record::stamp(chrono::Utc::now() - chrono::Duration::days(WINDOW_DAYS));
    // A turn's prompt: the session's latest user message with text or an
    // image up to its start; a user message carrying tool results is not one.
    // `CASE` keeps the order the tests run in, so a JSON function never reads
    // what isn't JSON (SQLite may run the terms of an `OR` in any order).
    let rows = sqlx::query(
        "SELECT t.*, (SELECT m.content FROM messages m \
            WHERE m.session_id = t.session_id AND m.role = 'user' \
              AND m.timestamp <= t.started_at \
              AND CASE \
                    WHEN json_valid(m.content) = 0 THEN 1 \
                    WHEN json_type(m.content) = 'text' THEN 1 \
                    WHEN json_type(m.content) = 'array' THEN EXISTS ( \
                      SELECT 1 FROM json_each(m.content) b \
                      WHERE CASE WHEN b.type = 'object' \
                                 THEN json_extract(b.value, '$.type') IN ('text', 'image') \
                                 ELSE 0 END) \
                    ELSE 0 \
                  END \
            ORDER BY m.timestamp DESC LIMIT 1) AS prompt \
         FROM session_turns t WHERE t.ended_at >= ?",
    )
    .bind(since)
    .fetch_all(pool)
    .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(target: "fleetify.routing", error = %e, "could not read the track record");
            return Vec::new();
        }
    };
    rows.iter()
        .filter_map(|row| {
            let turn = record::from_row(row)?;
            let prompt = row
                .try_get::<Option<String>, _>("prompt")
                .ok()
                .flatten()
                .map(|c| prompt_text(&c))
                .unwrap_or_default();
            if prompt.starts_with("[fleet:") {
                return None;
            }
            let class = (!prompt.is_empty()).then(|| fleet_pick::complexity(&prompt));
            Some((turn, class))
        })
        .collect()
}

/// A stored message's text: its text blocks, or all of it when it is plain
/// text; at most [`PROMPT_CHARS`], without the blank lead.
fn prompt_text(content: &str) -> String {
    let text = match serde_json::from_str::<Value>(content) {
        Ok(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Ok(Value::String(s)) => s,
        Ok(_) => String::new(),
        Err(_) => content.to_string(),
    };
    text.trim().chars().take(PROMPT_CHARS).collect()
}
