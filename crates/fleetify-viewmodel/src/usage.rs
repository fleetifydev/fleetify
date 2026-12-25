//! How each agent is paid for, and how much of its plan it has used
//! (`usage-store.ts`).
//!
//! Most agents run on a subscription: its price is flat, and what runs out are
//! the plan's windows (five hours, a week). They are the account's, so every
//! session on one account shares them. An agent tells them as it runs.

use std::collections::{HashMap, HashSet};

use fleetify_client::protocol::{AgentAccount, Billing, PlanWindow, Session, WindowStatus};
use serde::{Deserialize, Serialize};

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
    account: Account,
    /// It wasn't known yet which account is the agent's default one.
    is_assumed: bool,
}

type Account = (String, String);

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
    pub windows: Vec<PlanWindow>,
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

    fn key_of(&self, session: &Session) -> Account {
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
            let (provider, account) = self.key_of(session);
            let mut listed = self.listed.iter();
            let listed = listed.find(|a| a.provider == provider && a.account == account)?;
            listed.auth.as_ref()?.billing.as_ref()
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
            let (provider, account) = key;
            let mut told = self.assumed.iter().chain(&self.accounts);
            let told = told.find(|a| a.provider == provider && a.account == account);
            let windows = told.map_or(&[][..], |account| &account.windows);
            let mut windows: Vec<_> = windows.iter().map(|w| as_of(w, now)).collect();
            windows.sort_by_key(|window| window.minutes.unwrap_or(0));
            plans.push(Plan {
                provider,
                account,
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
