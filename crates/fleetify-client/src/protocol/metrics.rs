//! How the sessions perform (`GET /api/metrics`), as far as an app shows it.
//! Times are milliseconds of the agent at work: waiting on the user is left
//! out.

use std::collections::HashMap;

use serde::Deserialize;

/// The figures of every session that took a turn in the time asked for.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Metrics {
    /// By session.
    #[serde(default)]
    pub sessions: HashMap<String, SessionMetrics>,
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

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TurnSummary {
    /// How many turns it finished.
    pub turns: u32,
    pub outcomes: Outcomes,
    /// How long a turn took.
    pub turn_ms: Option<Spread>,
    /// How long the first word took.
    pub ttft_ms: Option<Spread>,
    pub tokens: Option<TokenCount>,
    /// The share of what it read that came from the cache.
    pub cache_hit: Option<f64>,
    /// The tokens it wrote a second.
    pub output_tps: Option<f64>,
}

/// How many turns ended badly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Outcomes {
    pub error: u32,
    pub timeout: u32,
}

/// How a measure spreads over turns.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Spread {
    /// Its median.
    pub p50: f64,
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
}

/// What is usual for a turn like the one that runs.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Pace {
    /// The median.
    pub usual_ms: f64,
    /// A turn past it is longer than nine in ten.
    pub long_ms: f64,
}
