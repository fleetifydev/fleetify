//! How the sessions perform (`GET /api/metrics`), as far as an app shows it.
//! Times are milliseconds of the agent at work: waiting on the user is left
//! out.

use std::collections::HashMap;

use serde::Deserialize;

/// How the fleet performs. Its own figures and those of the groups are over
/// the time asked for, a session's over all its turns.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub fleet: TurnSummary,
    /// The most turns first.
    pub agents: Vec<TurnGroup>,
    /// As `agents`. `unknown` has the turns that name no model.
    pub models: Vec<TurnGroup>,
    /// Every session that took a turn, by its ID.
    pub sessions: HashMap<String, SessionMetrics>,
}

/// The turns of an agent or a model.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TurnGroup {
    /// The agent's ID or the model's.
    pub key: String,
    /// How many sessions they are of.
    #[serde(default)]
    pub sessions: usize,
    #[serde(default)]
    pub summary: TurnSummary,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SessionMetrics {
    pub summary: TurnSummary,
    /// Its latest finished turns, oldest first.
    #[serde(default)]
    pub recent: Vec<RecentTurn>,
    /// The turn that runs.
    pub live: Option<LiveTurn>,
    pub pace: Option<Pace>,
}

/// What a set of finished turns says.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TurnSummary {
    pub turns: u32,
    /// How many of them were timed as they ran. The others were made up from
    /// their messages, which tell less.
    pub measured: u32,
    pub outcomes: Outcomes,
    /// How many ended well, of those that ended by themselves.
    pub success: Option<Rate>,
    /// How long a turn took.
    pub turn_ms: Option<Spread>,
    /// How long the first word took.
    pub ttft_ms: Option<Spread>,
    /// How long the agent was at work, and how long it waited for the user.
    pub active_ms: u64,
    pub wait_ms: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    /// How many tool calls failed.
    pub tool_failure: Option<Rate>,
    pub tools_per_turn: Option<f64>,
    /// The share of its work that a tool ran.
    pub tool_share: Option<f64>,
    pub tokens: Option<TokenCount>,
    /// The share of what it read that came from the cache.
    pub cache_hit: Option<f64>,
    /// The tokens it wrote a second.
    pub output_tps: Option<f64>,
    /// How often the user said no.
    pub denied: u64,
    pub retries: u64,
}

/// How turns ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Outcomes {
    pub error: u32,
    /// By the user.
    pub stopped: u32,
    pub timeout: u32,
}

/// `k` of `n`, and between which shares the true one likely is.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Rate {
    pub k: u64,
    pub n: u64,
    pub value: f64,
    pub low: f64,
    pub high: f64,
}

/// How a measure spreads over turns.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Spread {
    /// Over how many.
    #[serde(default)]
    pub n: usize,
    /// Its median.
    pub p50: f64,
    /// Nine in ten are under it.
    #[serde(default)]
    pub p90: f64,
    #[serde(default)]
    pub max: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TokenCount {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl TokenCount {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// A finished turn.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RecentTurn {
    pub active_ms: Option<f64>,
    /// `ok`, `error`, `stopped` or `timeout`, where it is known.
    pub outcome: Option<String>,
}

/// How far the turn that runs had got when the figures were read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LiveTurn {
    pub active_ms: f64,
    /// It waits for the user.
    pub waiting: bool,
    /// How long since its last word.
    pub quiet_ms: f64,
    pub in_tool: bool,
    #[serde(default)]
    pub model: Option<String>,
    /// How long it waited for the user so far.
    #[serde(default)]
    pub wait_ms: f64,
    /// How long its first word took.
    #[serde(default)]
    pub ttft_ms: Option<f64>,
    #[serde(default)]
    pub tool_calls: u64,
    #[serde(default)]
    pub tool_errors: u64,
    #[serde(default)]
    pub retries: u64,
}

/// What is usual for a turn like the one that runs.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Pace {
    /// The median.
    pub usual_ms: f64,
    /// A turn past it is longer than nine in ten.
    pub long_ms: f64,
    #[serde(default)]
    pub basis: PaceBasis,
    /// Over how many turns.
    #[serde(default)]
    pub n: usize,
}

/// Whose turns tell what is usual.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaceBasis {
    /// The session's own.
    Session,
    /// Those of its agent with its model, in every session.
    Model,
    /// Those of its agent.
    #[default]
    #[serde(other)]
    Agent,
}
