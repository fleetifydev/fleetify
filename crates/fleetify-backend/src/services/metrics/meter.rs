//! Measures one turn while it runs, from its bridge events, in the same terms for every agent.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;

use super::record::{count, input_counts_cache, ContextUse, Outcome, Source, Tokens, TurnRecord};
use crate::bridges::BridgeEvent;

/// How long something went on, when its spells may overlap (two tool calls at once, two prompts
/// on screen together): time with at least one open counts once.
#[derive(Debug, Default, Clone)]
struct Busy {
    open: u32,
    since: Option<Instant>,
    total: Duration,
}

impl Busy {
    fn begin(&mut self, at: Instant) {
        if self.open == 0 {
            self.since = Some(at);
        }
        self.open += 1;
    }
    fn end(&mut self, at: Instant) {
        if self.open == 0 {
            return;
        }
        self.open -= 1;
        if self.open == 0 {
            if let Some(s) = self.since.take() {
                self.total += at.saturating_duration_since(s);
            }
        }
    }
    fn at(&self, at: Instant) -> Duration {
        match self.since {
            Some(s) if self.open > 0 => self.total + at.saturating_duration_since(s),
            _ => self.total,
        }
    }
    /// End every spell still open: the turn is over.
    fn close(&mut self, at: Instant) {
        if self.open > 0 {
            self.open = 1;
            self.end(at);
        }
    }
}

fn ms(d: Duration) -> u64 {
    d.as_millis().min(u128::from(u64::MAX)) as u64
}

/// A turn that is running now, as far as it has got.
#[derive(Debug, Clone, Serialize)]
pub struct LiveTurn {
    pub started_at: DateTime<Utc>,
    pub model: Option<String>,
    pub elapsed_ms: u64,
    /// at work: elapsed less the time it waited on the user
    pub active_ms: u64,
    pub wait_ms: u64,
    /// waiting on the user right now: a permission prompt or a question is open
    pub waiting: bool,
    pub ttft_ms: Option<u64>,
    /// since its last event of any kind: long while it is not waiting and not in a tool, it may
    /// be stuck
    pub quiet_ms: u64,
    /// a tool call is running now (a build or a test run can be quiet for long, and is fine)
    pub in_tool: bool,
    pub tool_ms: u64,
    pub tool_calls: u32,
    pub tool_errors: u32,
    pub retries: u32,
}

/// One turn's measurements as it runs. Fed every bridge event of the turn ([`observe_at`]) and
/// the user's waits ([`wait_begin`] / [`wait_end`]); [`finish`] makes its row.
///
/// [`observe_at`]: TurnMeter::observe_at
/// [`wait_begin`]: TurnMeter::wait_begin
/// [`wait_end`]: TurnMeter::wait_end
/// [`finish`]: TurnMeter::finish
#[derive(Debug, Clone)]
pub struct TurnMeter {
    id: Option<String>,
    session_id: String,
    agent: String,
    model: Option<String>,
    inclusive: bool,
    started_at: DateTime<Utc>,
    t0: Instant,
    last: Instant,
    first_output: Option<Duration>,
    tools_open: HashSet<String>,
    tools_seen: HashSet<String>,
    tools_failed: HashSet<String>,
    tools: Busy,
    wait: Busy,
    /// from the agent's cost event
    usage: Option<Tokens>,
    /// from its turn stats, per model: the whole turn's, sub-agents' models included
    stats_tokens: Option<Tokens>,
    cost: Option<f64>,
    api_ms: Option<u64>,
    model_calls: Option<u32>,
    stop_reason: Option<String>,
    /// the agent's own verdict on the turn (`is_error`), when it gives one
    verdict: Option<bool>,
    denied: u32,
    retries: u32,
    context: Option<ContextUse>,
    error: Option<String>,
    /// its last word so far is an error: nothing came out after it
    failing: bool,
    stopped: bool,
    timed_out: bool,
}

impl TurnMeter {
    /// A turn starting now: the request is about to go to the agent.
    pub fn start(session_id: &str, agent: &str, model: Option<String>) -> Self {
        Self::start_at(session_id, agent, model, Instant::now(), Utc::now())
    }

    pub fn start_at(
        session_id: &str,
        agent: &str,
        model: Option<String>,
        at: Instant,
        wall: DateTime<Utc>,
    ) -> Self {
        TurnMeter {
            id: None,
            session_id: session_id.to_string(),
            agent: agent.to_string(),
            model: model.filter(|m| !m.is_empty()),
            inclusive: input_counts_cache(agent),
            started_at: wall,
            t0: at,
            last: at,
            first_output: None,
            tools_open: HashSet::new(),
            tools_seen: HashSet::new(),
            tools_failed: HashSet::new(),
            tools: Busy::default(),
            wait: Busy::default(),
            usage: None,
            stats_tokens: None,
            cost: None,
            api_ms: None,
            model_calls: None,
            stop_reason: None,
            verdict: None,
            denied: 0,
            retries: 0,
            context: None,
            error: None,
            failing: false,
            stopped: false,
            timed_out: false,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The assistant message the turn writes: its row's id.
    pub fn set_message(&mut self, id: &str) {
        self.id = Some(id.to_string());
    }

    pub fn message(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub fn observe_at(&mut self, ev: &BridgeEvent, at: Instant) {
        self.last = at;
        match ev {
            BridgeEvent::MessageDelta { text } | BridgeEvent::Thinking { text } => {
                if !text.is_empty() {
                    self.output(at);
                }
            }
            BridgeEvent::ToolStart { tool_id, .. } => {
                self.output(at);
                self.tools_seen.insert(tool_id.clone());
                if self.tools_open.insert(tool_id.clone()) {
                    self.tools.begin(at);
                }
            }
            BridgeEvent::ToolEnd {
                tool_id, is_error, ..
            } => {
                self.tools_seen.insert(tool_id.clone());
                if self.tools_open.remove(tool_id) {
                    self.tools.end(at);
                }
                if *is_error {
                    self.tools_failed.insert(tool_id.clone());
                }
                // a tool's result is the agent getting on, whatever the result says
                self.failing = false;
            }
            BridgeEvent::Init { model, .. } => self.note_model(model),
            BridgeEvent::Cost {
                usage,
                cost_usd,
                model,
            } => {
                self.note_model(model);
                // a turn's cost event holds the whole turn (the chat flow keeps the last one too)
                self.usage = Tokens::from_usage(usage, self.inclusive);
                self.cost = Some(cost_usd.max(0.0));
            }
            BridgeEvent::TurnStats { detail } => self.note_stats(detail),
            BridgeEvent::Live { kind, .. } if kind == "retry" => self.retries += 1,
            BridgeEvent::Context { used, window } if *window > 0 => {
                self.context = Some(ContextUse {
                    used: *used,
                    window: *window,
                });
            }
            BridgeEvent::Error { error } => {
                self.error = Some(error.clone());
                self.failing = true;
            }
            BridgeEvent::LoginRequired { provider, .. } => {
                self.error = Some(format!("{provider} needs signing in"));
                self.failing = true;
            }
            _ => {}
        }
    }

    fn output(&mut self, at: Instant) {
        if self.first_output.is_none() {
            self.first_output = Some(at.saturating_duration_since(self.t0));
        }
        self.failing = false;
    }

    fn note_model(&mut self, m: &str) {
        if !m.is_empty() && m != "unknown" {
            self.model = Some(m.to_string());
        }
    }

    fn note_stats(&mut self, d: &Value) {
        let n = |k: &str| d.get(k).filter(|v| !v.is_null()).map(|v| count(Some(v)));
        if let Some(v) = n("api_ms") {
            self.api_ms = Some(v);
        }
        if let Some(v) = n("turns") {
            self.model_calls = Some(v as u32);
        }
        if let Some(s) = d.get("stop_reason").and_then(Value::as_str) {
            self.stop_reason = Some(s.to_string());
        }
        if let Some(b) = d.get("is_error").and_then(Value::as_bool) {
            self.verdict = Some(b);
        }
        if let Some(list) = d.get("denied").and_then(Value::as_array) {
            self.denied = list.len() as u32;
        }
        if let Some(models) = d.get("models").and_then(Value::as_array) {
            let mut sum: Option<Tokens> = None;
            for m in models {
                let g = |k: &str| count(m.get(k));
                if let Some(t) = Tokens::of(
                    g("input"),
                    g("output"),
                    g("cache_read"),
                    g("cache_write"),
                    self.inclusive,
                ) {
                    sum.get_or_insert_with(Tokens::default).add(&t);
                }
            }
            if sum.is_some() {
                self.stats_tokens = sum;
            }
        }
    }

    /// A permission prompt or a question to the user opened. Waits may overlap.
    pub fn wait_begin(&mut self, at: Instant) {
        self.wait.begin(at);
    }

    /// One the user answered (or that went away).
    pub fn wait_end(&mut self, at: Instant) {
        self.wait.end(at);
        // the answer is news from the turn: it is not quiet while the user is asked
        self.last = at;
    }

    /// The user stopped the turn.
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    /// It ran out of time.
    pub fn time_out(&mut self) {
        self.timed_out = true;
    }

    /// It ended before the agent got the request, for `why`.
    pub fn fail(&mut self, why: String) {
        self.error = Some(why);
        self.failing = true;
    }

    pub fn live(&self, now: Instant) -> LiveTurn {
        let elapsed = now.saturating_duration_since(self.t0);
        let wait = self.wait.at(now);
        LiveTurn {
            started_at: self.started_at,
            model: self.model.clone(),
            elapsed_ms: ms(elapsed),
            active_ms: ms(elapsed.saturating_sub(wait)),
            wait_ms: ms(wait),
            waiting: self.wait.open > 0,
            ttft_ms: self.first_output.map(ms),
            quiet_ms: ms(now.saturating_duration_since(self.last)),
            in_tool: !self.tools_open.is_empty(),
            tool_ms: ms(self.tools.at(now)),
            tool_calls: self.tools_seen.len() as u32,
            tool_errors: self.tools_failed.len() as u32,
            retries: self.retries,
        }
    }

    fn outcome(&self) -> Outcome {
        if self.stopped {
            Outcome::Stopped
        } else if self.timed_out {
            Outcome::Timeout
        } else if let Some(failed) = self.verdict {
            if failed {
                Outcome::Error
            } else {
                Outcome::Ok
            }
        } else if self.failing {
            Outcome::Error
        } else {
            Outcome::Ok
        }
    }

    /// The turn's row, as it ends at `at`.
    pub fn finish(mut self, at: Instant) -> TurnRecord {
        self.tools.close(at);
        self.wait.close(at);
        let took = at.saturating_duration_since(self.t0);
        let outcome = self.outcome();
        TurnRecord {
            id: self
                .id
                .take()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            session_id: self.session_id,
            source: Source::Live,
            agent: self.agent,
            model: self.model,
            started_at: self.started_at,
            ended_at: self.started_at + chrono::Duration::from_std(took).unwrap_or_default(),
            duration_ms: Some(ms(took)),
            wait_ms: Some(ms(self.wait.total)),
            ttft_ms: self.first_output.map(ms),
            api_ms: self.api_ms,
            tool_ms: Some(ms(self.tools.total)),
            model_calls: self.model_calls,
            tool_calls: self.tools_seen.len() as u32,
            tool_errors: self.tools_failed.len() as u32,
            denied: self.denied,
            retries: self.retries,
            tokens: self.stats_tokens.or(self.usage),
            cost_usd: self.cost,
            context: self.context,
            outcome: Some(outcome),
            stop_reason: self.stop_reason,
            error: if outcome == Outcome::Error {
                self.error
            } else {
                None
            },
        }
    }
}
