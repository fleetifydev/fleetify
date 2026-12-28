//! How each agent is paid for, and how much of its plan it has used
//! (`usage-store.ts`).
//!
//! Most agents run on a subscription: its price is flat, and what runs out are
//! the plan's windows (five hours, a week). They are the account's, so every
//! session on one account shares them. An agent tells them as it runs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use fleetify_client::protocol::{
    AgentAccount, AgentSetup, Billing, PlanWindow, RoutedTurn, Session, SetupServer, TurnReport,
    WindowStatus,
};
use serde::{Deserialize, Serialize};

use crate::agents::models::AUTO;
use crate::js;
use crate::observe::Snapshot;

/// What is known of the agents' accounts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// What their agents told as they ran.
    accounts: Vec<AccountUse>,
    /// What they told before it was known which account they run on. It goes to
    /// that one once it is.
    assumed: Vec<AccountUse>,
    /// What each session's agent said of it.
    sessions: HashMap<String, Told>,
    /// What each agent's own program says of its accounts.
    listed: Vec<AgentAccount>,
    /// How each session's agent runs, by the session's ID.
    runs: Runs,
}

/// Of many sessions, so it is shared.
pub type Runs = Arc<BTreeMap<String, Run>>;

/// How many of a session's turns are kept.
const TURNS: usize = 10;

/// What a session's agent said of how it runs. It is kept from one launch to
/// the next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub setup: Option<Setup>,
    /// How its last turns went, the latest last.
    pub turns: Vec<TurnReport>,
    /// How full its chat was after the last answer.
    pub held: Option<Held>,
    /// What its last turn was routed to, for one on "Auto".
    pub routed: Option<RoutedTurn>,
}

/// How many tokens a chat holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub tokens: u64,
    /// Of how many, where the agent said that.
    pub most: Option<u64>,
}

/// What an agent started with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// When it did, in Unix milliseconds.
    pub at: i64,
    /// Of its program.
    pub version: Option<String>,
    pub permission_mode: Option<String>,
    pub servers: Vec<SetupServer>,
    /// How many of each it has.
    pub tools: usize,
    pub skills: usize,
    pub plugins: usize,
    pub agents: usize,
}

/// How much of an account's plan is used. It is kept from one launch to the
/// next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUse {
    /// The agent as its events name it (`claude`, `codex`).
    pub provider: String,
    pub account: String,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub windows: Vec<PlanWindow>,
}

#[derive(Debug, Clone, PartialEq)]
struct Told {
    billing: Option<Billing>,
    /// Its agent and account at that time.
    account: Key,
    /// It wasn't known yet which account is the agent's default one.
    is_assumed: bool,
}

type Key = (String, String);

/// What an agent tells of its account.
pub(crate) struct Report {
    pub provider: Option<String>,
    pub billing: Option<Billing>,
    pub plan: Option<String>,
    pub windows: Vec<PlanWindow>,
}

/// A subscription that sessions run on, with its windows as they are now, the
/// shortest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub provider: String,
    pub account: String,
    /// What the plan is called.
    pub plan: Option<String>,
    pub windows: Vec<PlanWindow>,
}

impl Plan {
    /// The window that says most: one that ran out, else the most used.
    pub fn tightest(&self) -> Option<&PlanWindow> {
        tightest(&self.windows)
    }
}

/// What a session's use reads as.
#[derive(Debug, Clone, PartialEq)]
pub struct UseLine {
    pub text: String,
    /// What it means, for its tooltip.
    pub title: String,
    /// How near its plan's window is to its end.
    pub status: WindowStatus,
}

/// An agent's account and the sessions that run on it.
pub struct Account<'a> {
    pub provider: String,
    pub account: String,
    /// What the agent's program says of it. `None` until it is asked.
    pub listed: Option<&'a AgentAccount>,
    pub billing: Option<&'a Billing>,
    pub plan: Option<String>,
    /// As they are now, the shortest first.
    pub windows: Vec<PlanWindow>,
    pub sessions: Vec<&'a Session>,
}

/// It changes seldom, so it changes whole.
impl Snapshot for Usage {
    type Change = Self;

    fn changes_to(&self, next: &Self) -> Vec<Self> {
        if self == next {
            Vec::new()
        } else {
            vec![next.clone()]
        }
    }

    fn apply(&mut self, change: Self) {
        *self = change;
    }
}

impl Usage {
    /// What to keep until the next launch.
    pub fn accounts(&self) -> &[AccountUse] {
        &self.accounts
    }

    /// Takes back what was kept, but for accounts that told something since.
    pub(crate) fn restore(&mut self, kept: Vec<AccountUse>) {
        for account in kept {
            let is_known = |known: &AccountUse| {
                known.provider == account.provider && known.account == account.account
            };
            if !self.accounts.iter().any(is_known) {
                self.accounts.push(account);
            }
        }
    }

    pub fn runs(&self) -> &Runs {
        &self.runs
    }

    pub fn run(&self, session: &str) -> Option<&Run> {
        self.runs.get(session)
    }

    /// Takes back what was kept, but for sessions whose agent said something
    /// since.
    pub(crate) fn restore_runs(&mut self, kept: Runs) {
        let said = std::mem::replace(&mut self.runs, kept);
        if !said.is_empty() {
            let runs = Arc::make_mut(&mut self.runs);
            runs.extend(said.iter().map(|(id, run)| (id.clone(), run.clone())));
        }
    }

    /// Forgets the runs of sessions that aren't there any more. Whether there
    /// were any.
    pub(crate) fn keep_runs(&mut self, is_there: impl Fn(&str) -> bool) -> bool {
        let is_stale = self.runs.keys().any(|id| !is_there(id));
        if is_stale {
            Arc::make_mut(&mut self.runs).retain(|id, _| is_there(id));
        }
        is_stale
    }

    /// Takes in what the agent of `session` started with, at `now`.
    pub(crate) fn set_up(&mut self, session: &str, setup: AgentSetup, now: i64) {
        let runs = Arc::make_mut(&mut self.runs);
        runs.entry(session.to_owned()).or_default().setup = Some(Setup {
            at: now,
            version: setup.version,
            permission_mode: setup.permission_mode,
            servers: setup.mcp,
            tools: setup.tools.len(),
            skills: setup.skills.len(),
            plugins: setup.plugins.len(),
            agents: setup.agents.len(),
        });
    }

    /// Notes how full the chat of `session` is. Whether that is new.
    pub(crate) fn hold(&mut self, session: &str, held: Held) -> bool {
        if self.run(session).and_then(|run| run.held) == Some(held) {
            return false;
        }
        let runs = Arc::make_mut(&mut self.runs);
        runs.entry(session.to_owned()).or_default().held = Some(held);
        true
    }

    /// How full the chat of `session` was when that was known last.
    pub fn held(&self, session: &str) -> Held {
        let run = self.run(session);
        run.and_then(|run| run.held).unwrap_or_default()
    }

    /// Takes in what a turn of `session` runs with.
    pub(crate) fn route(&mut self, session: &str, turn: RoutedTurn) {
        if turn.agent.is_empty() || turn.model.is_empty() {
            return;
        }
        let runs = Arc::make_mut(&mut self.runs);
        runs.entry(session.to_owned()).or_default().routed = Some(turn);
    }

    /// What the last turn of `session` ran with, while it is on "Auto".
    pub fn routed(&self, session: &Session) -> Option<&RoutedTurn> {
        let run = self.run(&session.id).filter(|_| session.tool == AUTO);
        run.and_then(|run| run.routed.as_ref())
    }

    /// Takes in how a turn of `session` went.
    pub(crate) fn add_turn(&mut self, session: &str, turn: TurnReport) {
        let runs = Arc::make_mut(&mut self.runs);
        let turns = &mut runs.entry(session.to_owned()).or_default().turns;
        turns.push(turn);
        let old = turns.len().saturating_sub(TURNS);
        turns.drain(..old);
    }

    /// The accounts as the agents' programs describe them.
    pub(crate) fn list(&mut self, accounts: Vec<AgentAccount>) {
        if accounts.is_empty() {
            return;
        }
        self.listed = accounts;
        for told in self.sessions.values_mut().filter(|told| told.is_assumed) {
            told.is_assumed = false;
            told.account.1 = default_of(&self.listed, &told.account.0);
        }
        for mut told in std::mem::take(&mut self.assumed) {
            told.account = default_of(&self.listed, &told.provider);
            take_in(&mut self.accounts, told);
        }
    }

    /// Takes in what the agent of `session` said.
    pub(crate) fn report(&mut self, session: &Session, report: Report) {
        let provider = report.provider;
        let provider = provider.unwrap_or_else(|| provider_of(&session.tool).to_owned());
        let account = self.account_of(session, &provider);
        let is_assumed = self.listed.is_empty() && own_account(session).is_none();
        let told = self.sessions.entry(session.id.clone()).or_insert(Told {
            billing: None,
            account: (provider.clone(), account.clone()),
            is_assumed,
        });
        told.account = (provider.clone(), account.clone());
        told.is_assumed = is_assumed;
        let is_known = |billing: &Billing| !matches!(billing, Billing::Other(_));
        if let Some(billing) = report.billing.filter(is_known) {
            told.billing = Some(billing);
        }
        let accounts = if is_assumed {
            &mut self.assumed
        } else {
            &mut self.accounts
        };
        let told = AccountUse {
            provider,
            account,
            plan: report.plan,
            windows: report.windows,
        };
        take_in(accounts, told);
    }

    /// The account `session` runs on: its own, or the agent's default one.
    fn account_of(&self, session: &Session, provider: &str) -> String {
        let own = own_account(session).map(str::to_owned);
        own.unwrap_or_else(|| default_of(&self.listed, provider))
    }

    fn key_of(&self, session: &Session) -> Key {
        if let Some(told) = self.sessions.get(&session.id) {
            return told.account.clone();
        }
        let provider = provider_of(&session.tool);
        (provider.to_owned(), self.account_of(session, provider))
    }

    /// How a session is paid for: what its agent said, else what the agent's
    /// program says of its account. `None` while that isn't known.
    pub fn billing(&self, session: &Session) -> Option<&Billing> {
        let told = self.sessions.get(&session.id);
        told.and_then(|told| told.billing.as_ref()).or_else(|| {
            let listed = self.listed_as(&self.key_of(session))?;
            listed.auth.as_ref()?.billing.as_ref()
        })
    }

    fn listed_as(&self, (provider, account): &Key) -> Option<&AgentAccount> {
        let mut listed = self.listed.iter();
        listed.find(|a| a.provider == *provider && a.account == *account)
    }

    /// An account's plan and its windows at `now`, the shortest first.
    fn plan_of(&self, key: &Key, now: i64) -> (Option<String>, Vec<PlanWindow>) {
        let (provider, account) = key;
        let mut told = self.assumed.iter().chain(&self.accounts);
        let told = told.find(|a| a.provider == *provider && a.account == *account);
        let listed = self.listed_as(key).and_then(|listed| listed.auth.as_ref());
        let plan = told.and_then(|told| told.plan.clone());
        let plan = plan.or_else(|| listed.and_then(|auth| auth.plan.clone()));
        let windows = told.map_or(&[][..], |told| &told.windows);
        let mut windows: Vec<_> = windows.iter().map(|w| as_of(w, now)).collect();
        windows.sort_by_key(|window| window.minutes.unwrap_or(0));
        (plan, windows)
    }

    /// The plan of the account that `session` runs on, and its windows at `now`.
    pub(crate) fn plan_behind(
        &self,
        session: &Session,
        now: i64,
    ) -> (Option<String>, Vec<PlanWindow>) {
        self.plan_of(&self.key_of(session), now)
    }

    /// What `sessions` cost of those that are paid for by use, in dollars.
    pub fn paid<'a>(&self, sessions: impl IntoIterator<Item = &'a Session>) -> f64 {
        let is_paid = |session: &&Session| self.billing(session) == Some(&Billing::Api);
        let paid = sessions.into_iter().filter(is_paid);
        paid.map(|session| session.budget_used).sum()
    }

    /// The agents' accounts: those that their programs list, then what others
    /// `sessions` run on.
    pub fn accounts_of<'a>(&'a self, sessions: &[&'a Session], now: i64) -> Vec<Account<'a>> {
        let listed = self.listed.iter();
        let mut keys: Vec<Key> = listed
            .map(|listed| (listed.provider.clone(), listed.account.clone()))
            .collect();
        for session in sessions {
            let key = self.key_of(session);
            if matches!(key.0.as_str(), "claude" | "codex") && !keys.contains(&key) {
                keys.push(key);
            }
        }
        let accounts = keys.into_iter().map(|key| {
            let its = sessions.iter().copied();
            let its: Vec<_> = its.filter(|s| self.key_of(s) == key).collect();
            let listed = self.listed_as(&key);
            let billing = listed.and_then(|listed| listed.auth.as_ref()?.billing.as_ref());
            let billing = billing.or_else(|| its.iter().find_map(|s| self.billing(s)));
            let (plan, windows) = self.plan_of(&key, now);
            Account {
                provider: key.0,
                account: key.1,
                listed,
                billing,
                plan,
                windows,
                sessions: its,
            }
        });
        accounts.collect()
    }

    /// What a session's use reads as, in a word: the tightest window of its
    /// plan, or what it cost. Empty while there is nothing to say.
    pub fn line(&self, session: &Session, now: i64) -> String {
        let cost = session.budget_used;
        match self.billing(session) {
            Some(Billing::Subscription) => {
                let (plan, windows) = self.plan_of(&self.key_of(session), now);
                let Some(window) = tightest(&windows) else {
                    return plan.map_or_else(|| "Subscription".to_owned(), |plan| plan_name(&plan));
                };
                let name = window_name(window);
                match (&window.status, window.used) {
                    (WindowStatus::Limited, _) => format!("{name} limit reached"),
                    (_, None) => format!("{name} ok"),
                    (_, Some(used)) => format!("{name} {}%", percent(used)),
                }
            }
            _ if cost <= 0.0 => String::new(),
            Some(Billing::Api) => format!("${cost:.2}"),
            // At the API's prices, as it isn't known what the user pays.
            _ => format!("≈${cost:.2} API value"),
        }
    }

    /// The same with what it means, for a session whose payment is known.
    /// `clock` writes a time as the user's clock has it.
    pub fn use_of(
        &self,
        session: &Session,
        now: i64,
        clock: &dyn Fn(i64) -> String,
    ) -> Option<UseLine> {
        let billing = self.billing(session)?;
        let text = self.line(session, now);
        if text.is_empty() {
            return None;
        }
        match billing {
            Billing::Subscription => {}
            Billing::Api => {
                return Some(UseLine {
                    text,
                    title: "Paid per use, on an API key".to_owned(),
                    status: WindowStatus::Ok,
                })
            }
            Billing::Other(_) => return None,
        }
        let (plan, windows) = self.plan_of(&self.key_of(session), now);
        let Some(window) = tightest(&windows) else {
            let plan = plan.map(|plan| format!(" ({})", plan_name(&plan)));
            let plan = plan.unwrap_or_default();
            return Some(UseLine {
                text,
                title: format!(
                    "Runs on a subscription{plan}: no per-use cost. Its plan's limits show here \
                     once the agent reports them, as it runs."
                ),
                status: WindowStatus::Ok,
            });
        };
        let used = window.used.map(|used| format!(": {}% used", percent(used)));
        let starts_over = window.resets_at;
        let starts_over = starts_over.map(|at| format!(", resets {}", resets(at, now, clock)));
        let plan = plan.map(|plan| format!(" · {plan} plan"));
        Some(UseLine {
            text,
            title: format!(
                "{} window{}{}{}. Subscription: no per-use cost.",
                window_name(window),
                used.unwrap_or_default(),
                starts_over.unwrap_or_default(),
                plan.unwrap_or_default()
            ),
            status: window.status,
        })
    }

    /// The subscriptions that `sessions` run on, at `now` in Unix milliseconds.
    pub fn plans<'a>(
        &self,
        sessions: impl IntoIterator<Item = &'a Session>,
        now: i64,
    ) -> Vec<Plan> {
        let mut seen = HashSet::new();
        let mut plans = Vec::new();
        for session in sessions {
            if self.billing(session) != Some(&Billing::Subscription) {
                continue;
            }
            let key = self.key_of(session);
            if !seen.insert(key.clone()) {
                continue;
            }
            let (plan, windows) = self.plan_of(&key, now);
            let (provider, account) = key;
            plans.push(Plan {
                provider,
                account,
                plan,
                windows,
            });
        }
        plans
    }
}

fn own_account(session: &Session) -> Option<&str> {
    session.account_id.as_deref().filter(|id| !id.is_empty())
}

/// The account that sessions of `provider` run on when they name none.
fn default_of(listed: &[AgentAccount], provider: &str) -> String {
    let mut listed = listed.iter();
    let default = listed.find(|account| account.is_default && account.provider == provider);
    default
        .map_or("system", |account| &account.account)
        .to_owned()
}

/// Adds what an agent told of its account to what is known of the accounts.
fn take_in(accounts: &mut Vec<AccountUse>, told: AccountUse) {
    let is_it = |a: &AccountUse| a.provider == told.provider && a.account == told.account;
    let at = accounts.iter().position(is_it).unwrap_or_else(|| {
        accounts.push(AccountUse {
            provider: told.provider.clone(),
            account: told.account.clone(),
            plan: None,
            windows: Vec::new(),
        });
        accounts.len() - 1
    });
    let account = &mut accounts[at];
    account.plan = told.plan.or(account.plan.take());
    for mut window in told.windows {
        let old = account.windows.iter_mut().find(|old| old.id == window.id);
        let Some(old) = old else {
            account.windows.push(window);
            continue;
        };
        // Without its share, the last one holds while it is the same window.
        if window.used.is_none() && window.resets_at == old.resets_at {
            window.used = old.used;
        }
        *old = window;
    }
}

/// `window` at `now`: past its end it is a fresh one, with nothing used of it.
fn as_of(window: &PlanWindow, now: i64) -> PlanWindow {
    let mut window = window.clone();
    if window.resets_at.is_some_and(|at| at <= now) {
        window.used = Some(0.0);
        window.status = WindowStatus::Ok;
        window.resets_at = None;
    }
    window
}

fn tightest(windows: &[PlanWindow]) -> Option<&PlanWindow> {
    let rank = |window: &PlanWindow| {
        let status = match window.status {
            WindowStatus::Limited => 30.0,
            WindowStatus::Warning => 20.0,
            WindowStatus::Ok => 10.0,
        };
        status + window.used.unwrap_or(0.0)
    };
    let windows = windows.iter().filter(|window| window.id != "overage");
    // The first of those that are equal.
    windows.reduce(|most, window| match rank(window) > rank(most) {
        true => window,
        false => most,
    })
}

/// A plan as people say it: "Max".
pub(crate) fn plan_name(plan: &str) -> String {
    js::capitalised(plan).replace('_', " ")
}

/// The agent behind `tool`, as its events name it.
fn provider_of(tool: &str) -> &str {
    let named = tool.to_lowercase();
    if named.contains("codex") {
        "codex"
    } else if named.contains("claude") {
        "claude"
    } else if tool.is_empty() {
        "unknown"
    } else {
        tool
    }
}

pub(crate) fn provider_name(provider: &str) -> String {
    js::capitalised(provider)
}

/// What a plan's window is called: "Weekly".
pub fn window_name(window: &PlanWindow) -> String {
    let name = match (window.id.as_str(), window.minutes) {
        ("five_hour", _) => "5-hour",
        ("seven_day", _) => "Weekly",
        ("seven_day_opus", _) => "Weekly Opus",
        ("seven_day_sonnet", _) => "Weekly Sonnet",
        ("overage", _) => "Extra usage",
        (_, None | Some(0)) => "Usage",
        (_, Some(minutes)) if minutes % 1440 == 0 => return format!("{}-day", minutes / 1440),
        (_, Some(minutes)) if minutes % 60 == 0 => return format!("{}-hour", minutes / 60),
        (_, Some(minutes)) => return format!("{minutes}-minute"),
    };
    name.to_owned()
}

/// When a window starts over: "in 12m", "in 2h 10m", or by the clock when that
/// is a day away. `clock` writes a time, in Unix milliseconds, as the user's
/// clock has it: "Thu 14:30".
pub(crate) fn resets(at: i64, now: i64, clock: &dyn Fn(i64) -> String) -> String {
    let left = at - now;
    if left <= 0 {
        return "now".to_owned();
    }
    match (left as f64 / 60_000.0).round() as i64 {
        minutes @ ..60 => format!("in {minutes}m"),
        minutes @ 60..1440 if minutes % 60 == 0 => format!("in {}h", minutes / 60),
        minutes @ 60..1440 => format!("in {}h {}m", minutes / 60, minutes % 60),
        _ => clock(at),
    }
}

/// The share of a window that is used, in whole percent.
pub(crate) fn percent(used: f64) -> u32 {
    (used * 100.0).round().max(0.0) as u32
}
