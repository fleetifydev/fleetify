//! Performance metrics: how every agent turn went, and what that says about each session, each
//! agent, each model and the fleet.
//!
//! The unit is the turn: one prompt and everything the agent did for it. Each turn is one row of
//! `session_turns` (migration 0017). Every figure is computed from those rows when it is asked for
//! ([`report`]), so the figures always agree with one another and nothing drifts.
//!
//! A turn's row comes from one of two places:
//! - `live`: measured while the turn runs in Fleetify. The chat and the dispatch flows feed each
//!   bridge event of the turn to a [`meter::TurnMeter`] ([`live::begin`]), and save its row when
//!   the turn ends. The same definitions hold for every agent, whatever it reports itself.
//! - `derived`: rebuilt from a session's messages ([`derive`]), for the turns Fleetify did not
//!   run: a session in a terminal, and every turn from before the table. Only what the messages
//!   hold; the rest stays unknown, never guessed.
//!
//! What a turn measures:
//! - duration: from the request to the agent to its end; `wait`, the part spent waiting on the
//!   user (a permission prompt, a question). Active time is the difference, so a turn that waited
//!   an hour for an answer does not read as a slow one.
//! - ttft: to the first output (text, thinking or a tool call), the agent's start included.
//! - tool time: how long at least one tool call was running (calls at once count once).
//! - tool calls and failures, permission denials, API retries, model calls.
//! - tokens in one convention for every agent (input not read from the cache, output, cache reads
//!   and writes), cost, and how full the context window ended.
//! - outcome: ok, error, stopped by the user, timed out; the agent's own verdict when it gives one.
//!
//! What is computed from turns ([`stats`]): the median and 90th percentile of active turn time
//! and of ttft (with how many turns they are from), the success rate and the tool failure rate
//! with a 95% Wilson interval (so 1 of 1 does not outrank 95 of 100), tool calls per turn, the
//! share of active time in tools, the cache hit rate, output tokens per second of model time,
//! cost in all and per turn; and, for a turn running now, its pace against the usual for its
//! session, else for its agent and model ([`stats::pace`]).

pub mod derive;
pub mod live;
pub mod meter;
pub mod record;
pub mod stats;

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::Serialize;

use meter::LiveTurn;
use record::TurnRecord;
use stats::{Pace, Summary};

/// A session's figures: its whole life's, its latest turns, and its turn running now.
#[derive(Debug, Clone, Serialize)]
pub struct SessionMetrics {
    pub summary: Summary,
    /// its latest finished turns, oldest first, at most [`RECENT`]
    pub recent: Vec<Recent>,
    pub live: Option<LiveTurn>,
    pub pace: Option<Pace>,
}

/// How many of a session's latest turns its figures list one by one.
pub const RECENT: usize = 24;

/// One finished turn, as a card draws it: how long the agent was at it, and how it ended.
#[derive(Debug, Clone, Serialize)]
pub struct Recent {
    pub active_ms: Option<u64>,
    pub outcome: Option<record::Outcome>,
}

/// The figures of a group of turns: an agent's or a model's.
#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub key: String,
    pub sessions: usize,
    pub summary: Summary,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// the window the fleet, agent and model figures are over (`None`: all time)
    pub since: Option<DateTime<Utc>>,
    pub at: DateTime<Utc>,
    pub fleet: Summary,
    /// turns running now
    pub running: usize,
    pub agents: Vec<Group>,
    pub models: Vec<Group>,
    /// each session's own figures, its whole life's
    pub sessions: BTreeMap<String, SessionMetrics>,
}

/// A session's figures from its turns (oldest first), its running turn, and the fleet's turns
/// for a usual time when its own are too few.
pub fn session_metrics(
    agent: &str,
    own: &[&TurnRecord],
    live: Option<LiveTurn>,
    fleet: &[&TurnRecord],
) -> SessionMetrics {
    let pace = live
        .as_ref()
        .and_then(|l| stats::pace(l, agent, own, fleet));
    SessionMetrics {
        summary: stats::summarize(own.iter().copied()),
        recent: own[own.len().saturating_sub(RECENT)..]
            .iter()
            .map(|t| Recent {
                active_ms: t.active_ms(),
                outcome: t.outcome,
            })
            .collect(),
        live,
        pace,
    }
}

fn groups<'a>(turns: &[&'a TurnRecord], key: impl Fn(&TurnRecord) -> String) -> Vec<Group> {
    let mut by: BTreeMap<String, Vec<&'a TurnRecord>> = BTreeMap::new();
    for t in turns {
        by.entry(key(t)).or_default().push(t);
    }
    let mut out: Vec<Group> = by
        .into_iter()
        .map(|(key, ts)| Group {
            sessions: ts
                .iter()
                .map(|t| &t.session_id)
                .collect::<HashSet<_>>()
                .len(),
            summary: stats::summarize(ts.iter().copied()),
            key,
        })
        .collect();
    out.sort_by(|a, b| {
        b.summary
            .turns
            .cmp(&a.summary.turns)
            .then(a.key.cmp(&b.key))
    });
    out
}

/// The figures of a fleet: `turns`, every turn of its sessions (oldest first); `sessions`, the
/// sessions to give figures of, with their agent; `live`, the turns running now by session.
pub fn report(
    turns: &[TurnRecord],
    sessions: &[(String, String)],
    live: &HashMap<String, LiveTurn>,
    since: Option<DateTime<Utc>>,
) -> Report {
    let all: Vec<&TurnRecord> = turns.iter().collect();
    let window: Vec<&TurnRecord> = all
        .iter()
        .copied()
        .filter(|t| since.is_none_or(|s| t.ended_at >= s))
        .collect();
    let mut own: HashMap<&str, Vec<&TurnRecord>> = HashMap::new();
    for t in &all {
        own.entry(t.session_id.as_str()).or_default().push(t);
    }
    let mut out = BTreeMap::new();
    for (id, agent) in sessions {
        let mine = own.get(id.as_str()).map(Vec::as_slice).unwrap_or(&[]);
        let running = live.get(id).cloned();
        if mine.is_empty() && running.is_none() {
            continue;
        }
        out.insert(id.clone(), session_metrics(agent, mine, running, &all));
    }
    Report {
        since,
        at: Utc::now(),
        fleet: stats::summarize(window.iter().copied()),
        running: sessions
            .iter()
            .filter(|(id, _)| live.contains_key(id))
            .count(),
        agents: groups(&window, |t| t.agent.clone()),
        models: groups(&window, |t| {
            t.model.clone().unwrap_or_else(|| "unknown".to_string())
        }),
        sessions: out,
    }
}
