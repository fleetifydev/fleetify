//! How the agents perform, in the control centre's words (`fleet-perf.tsx`).
//!
//! Figures, not verdicts: a rate says of how many turns it is, and gives a
//! range where those are few; the usual time is the median with the time that
//! nine turns in ten stay under, and never an average that a single stuck turn
//! can drag.

use fleetify_client::protocol::{
    LiveTurn, Pace, PaceBasis, Rate, SessionMetrics, Spread, TurnSummary,
};

use super::super::face::{short, span, QUIET};
use super::{counted, Block, Fact, Label, Part, PartKind, Share, Stat, Text, Tone, Took};

/// How far back the figures go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Since {
    Day,
    #[default]
    Week,
    Month,
    Ever,
}

impl Since {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Ever];

    /// As the backend takes it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Ever => "all",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Ever => "All time",
        }
    }

    pub(super) fn chip(self) -> String {
        match self {
            Self::Ever => self.name().to_owned(),
            _ => format!("Last {}", self.name()),
        }
    }
}

fn percent(share: f64) -> String {
    format!("{}%", (share * 100.0).round())
}

/// A stretch of time, in days where it is long: "42s", "3h 10m", "2d 4h".
fn stretch(ms: u64) -> String {
    match ms / 3_600_000 {
        hours @ 48.. => format!("{}d {}h", hours / 24, hours % 24),
        _ => span(ms as f64),
    }
}

/// A group's figures in one line.
pub(super) fn line(summary: &TurnSummary) -> String {
    let success = summary.success.as_ref();
    let parts = [
        Some(counted(summary.turns as usize, "turn")),
        success.map(|rate| format!("{} succeeded", percent(rate.value))),
        summary.turn_ms.map(|t| format!("usually {}", span(t.p50))),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// A turn that runs, at a moment.
#[derive(Debug, Clone, Copy)]
pub(super) struct Running<'a> {
    pub live: &'a LiveTurn,
    pub pace: Option<&'a Pace>,
    /// How long ago the figures were read, ms: the turn went on since.
    pub gone: f64,
}

impl<'a> Running<'a> {
    pub fn of(metrics: &'a SessionMetrics, gone: f64) -> Option<Self> {
        Some(Self {
            live: metrics.live.as_ref()?,
            pace: metrics.pace.as_ref(),
            gone,
        })
    }

    fn active(&self) -> f64 {
        self.live.active_ms + if self.live.waiting { 0.0 } else { self.gone }
    }

    fn quiet(&self) -> f64 {
        match self.live.in_tool || self.live.waiting {
            true => 0.0,
            false => self.live.quiet_ms + self.gone,
        }
    }

    /// How many times its usual time it runs. 0 where that isn't known.
    pub fn ratio(&self) -> f64 {
        self.pace.map_or(0.0, |pace| self.active() / pace.usual_ms)
    }

    pub fn is_slow(&self) -> bool {
        let is_over = |pace: &Pace| self.active() > pace.long_ms;
        self.quiet() >= QUIET || self.pace.is_some_and(is_over)
    }

    pub fn line(&self) -> String {
        if self.quiet() >= QUIET {
            return format!("Nothing from it for {}", span(self.quiet()));
        }
        let active = span(self.active());
        let Some(pace) = self.pace else {
            return format!("{active} into its turn");
        };
        let usual = span(pace.usual_ms);
        match self.ratio() {
            ratio if ratio < 1.0 => format!("{active}, within its usual {usual}"),
            ratio if ratio < 1.5 => format!("{active}, past its usual {usual}"),
            ratio if ratio < 10.0 => format!("{active}, {ratio:.1}× its usual"),
            ratio => format!("{active}, {}× its usual", ratio.round()),
        }
    }

    /// How far it is, against what is usual for it and where that comes from.
    pub fn detail(&self, model: &str) -> Block {
        let live = self.live;
        let is_at = match (live.waiting, live.in_tool) {
            (true, _) => "waiting on you",
            (false, true) => "in a tool",
            (false, false) => "at work",
        };
        let active = self.active();
        let long = self
            .pace
            .map_or(0.0, |pace| (pace.long_ms * 1.15).max(pace.usual_ms * 1.5));
        let scale = long.max(active).max(1.0);
        let is_slow = self.is_slow();
        let mut blocks = vec![
            Block::Pace {
                at: active / scale,
                usual: self.pace.map(|pace| pace.usual_ms / scale),
                long: self.pace.map(|pace| pace.long_ms / scale),
                is_slow,
            },
            Block::Text {
                text: self.line(),
                look: if is_slow { Text::Warning } else { Text::Plain },
            },
        ];
        if let Some(pace) = self.pace {
            let turns = pace.n;
            let from = match pace.basis {
                PaceBasis::Session => format!("{turns} of its own turns"),
                PaceBasis::Model => {
                    let model = if model.is_empty() { "its model" } else { model };
                    format!("{turns} turns of {model} across the fleet")
                }
                PaceBasis::Agent => format!("{turns} turns of its agent across the fleet"),
            };
            blocks.push(Block::dim(format!(
                "Usually {}, 9 in 10 under {}: from {from}.",
                span(pace.usual_ms),
                span(pace.long_ms),
            )));
        }
        let waits = live.wait_ms + if live.waiting { self.gone } else { 0.0 };
        let first = live.ttft_ms;
        let facts = [
            first.map(|first| Fact::new(format!("first word after {}", span(first)))),
            some(live.tool_calls).map(|n| Fact::new(counted(n, "tool call"))),
            some(live.tool_errors).map(|n| Fact::bad(format!("{n} failed"))),
            some(live.retries).map(|n| Fact::new(retries(n))),
            (live.wait_ms > 0.0).then(|| Fact::new(format!("{} waiting on you", span(waits)))),
        ];
        blocks.extend(Block::facts(facts.into_iter().flatten()));
        let mut label = Label::new("This turn").note(is_at);
        if is_slow {
            label.tone = Tone::Warning;
        }
        Block::Part(Part::new(PartKind::Tight, label, blocks))
    }
}

fn some(count: u64) -> Option<usize> {
    usize::try_from(count).ok().filter(|count| *count > 0)
}

fn retries(count: usize) -> String {
    match count {
        1 => "1 retry".to_owned(),
        _ => format!("{count} retries"),
    }
}

/// A session's figures over every turn it had.
pub(super) fn session(metrics: &SessionMetrics) -> Option<Block> {
    let summary = &metrics.summary;
    if summary.turns == 0 {
        return None;
    }
    let success = summary.success.as_ref();
    let writes = summary.output_tps.filter(|rate| *rate > 0.0);
    let errors = some(summary.tool_errors).filter(|_| summary.tool_failure.is_some());
    let facts = [
        success.map(|rate| Fact::new(format!("{} succeeded", percent(rate.value)))),
        summary
            .turn_ms
            .map(|turn| Fact::new(format!("usually {}", span(turn.p50)))),
        summary
            .ttft_ms
            .map(|first| Fact::new(format!("first word {}", span(first.p50)))),
        writes.map(|rate| Fact::new(format!("{} tokens/s", rate.round()))),
        summary
            .cache_hit
            .map(|share| Fact::new(format!("{} from cache", percent(share)))),
        errors.map(|n| Fact::bad(format!("{n} of {} tools failed", summary.tool_calls))),
    ];
    let mut label = Label::new("How it performs").note(counted(summary.turns as usize, "turn"));
    let failed = summary.outcomes.error + summary.outcomes.timeout;
    if failed > 0 {
        label = label.bad_note(format!("{failed} failed"));
    }
    let facts = Block::facts(facts.into_iter().flatten());
    let part = Part::new(PartKind::Tight, label, facts.into_iter().collect());
    Some(Block::Part(part))
}

/// The time that nine in ten stay under, where there are enough to say so.
fn most(spread: &Spread) -> String {
    match spread.n {
        10.. => format!("9 in 10 under {}", span(spread.p90)),
        _ => format!("longest {}", span(spread.max)),
    }
}

fn likely(rate: &Rate, what: &str) -> String {
    format!(
        "{} of {} {what}. With this many, the true rate is likely between {} and {}.",
        rate.k,
        rate.n,
        percent(rate.low),
        percent(rate.high)
    )
}

/// A group of turns: the fleet's, an agent's or a model's.
pub(super) fn group(summary: &TurnSummary, note: String) -> Vec<Block> {
    if summary.turns == 0 {
        let none = "No turn ended in this window. Pick a longer one.";
        return vec![Block::dim(none)];
    }
    let mut blocks = vec![Block::Stats(stats(summary, note))];
    blocks.extend(split(summary));
    blocks.extend(ends(summary));
    blocks
}

fn stats(summary: &TurnSummary, note: String) -> Vec<Stat> {
    const NONE: &str = "—";
    let failed = summary.outcomes.error + summary.outcomes.timeout;
    let turns = Stat::new("Turns", summary.turns.to_string(), note);
    let succeeded = match &summary.success {
        None => Stat::new("Succeeded", NONE, "no turn ended yet"),
        Some(rate) => {
            let note = match failed {
                _ if rate.n < 20 => {
                    format!("{}–{} likely", percent(rate.low), percent(rate.high))
                }
                0 => "none failed".to_owned(),
                failed => format!("{failed} failed"),
            };
            Stat {
                title: Some(likely(rate, "turns ended well")),
                tone: Tone::warning_if(rate.value < 0.9),
                ..Stat::new("Succeeded", percent(rate.value), note)
            }
        }
    };
    let time = |name, spread: &Option<Spread>, none: &str| match spread {
        Some(spread) => Stat::new(name, span(spread.p50), most(spread)),
        None => Stat::new(name, NONE, none),
    };
    let tools = match summary.tools_per_turn {
        Some(tools) if tools < 10.0 => format!("{tools:.1}"),
        Some(tools) => format!("{tools:.0}"),
        None => NONE.to_owned(),
    };
    let tools = match &summary.tool_failure {
        None => Stat::new("Tools a turn", tools, "none called"),
        Some(rate) => {
            let note = format!(
                "{} of {} failed",
                percent(rate.value),
                short(summary.tool_calls)
            );
            Stat {
                title: Some(likely(rate, "tool calls failed")),
                tone: Tone::warning_if(rate.value >= 0.1),
                ..Stat::new("Tools a turn", tools, note)
            }
        }
    };
    let cached = summary.cache_hit.map_or_else(|| NONE.to_owned(), percent);
    let tokens = match summary.tokens.map_or(0, |tokens| tokens.total()) {
        0 => "no tokens counted".to_owned(),
        total => format!("{} tokens", short(total)),
    };
    vec![
        turns,
        succeeded,
        time("Usual turn", &summary.turn_ms, "no time measured"),
        time("First word", &summary.ttft_ms, "from new turns"),
        tools,
        Stat::new("From cache", cached, tokens),
    ]
}

/// Where the time went.
fn split(summary: &TurnSummary) -> Option<Block> {
    let whole = summary.active_ms + summary.wait_ms;
    if whole < 1000 {
        return None;
    }
    let share = summary.tool_share;
    let tools = share.map_or(0.0, |share| (summary.active_ms as f64 * share).round());
    let tools = (tools.max(0.0) as u64).min(summary.active_ms);
    let model = if share.is_some() {
        "Thinking and writing"
    } else {
        "At work"
    };
    let parts = [
        (Took::Model, model, summary.active_ms - tools),
        (Took::Tools, "In tools", tools),
        (Took::Waiting, "Waiting on you", summary.wait_ms),
    ];
    let parts = parts.into_iter().filter(|(.., ms)| *ms > 0);
    let shares = parts.map(|(by, name, ms)| Share {
        by,
        name,
        share: ms as f64 / whole as f64,
        time: stretch(ms),
    });
    let label = Label::new("Where the time went").note(stretch(whole));
    let split = Block::Split(shares.collect());
    let part = Part::new(PartKind::Split, label, vec![split]);
    Some(Block::Part(part))
}

/// How its turns ended, and what else there is to say.
fn ends(summary: &TurnSummary) -> Option<Block> {
    let outcomes = summary.outcomes;
    let some = |count: u32| Some(count).filter(|count| *count > 0);
    let writes = summary.output_tps.filter(|rate| *rate > 0.0);
    let (measured, turns) = (summary.measured, summary.turns);
    let facts = [
        some(outcomes.error).map(|n| Fact::bad(counted(n as usize, "error"))),
        some(outcomes.timeout).map(|n| Fact::bad(format!("{n} timed out"))),
        some(outcomes.stopped).map(|n| Fact::new(format!("{n} stopped by you"))),
        writes.map(|rate| Fact::new(format!("writes {} tokens/s", rate.round()))),
        self::some(summary.retries).map(|n| Fact::new(retries(n))),
        self::some(summary.denied).map(|n| Fact::new(format!("{n} denied"))),
        some(measured)
            .filter(|measured| *measured < turns)
            .map(|measured| Fact::new(format!("{measured} of {turns} timed as they ran"))),
    ];
    Block::facts(facts.into_iter().flatten())
}
