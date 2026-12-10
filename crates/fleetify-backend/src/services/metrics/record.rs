//! One turn's row of `session_turns`, and how it is read and written.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{Row, SqlitePool};

/// Where a turn's row comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Measured while the turn ran in Fleetify.
    Live,
    /// Rebuilt from the session's messages: only what they hold.
    Derived,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Live => "live",
            Source::Derived => "derived",
        }
    }
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    /// The agent failed: it said so, or its last word was an error.
    Error,
    /// The user stopped it. Not the agent's failure: left out of its success rate.
    Stopped,
    /// It ran past the dispatch time limit.
    Timeout,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Error => "error",
            Outcome::Stopped => "stopped",
            Outcome::Timeout => "timeout",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ok" => Outcome::Ok,
            "error" => Outcome::Error,
            "stopped" => Outcome::Stopped,
            "timeout" => Outcome::Timeout,
            _ => return None,
        })
    }
}

/// A turn's tokens, in one convention for every agent: `input` is the input not read from the
/// cache, so the prompt the model read is `input + cache_read + cache_write`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
    /// What the model read: its whole prompt, cached or not.
    pub fn prompt(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }
    pub fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }
    /// From a bridge's `usage` object (`input_tokens`, `output_tokens`, `cache_read_tokens`,
    /// `cache_write_tokens`), or `None` when it holds none: an agent that reports no tokens has
    /// unknown use, not none. `inclusive`: its input counts the cache reads too
    /// ([`input_counts_cache`]).
    pub fn from_usage(usage: &Value, inclusive: bool) -> Option<Self> {
        let n = |k: &str| count(usage.get(k));
        Self::of(
            n("input_tokens"),
            n("output_tokens"),
            n("cache_read_tokens"),
            n("cache_write_tokens"),
            inclusive,
        )
    }
    pub(super) fn of(input: u64, output: u64, cr: u64, cw: u64, inclusive: bool) -> Option<Self> {
        if input + output + cr + cw == 0 {
            return None;
        }
        Some(Tokens {
            input: if inclusive {
                input.saturating_sub(cr)
            } else {
                input
            },
            output,
            cache_read: cr,
            cache_write: cw,
        })
    }
}

/// A JSON count: a whole number, or a float or negative one an agent sent, floored at 0.
pub(super) fn count(v: Option<&Value>) -> u64 {
    v.and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f.max(0.0) as u64)))
        .unwrap_or(0)
}

/// Whether an agent's input tokens count its cache reads too, as OpenAI's API reports them
/// (`prompt_tokens` holds `cached_tokens`; Codex's `input_tokens` holds `cached_input_tokens`),
/// where Anthropic's leave them out. Codex and every provider on the OpenAI-compatible bridge.
pub fn input_counts_cache(agent: &str) -> bool {
    agent.starts_with("codex")
        || matches!(
            agent,
            "openai"
                | "anthropic"
                | "deepseek"
                | "grok"
                | "nvidia-nim"
                | "kimi-api"
                | "gemini-api"
                | "ollama"
                | "ollama-cloud"
                | "openrouter"
                | "cloudflare-workers-ai"
                | "perplexity"
        )
}

/// How full the context window was when the turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ContextUse {
    pub used: u64,
    pub window: u64,
}

/// One turn: one prompt and everything the agent did for it. A time or count that is `None` is
/// not known (a derived turn, or an agent that does not report it), never zero.
#[derive(Debug, Clone, Serialize)]
pub struct TurnRecord {
    pub id: String,
    pub session_id: String,
    pub source: Source,
    pub agent: String,
    pub model: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub duration_ms: Option<u64>,
    pub wait_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub api_ms: Option<u64>,
    pub tool_ms: Option<u64>,
    pub model_calls: Option<u32>,
    pub tool_calls: u32,
    pub tool_errors: u32,
    pub denied: u32,
    pub retries: u32,
    pub tokens: Option<Tokens>,
    pub cost_usd: Option<f64>,
    pub context: Option<ContextUse>,
    pub outcome: Option<Outcome>,
    pub stop_reason: Option<String>,
    pub error: Option<String>,
}

impl TurnRecord {
    /// The time the agent was at work: the wall time less the time it waited on the user.
    pub fn active_ms(&self) -> Option<u64> {
        self.duration_ms
            .map(|d| d.saturating_sub(self.wait_ms.unwrap_or(0)))
    }
}

/// The one way every time in `session_turns` is written, so they compare as text.
pub fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A stored time, whichever RFC 3339 form it was written in.
pub(super) fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

const COLUMNS: [&str; 27] = [
    "id",
    "session_id",
    "source",
    "agent",
    "model",
    "started_at",
    "ended_at",
    "duration_ms",
    "wait_ms",
    "ttft_ms",
    "api_ms",
    "tool_ms",
    "model_calls",
    "tool_calls",
    "tool_errors",
    "denied",
    "retries",
    "input_tokens",
    "output_tokens",
    "cache_read",
    "cache_write",
    "cost_usd",
    "context_used",
    "context_window",
    "outcome",
    "stop_reason",
    "error",
];

fn insert_sql(verb: &str, tail: &str) -> String {
    format!(
        "{verb} INTO session_turns ({}) VALUES ({}){tail}",
        COLUMNS.join(", "),
        vec!["?"; COLUMNS.len()].join(",")
    )
}

fn bind<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    r: &'q TurnRecord,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    let n = |v: Option<u64>| v.map(|x| x as i64);
    let t = r.tokens;
    q.bind(&r.id)
        .bind(&r.session_id)
        .bind(r.source.as_str())
        .bind(&r.agent)
        .bind(&r.model)
        .bind(stamp(r.started_at))
        .bind(stamp(r.ended_at))
        .bind(n(r.duration_ms))
        .bind(n(r.wait_ms))
        .bind(n(r.ttft_ms))
        .bind(n(r.api_ms))
        .bind(n(r.tool_ms))
        .bind(r.model_calls.map(i64::from))
        .bind(i64::from(r.tool_calls))
        .bind(i64::from(r.tool_errors))
        .bind(i64::from(r.denied))
        .bind(i64::from(r.retries))
        .bind(n(t.map(|t| t.input)))
        .bind(n(t.map(|t| t.output)))
        .bind(n(t.map(|t| t.cache_read)))
        .bind(n(t.map(|t| t.cache_write)))
        .bind(r.cost_usd)
        .bind(n(r.context.map(|c| c.used)))
        .bind(n(r.context.map(|c| c.window)))
        .bind(r.outcome.map(Outcome::as_str))
        .bind(&r.stop_reason)
        .bind(&r.error)
}

/// Save a turn measured live, in place of whatever row the turn had (a derived one, rebuilt from
/// its messages before it was saved).
pub async fn save(pool: &SqlitePool, r: &TurnRecord) {
    let sql = insert_sql("INSERT OR REPLACE", "");
    // Safe: only names from `COLUMNS` and `?` placeholders are formatted in.
    if let Err(e) = bind(sqlx::query(sqlx::AssertSqlSafe(sql)), r)
        .execute(pool)
        .await
    {
        tracing::warn!(target: "metrics", session = %r.session_id, turn = %r.id, "turn not saved: {e}");
    }
}

/// Add a derived turn, or bring its row up to date (it grew since); a live row is the better of
/// the two and stays.
pub(super) async fn upsert_derived(
    conn: &mut sqlx::SqliteConnection,
    r: &TurnRecord,
) -> sqlx::Result<()> {
    let set = COLUMNS[1..]
        .iter()
        .map(|c| format!("{c} = excluded.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = insert_sql(
        "INSERT",
        &format!(" ON CONFLICT(id) DO UPDATE SET {set} WHERE session_turns.source = 'derived'"),
    );
    // Safe: only names from `COLUMNS` and `?` placeholders are formatted in.
    bind(sqlx::query(sqlx::AssertSqlSafe(sql)), r)
        .execute(conn)
        .await
        .map(|_| ())
}

pub fn from_row(row: &sqlx::sqlite::SqliteRow) -> Option<TurnRecord> {
    let u = |k: &str| {
        row.try_get::<Option<i64>, _>(k)
            .ok()
            .flatten()
            .map(|v| v.max(0) as u64)
    };
    let c = |k: &str| u(k).unwrap_or(0) as u32;
    let tokens = match (
        u("input_tokens"),
        u("output_tokens"),
        u("cache_read"),
        u("cache_write"),
    ) {
        (None, None, None, None) => None,
        (i, o, r, w) => Some(Tokens {
            input: i.unwrap_or(0),
            output: o.unwrap_or(0),
            cache_read: r.unwrap_or(0),
            cache_write: w.unwrap_or(0),
        }),
    };
    let s = |k: &str| row.try_get::<Option<String>, _>(k).ok().flatten();
    Some(TurnRecord {
        id: row.try_get("id").ok()?,
        session_id: row.try_get("session_id").ok()?,
        source: if s("source").as_deref() == Some("live") {
            Source::Live
        } else {
            Source::Derived
        },
        agent: s("agent").unwrap_or_default(),
        model: s("model"),
        started_at: parse_time(&s("started_at")?)?,
        ended_at: parse_time(&s("ended_at")?)?,
        duration_ms: u("duration_ms"),
        wait_ms: u("wait_ms"),
        ttft_ms: u("ttft_ms"),
        api_ms: u("api_ms"),
        tool_ms: u("tool_ms"),
        model_calls: u("model_calls").map(|v| v as u32),
        tool_calls: c("tool_calls"),
        tool_errors: c("tool_errors"),
        denied: c("denied"),
        retries: c("retries"),
        tokens,
        cost_usd: row.try_get::<Option<f64>, _>("cost_usd").ok().flatten(),
        context: match (u("context_used"), u("context_window")) {
            (Some(used), Some(window)) if window > 0 => Some(ContextUse { used, window }),
            _ => None,
        },
        outcome: s("outcome").as_deref().and_then(Outcome::parse),
        stop_reason: s("stop_reason"),
        error: s("error"),
    })
}

/// A session's turns, oldest first.
pub async fn of_session(pool: &SqlitePool, session_id: &str) -> Vec<TurnRecord> {
    sqlx::query("SELECT * FROM session_turns WHERE session_id = ? ORDER BY started_at")
        .bind(session_id)
        .fetch_all(pool)
        .await
        .map(|rows| rows.iter().filter_map(from_row).collect())
        .unwrap_or_default()
}

/// Every turn of a user's sessions (and of the sessions that have no user), oldest first.
pub async fn of_user(pool: &SqlitePool, user_id: &str) -> Vec<TurnRecord> {
    sqlx::query(
        "SELECT t.* FROM session_turns t JOIN sessions s ON s.id = t.session_id \
         WHERE s.user_id = ? OR s.user_id IS NULL ORDER BY t.started_at",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map(|rows| rows.iter().filter_map(from_row).collect())
    .unwrap_or_default()
}
