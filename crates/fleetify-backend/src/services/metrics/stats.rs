//! What a set of turns says: a session's, an agent's, a model's or the fleet's. Pure: the same
//! turns give the same figures.

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::meter::LiveTurn;
use super::record::{ContextUse, Outcome, Source, Tokens, TurnRecord};

/// How a measure spreads over turns. `n` is how many it is from: a 90th percentile of three turns
/// is not one, so it is worth showing from about ten.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Dist {
    pub n: usize,
    pub p50: f64,
    pub p90: f64,
    pub max: f64,
    pub mean: f64,
}

pub fn dist(xs: impl IntoIterator<Item = f64>) -> Option<Dist> {
    let mut v: Vec<f64> = xs.into_iter().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(Dist {
        n,
        p50: quantile(&v, 0.5),
        p90: quantile(&v, 0.9),
        max: v[n - 1],
        mean: v.iter().sum::<f64>() / n as f64,
    })
}

/// The `q` quantile of sorted values, between the two nearest ranks (the usual "type 7").
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    let h = (sorted.len() - 1) as f64 * q.clamp(0.0, 1.0);
    let (lo, hi) = (h.floor() as usize, h.ceil() as usize);
    sorted[lo] + (h - lo as f64) * (sorted[hi] - sorted[lo])
}

/// `k` of `n`, and the 95% Wilson score interval around it: how far the rate can be trusted,
/// given how few turns it is from. Ranked by `low`, 1 of 1 does not outrank 95 of 100.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rate {
    pub k: u64,
    pub n: u64,
    pub value: f64,
    pub low: f64,
    pub high: f64,
}

pub fn rate(k: u64, n: u64) -> Option<Rate> {
    if n == 0 {
        return None;
    }
    const Z: f64 = 1.959_963_985;
    let (nf, p) = (n as f64, k.min(n) as f64 / n as f64);
    let z2n = Z * Z / nf;
    let centre = (p + z2n / 2.0) / (1.0 + z2n);
    let half = Z * (p * (1.0 - p) / nf + z2n / (4.0 * nf)).sqrt() / (1.0 + z2n);
    Some(Rate {
        k,
        n,
        value: p,
        low: (centre - half).max(0.0),
        high: (centre + half).min(1.0),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Outcomes {
    pub ok: u32,
    pub error: u32,
    pub stopped: u32,
    pub timeout: u32,
    /// rebuilt turns whose end the messages do not tell
    pub unknown: u32,
}

/// What a set of finished turns says.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Summary {
    pub turns: u32,
    /// of them, measured as they ran; the rest were rebuilt from messages and know less
    pub measured: u32,
    pub outcomes: Outcomes,
    /// turns that ended well, of those whose end is known and was the agent's (a turn the user
    /// stopped is left out)
    pub success: Option<Rate>,
    /// active time per turn: wall time less waiting on the user
    pub turn_ms: Option<Dist>,
    /// time to the first output, process start included
    pub ttft_ms: Option<Dist>,
    pub active_ms: u64,
    pub wait_ms: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    /// tool calls that failed, of all of them
    pub tool_failure: Option<Rate>,
    pub tools_per_turn: Option<f64>,
    /// the share of active time with a tool call running (of the turns that measure it)
    pub tool_share: Option<f64>,
    /// over the turns that report tokens
    pub tokens: Option<Tokens>,
    /// the share of the prompt read from the cache
    pub cache_hit: Option<f64>,
    /// output tokens per second of the model's time
    pub output_tps: Option<f64>,
    pub cost_usd: Option<f64>,
    pub cost_per_turn: Option<f64>,
    pub denied: u64,
    pub retries: u64,
    /// how full the context window was at the end of the latest turn that says
    pub context: Option<ContextUse>,
    pub first_at: Option<DateTime<Utc>>,
    pub last_at: Option<DateTime<Utc>>,
}

/// How long the model took producing a turn: what the agent reports as its time in model
/// requests, else the active time less the time in tools.
fn model_ms(t: &TurnRecord) -> Option<u64> {
    t.api_ms
        .or_else(|| Some(t.active_ms()?.saturating_sub(t.tool_ms?)))
}

pub fn summarize<'a>(turns: impl IntoIterator<Item = &'a TurnRecord>) -> Summary {
    let mut s = Summary::default();
    let (mut turn_ms, mut ttft) = (Vec::new(), Vec::new());
    let mut tokens: Option<Tokens> = None;
    let (mut cost, mut costed) = (0.0, 0u32);
    let (mut out_tokens, mut out_ms) = (0u64, 0u64);
    let (mut in_tools, mut tool_base) = (0u64, 0u64);
    let mut context: Option<(DateTime<Utc>, ContextUse)> = None;
    for t in turns {
        s.turns += 1;
        if t.source == Source::Live {
            s.measured += 1;
        }
        match t.outcome {
            Some(Outcome::Ok) => s.outcomes.ok += 1,
            Some(Outcome::Error) => s.outcomes.error += 1,
            Some(Outcome::Stopped) => s.outcomes.stopped += 1,
            Some(Outcome::Timeout) => s.outcomes.timeout += 1,
            None => s.outcomes.unknown += 1,
        }
        if let Some(a) = t.active_ms() {
            turn_ms.push(a as f64);
            s.active_ms += a;
        }
        s.wait_ms += t.wait_ms.unwrap_or(0);
        if let Some(x) = t.ttft_ms {
            ttft.push(x as f64);
        }
        s.tool_calls += u64::from(t.tool_calls);
        s.tool_errors += u64::from(t.tool_errors.min(t.tool_calls));
        s.denied += u64::from(t.denied);
        s.retries += u64::from(t.retries);
        if let Some(k) = t.tokens {
            tokens.get_or_insert_with(Tokens::default).add(&k);
            if let Some(m) = model_ms(t).filter(|&m| m > 0 && k.output > 0) {
                out_tokens += k.output;
                out_ms += m;
            }
        }
        if let Some(c) = t.cost_usd {
            cost += c;
            costed += 1;
        }
        if let (Some(tm), Some(a)) = (t.tool_ms, t.active_ms()) {
            in_tools += tm.min(a);
            tool_base += a;
        }
        if let Some(c) = t.context {
            if context.is_none_or(|(at, _)| t.ended_at >= at) {
                context = Some((t.ended_at, c));
            }
        }
        s.first_at = Some(s.first_at.map_or(t.started_at, |f| f.min(t.started_at)));
        s.last_at = Some(s.last_at.map_or(t.ended_at, |l| l.max(t.ended_at)));
    }
    let o = &s.outcomes;
    s.success = rate(u64::from(o.ok), u64::from(o.ok + o.error + o.timeout));
    s.turn_ms = dist(turn_ms);
    s.ttft_ms = dist(ttft);
    s.tool_failure = rate(s.tool_errors, s.tool_calls);
    s.tools_per_turn = (s.turns > 0).then(|| s.tool_calls as f64 / f64::from(s.turns));
    s.tool_share = (tool_base > 0).then(|| in_tools as f64 / tool_base as f64);
    s.cache_hit = tokens
        .filter(|k| k.prompt() > 0)
        .map(|k| k.cache_read as f64 / k.prompt() as f64);
    s.tokens = tokens;
    // under a second of model time says nothing about its speed
    s.output_tps = (out_ms >= 1000).then(|| out_tokens as f64 * 1000.0 / out_ms as f64);
    s.cost_usd = (costed > 0).then_some(cost);
    s.cost_per_turn = (costed > 0).then(|| cost / f64::from(costed));
    s.context = context.map(|(_, c)| c);
    s
}

/// The fewest turns a usual time is taken from.
pub const BASELINE_MIN: usize = 5;
/// The most recent turns it is taken from, so it follows a session as its work changes.
pub const BASELINE_MAX: usize = 50;

/// How a turn running now compares with what is usual for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pace {
    /// what it is compared with: `session` (its own turns), `model` (the same agent and model
    /// across the fleet) or `agent` (the same agent)
    pub basis: &'static str,
    pub n: usize,
    /// the median active time of those turns
    pub usual_ms: f64,
    /// their 90th percentile: a turn past it is longer than nine in ten
    pub long_ms: f64,
    /// its active time so far over the usual: 1 is a usual turn, 3 is three times one
    pub ratio: f64,
}

/// The usual active time of a turn like `live`: from the session's own finished turns when it has
/// enough of them, else from those of the same agent and model across the fleet, else of the
/// same agent. Turns that failed or were stopped say nothing about how long a turn takes.
pub fn pace(
    live: &LiveTurn,
    agent: &str,
    own: &[&TurnRecord],
    fleet: &[&TurnRecord],
) -> Option<Pace> {
    let usable = |t: &&&TurnRecord| matches!(t.outcome, Some(Outcome::Ok) | None);
    let same_model =
        |t: &&&TurnRecord| t.agent == agent && live.model.is_some() && t.model == live.model;
    let same_agent = |t: &&&TurnRecord| t.agent == agent;
    let pick = |basis: &'static str, ts: Vec<&&TurnRecord>| -> Option<Pace> {
        let times: Vec<f64> = ts
            .iter()
            .rev()
            .filter_map(|t| t.active_ms())
            .take(BASELINE_MAX)
            .map(|a| a as f64)
            .collect();
        let d = dist(times).filter(|d| d.n >= BASELINE_MIN && d.p50 > 0.0)?;
        Some(Pace {
            basis,
            n: d.n,
            usual_ms: d.p50,
            long_ms: d.p90,
            ratio: live.active_ms as f64 / d.p50,
        })
    };
    pick("session", own.iter().filter(usable).collect())
        .or_else(|| {
            pick(
                "model",
                fleet.iter().filter(usable).filter(same_model).collect(),
            )
        })
        .or_else(|| {
            pick(
                "agent",
                fleet.iter().filter(usable).filter(same_agent).collect(),
            )
        })
}
