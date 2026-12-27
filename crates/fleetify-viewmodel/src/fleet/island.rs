//! What the island at the top of the map says: the fleet in numbers, and in
//! turn what the user should know now (`fleet-island.tsx`).

use std::collections::HashMap;

use fleetify_client::protocol::WindowStatus;

use super::feed::ago;
use super::layout::NodeState;
use crate::chat::orders::Context;
use crate::chat::{Live, LiveKind};
use crate::usage::{percent, provider_name, resets, window_name, Plan};

/// From here on a chat's context is nearly full, in percent.
const NEARLY_FULL: u64 = 80;
/// After so long a wait is one to hurry for. Milliseconds.
const LONG_WAIT: i64 = 10 * 60_000;
const LATELY: i64 = 60 * 60_000;

/// How many agents are in which state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub needs: usize,
    pub failed: usize,
    pub working: usize,
    pub done: usize,
}

impl Counts {
    pub fn of(states: impl IntoIterator<Item = NodeState>) -> Self {
        let mut counts = Self::default();
        for state in states {
            match state {
                NodeState::Needs => counts.needs += 1,
                NodeState::Failed => counts.failed += 1,
                NodeState::Working => counts.working += 1,
                NodeState::Done => counts.done += 1,
            }
        }
        counts
    }

    pub fn all(self) -> usize {
        self.needs + self.failed + self.working + self.done
    }

    /// The strong line: "3 running", or how many there are.
    pub fn headline(self) -> String {
        match (self.all(), self.working) {
            (0, _) => "No agents yet".to_owned(),
            (_, working @ 1..) => format!("{working} running"),
            (1, 0) => "1 agent".to_owned(),
            (all, 0) => format!("{all} agents"),
        }
    }

    /// The line under it while none waits for the user or failed.
    pub fn quiet_line(self) -> String {
        match self.all() {
            0 => "Start one from the composer".to_owned(),
            all if self.working > 0 => format!("{all} in the fleet"),
            all if self.done == all => "All done".to_owned(),
            _ => "All quiet".to_owned(),
        }
    }

    pub fn needs_you(self) -> String {
        let s = if self.needs == 1 { "s" } else { "" };
        format!("{} need{s} you", self.needs)
    }

    /// All of it, in words.
    pub fn whole(self) -> String {
        let all = self.all();
        let s = if all == 1 { "" } else { "s" };
        format!(
            "{all} agent{s} in the fleet · {} running, {} need you, {} failed, {} done",
            self.working, self.needs, self.failed, self.done
        )
    }
}

/// An agent as the island looks at it. Times are Unix milliseconds.
pub struct Agent<'a> {
    pub title: &'a str,
    pub state: NodeState,
    /// When its last message came, or it was made.
    pub at: Option<i64>,
    /// When the user last asked it something.
    pub asked_at: Option<i64>,
    pub live: Option<&'a Live>,
    pub context: Option<Context>,
}

/// Something the user should know now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    /// What it is about: a fact that only changed its number is the same one.
    pub key: String,
    pub mark: Mark,
    pub value: String,
    pub label: String,
    /// It needs care, so it comes first and stays longer.
    pub is_urgent: bool,
}

/// The small mark beside a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A share, in percent, and how close to its end that is.
    Share(u32, WindowStatus),
    Retry,
    Wait,
    Run,
    Done,
}

/// What the user should know at `now`: what needs care first. `clock` writes a
/// time as the user's clock has it: "Thu 14:30".
pub fn facts(
    agents: &[Agent],
    plans: &[Plan],
    now: i64,
    clock: &dyn Fn(i64) -> String,
) -> Vec<Fact> {
    let mut facts = window_facts(plans, now, clock);
    facts.extend(retries(agents));
    facts.extend(full_context(agents));
    facts.extend(oldest_wait(agents, now));
    let lately = |agent: &&Agent| {
        let is_done = agent.state == NodeState::Done;
        is_done && agent.at.is_some_and(|at| now - at < LATELY)
    };
    let finished = agents.iter().filter(lately).count();
    if finished > 0 {
        facts.push(Fact {
            key: "done".to_owned(),
            mark: Mark::Done,
            value: finished.to_string(),
            label: "finished · last hour".to_owned(),
            is_urgent: false,
        });
    }
    let running = agents.iter().filter(|a| a.state == NodeState::Working);
    let running = running.filter_map(|agent| agent.asked_at);
    if let Some(since) = running.min() {
        facts.push(Fact {
            key: "run".to_owned(),
            mark: Mark::Run,
            value: ago(now, since),
            label: "longest run".to_owned(),
            is_urgent: false,
        });
    }
    facts.sort_by_key(|fact| !fact.is_urgent);
    facts
}

fn window_facts(plans: &[Plan], now: i64, clock: &dyn Fn(i64) -> String) -> Vec<Fact> {
    let windows = plans.iter().flat_map(|plan| {
        let windows = plan.windows.iter();
        windows.map(move |window| (plan, window))
    });
    windows
        .filter(|(_, window)| window.id != "overage")
        .filter_map(|(plan, window)| {
            let share = percent(window.used?);
            let is_urgent = window.status != WindowStatus::Ok;
            let more = match window.resets_at {
                _ if is_urgent => " · see what uses it".to_owned(),
                Some(at) => format!(" · resets {}", resets(at, now, clock)),
                None => String::new(),
            };
            Some(Fact {
                key: format!("{}:{}:{}", plan.provider, plan.account, window.id),
                mark: Mark::Share(share, window.status),
                value: match window.status {
                    WindowStatus::Limited => "Limit".to_owned(),
                    _ => format!("{share}%"),
                },
                label: format!("{}{more}", window_name(window)),
                is_urgent,
            })
        })
        .collect()
}

/// The agents whose model doesn't answer at once.
fn retries(agents: &[Agent]) -> Option<Fact> {
    let working = agents.iter().filter(|a| a.state == NodeState::Working);
    let mut troubled = working.filter_map(|agent| {
        let live = agent.live?;
        // Another model, or a chat that couldn't be made shorter, is no retry.
        let LiveKind::Retry(attempt) = live.kind else {
            return None;
        };
        Some((agent, attempt))
    });
    let (first, attempt) = troubled.next()?;
    let more = troubled.count();
    let (value, label) = match (more, attempt) {
        (1.., _) => (
            format!("{} retrying", more + 1),
            "agents hit API trouble".to_owned(),
        ),
        (0, Some((attempt, most))) => (format!("Retry {attempt}/{most}"), first.title.to_owned()),
        (0, None) => ("Retrying".to_owned(), first.title.to_owned()),
    };
    Some(Fact {
        key: "retry".to_owned(),
        mark: Mark::Retry,
        value,
        label,
        is_urgent: true,
    })
}

fn full_context(agents: &[Agent]) -> Option<Fact> {
    let working = agents.iter().filter(|a| a.state == NodeState::Working);
    let full = working.filter_map(|agent| {
        let share = agent.context?.percent().min(100);
        (share >= NEARLY_FULL).then_some(share)
    });
    let full: Vec<_> = full.collect();
    let fullest = full.iter().max()?;
    Some(Fact {
        key: "context".to_owned(),
        mark: Mark::Share(*fullest as u32, WindowStatus::Warning),
        value: full.len().to_string(),
        label: "near the context limit".to_owned(),
        is_urgent: true,
    })
}

fn oldest_wait(agents: &[Agent], now: i64) -> Option<Fact> {
    let waiting = agents.iter().filter(|a| a.state == NodeState::Needs);
    let since = waiting.filter_map(|agent| agent.at).min()?;
    Some(Fact {
        key: "wait".to_owned(),
        mark: Mark::Wait,
        value: ago(now, since),
        label: "oldest wait".to_owned(),
        is_urgent: now - since > LONG_WAIT,
    })
}

/// A plan's window came near its end, or reached it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub is_limit: bool,
}

/// Watches the plans' windows.
#[derive(Debug, Default)]
pub struct WindowWatch {
    /// How each stood when it was last looked at. `None` before the first look:
    /// how they are then is no news.
    seen: Option<HashMap<String, WindowStatus>>,
}

impl WindowWatch {
    /// What is new about `plans` since the last look. The first one with any
    /// tells nothing: it isn't known at once how the agents are paid for.
    pub fn look(&mut self, plans: &[Plan], now: i64, clock: &dyn Fn(i64) -> String) -> Vec<Notice> {
        if plans.is_empty() {
            return Vec::new();
        }
        let is_first = self.seen.is_none();
        let seen = self.seen.get_or_insert_default();
        let mut news = Vec::new();
        for plan in plans {
            for window in &plan.windows {
                let key = format!("{}:{}:{}", plan.provider, plan.account, window.id);
                let was = seen.insert(key, window.status);
                let is_limit = window.status == WindowStatus::Limited;
                if is_first || window.status == WindowStatus::Ok || was == Some(window.status) {
                    continue;
                }
                let how = match window.used {
                    _ if is_limit => " reached".to_owned(),
                    Some(used) => format!(" at {}%", percent(used)),
                    None => String::new(),
                };
                let until = window.resets_at.map(|at| resets(at, now, clock));
                let until = until.map(|until| format!(" · resets {until}"));
                let text = format!(
                    "{} {} limit{how}{}",
                    provider_name(&plan.provider),
                    window_name(window).to_lowercase(),
                    until.unwrap_or_default(),
                );
                news.push(Notice { text, is_limit });
            }
        }
        news
    }
}
