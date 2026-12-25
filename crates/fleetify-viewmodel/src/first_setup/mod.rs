//! The first set-up, a chat that follows a script
//! (`onboarding/onboarding-chat.tsx`): what it says and asks, and how what the
//! user picked stands on this computer.

mod providers;
pub mod words;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::LoginKind;

pub use self::providers::{
    human_list, is_ready, offered, readout, Found, Mark, Offered, Stand, Way, OFFERED,
};
use self::words::{Connected, SyncQuestion};

/// How long it takes to write the next letter after `letter`.
pub fn pause_after(letter: char) -> Duration {
    let is_stop = matches!(letter, '.' | ',' | '—' | ':' | '?');
    Duration::from_millis(if is_stop { 110 } else { 12 })
}

/// How long a new message takes to begin, and the next one to follow it.
pub const BETWEEN: Duration = Duration::from_millis(420);

/// What a message asks the user for, below its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asks {
    /// The agents and providers to use.
    Providers,
    /// To look at how those stand, and to go on.
    Check,
    /// The one to use first.
    First,
    GitHub,
    Look,
    Sync(SyncQuestion),
    Analytics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// What the set-up says.
    Said {
        /// Markdown.
        text: Arc<str>,
        /// How much of it is written so far, in bytes. `None` once all is.
        written: Option<usize>,
        asks: Option<Asks>,
        is_answered: bool,
    },
    /// What the user answered.
    Answered(Arc<str>),
}

impl Message {
    /// What is asked for now, if it is.
    pub fn asks_now(&self) -> Option<&Asks> {
        match self {
            Self::Said {
                written: None,
                asks,
                is_answered: false,
                ..
            } => asks.as_ref(),
            _ => None,
        }
    }
}

/// How one of those that the user picked stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub of: &'static Offered,
    pub stand: Stand,
    /// Whether it is still being looked at.
    pub is_verifying: bool,
}

/// What the user can do about a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    Nothing,
    Install,
    /// Sign in, and how.
    SignIn(LoginKind),
    /// Get Python first, which it runs on.
    GetPython,
    /// Install the package of Python's.
    SetUp,
    /// Give a key. It may have one.
    Key {
        has_key: bool,
    },
    /// Get Ollama, or say where it runs.
    Address {
        is_running: bool,
    },
}

/// The set-up as it stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chat {
    pub messages: Vec<Message>,
    /// What there is on this computer, once that is known.
    pub found: Option<Arc<Found>>,
    /// Whether Python is there, once that is known.
    pub has_python: bool,
    /// Those that the user picked.
    pub rows: Vec<Row>,
    /// Those that were given a key or an address here.
    pub set_up: HashSet<&'static str>,
    /// Those that can be used, to pick the first one from.
    pub ready: Vec<&'static Offered>,
    /// How the user answered to GitHub: `None` within for not now.
    pub github: Option<Option<Connected>>,
    /// Whether all is said, and the app can open.
    pub is_done: bool,
}

impl Chat {
    /// What the user can do about `row`.
    pub fn does(&self, row: &Row) -> Does {
        if row.is_verifying {
            return Does::Nothing;
        }
        let of = row.of;
        let has = self.found.as_ref().is_some_and(|found| found.has(of));
        let is_set_up = is_ready(of, self.found.as_deref(), &self.set_up);
        match of.way {
            Way::Key | Way::KeyIn(_) => Does::Key { has_key: is_set_up },
            Way::Ollama => Does::Address {
                is_running: is_set_up,
            },
            Way::Package if has => Does::Key { has_key: is_set_up },
            Way::Package if row.stand.mark == Mark::Running => Does::Nothing,
            Way::Package if self.has_python => Does::SetUp,
            Way::Package => Does::GetPython,
            Way::Program => match row.stand.mark {
                Mark::Bad if self.found.is_some() && !has => Does::Install,
                Mark::Open => Does::SignIn(self.login_kind(of)),
                _ => Does::Nothing,
            },
        }
    }

    fn login_kind(&self, of: &Offered) -> LoginKind {
        let agent = self
            .found
            .as_ref()
            .and_then(|found| found.agents.get(of.id));
        let kind = agent.and_then(|agent| agent.login_kind);
        kind.unwrap_or(LoginKind::Browser)
    }
}
