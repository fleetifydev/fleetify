//! The card that signs an agent in, whose turn stopped because it isn't signed
//! in.

use fleetify_host::agent_setup::SignIns;
use fleetify_viewmodel::agents::Lineup;
use fleetify_viewmodel::chat::agent_sign_in::{
    agent_name, done, sign_in_command, title, Way, FOLDS_MS, GEMINI_KEYS, HOLDS_MS,
};
use fleetify_viewmodel::chat::CliLogin;
use fleetify_viewmodel::settings::providers::{typed_to_sign_in, Scan};
use fleetify_viewmodel::settings::sign_in::SignInKey;
use tokio::sync::watch;

use crate::core::Core;
use crate::settings::providers::agents::{AgentKeyProvider, AgentSignIn};
use crate::updates::Updates;

/// What such a card is about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SignInCard {
    /// The message that it is in.
    pub message: String,
    pub agent: String,
    /// The account to sign in. Nothing for the agent's own login.
    pub account: Option<String>,
    pub way: Way,
    /// What the agent said.
    pub said: Option<String>,
    /// The user is signed in.
    pub is_done: bool,
    /// The message that waited goes out now, and the card goes away.
    pub goes_on: bool,
}

/// The card as it is now.
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct SignInLook {
    pub name: String,
    pub title: String,
    /// The agent's own login, as it goes.
    pub sign_in: Option<AgentSignIn>,
    /// What signs it in in a terminal, and what is typed there once it runs.
    pub command: String,
    pub typed: Option<String>,
    /// The providers whose keys it takes.
    pub key_providers: Vec<AgentKeyProvider>,
}

/// How long a card stays once the user is signed in, and folds then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SignInTimes {
    pub holds_ms: u64,
    pub folds_ms: u64,
}

impl SignInCard {
    pub(super) fn of(login: &CliLogin, message: &str) -> Self {
        let SignInKey { agent, account } = login.key();
        Self {
            message: message.to_owned(),
            agent,
            account,
            way: login.way(),
            said: login.said(),
            is_done: login.signed_in,
            goes_on: login.goes_on(),
        }
    }

    fn key(&self) -> SignInKey {
        SignInKey::new(&self.agent, self.account.as_deref())
    }

    fn look(&self, lineup: &Lineup, scan: &Scan, sign_ins: &SignIns) -> SignInLook {
        let name = agent_name(&self.agent, lineup);
        let key = self.key();
        let found = scan.of(&self.agent);
        let providers = found.map(|found| {
            let providers = found.key_providers.iter();
            providers.map(AgentKeyProvider::from).collect()
        });
        SignInLook {
            title: title(self.way, &name),
            sign_in: sign_ins.get(&key).map(|its| AgentSignIn::of(&key, its)),
            command: sign_in_command(&self.agent, lineup, scan),
            typed: typed_to_sign_in(&self.agent).map(str::to_owned),
            key_providers: providers.unwrap_or_default(),
            name,
        }
    }
}

/// One card's updates.
#[derive(uniffi::Object)]
pub struct SignInCardUpdates {
    card: SignInCard,
    core: fleetify_viewmodel::agents::AgentsVm,
    lineup: Updates<Lineup>,
    /// Held by whoever waits for the next one.
    seen: tokio::sync::Mutex<Seen>,
}

struct Seen {
    scan: watch::Receiver<Scan>,
    sign_ins: watch::Receiver<SignIns>,
    told: Option<SignInLook>,
}

#[uniffi::export]
impl SignInCardUpdates {
    /// The card once something of it is new, at first at once. Nothing once the
    /// core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> Option<SignInLook> {
        let mut seen = self.seen.lock().await;
        let Seen {
            scan,
            sign_ins,
            told,
        } = &mut *seen;
        loop {
            let goes_on = tokio::select! {
                lineup = self.lineup.next() => lineup.is_some(),
                changed = scan.changed() => changed.is_ok(),
                changed = sign_ins.changed() => changed.is_ok(),
            };
            if !goes_on {
                return None;
            }
            let lineup = self.core.lineup().snapshot();
            let now = self.card.look(&lineup, &scan.borrow(), &sign_ins.borrow());
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.lineup.close();
    }
}

#[uniffi::export]
pub fn sign_in_times() -> SignInTimes {
    SignInTimes {
        holds_ms: HOLDS_MS,
        folds_ms: FOLDS_MS,
    }
}

/// What the `card` of the agent `name` says once the user is signed in.
#[uniffi::export]
pub fn sign_in_done(card: &SignInCard, name: &str) -> String {
    done(name, card.goes_on)
}

/// Where a Gemini API key comes from.
#[uniffi::export]
pub fn gemini_keys_page() -> String {
    GEMINI_KEYS.to_owned()
}

#[uniffi::export]
impl Core {
    /// The card as it is now.
    pub fn sign_in_look(&self, card: &SignInCard) -> SignInLook {
        let lineup = self.view_models.agents.lineup().snapshot();
        let setup = &self.agent_setup;
        let (scan, sign_ins) = (setup.scan(), setup.sign_ins());
        let look = card.look(&lineup, &scan.borrow(), &sign_ins.borrow());
        look
    }

    /// What is new of it, for as long as somebody follows it.
    pub fn sign_in_card(&self, card: SignInCard) -> SignInCardUpdates {
        let agents = self.view_models.agents.clone();
        SignInCardUpdates {
            card,
            lineup: Updates::of(agents.lineup()),
            core: agents,
            seen: tokio::sync::Mutex::new(Seen {
                scan: self.agent_setup.scan(),
                sign_ins: self.agent_setup.sign_ins(),
                told: None,
            }),
        }
    }

    /// The card came into sight while it waits. The agent signs in by itself then,
    /// once for each card: the user asked it something.
    pub fn sign_in_card_shows(&self, card: &SignInCard) {
        if card.is_done {
            return;
        }
        let setup = &self.agent_setup;
        let has_scan = setup.scan().borrow().agents.is_some();
        if !has_scan {
            setup.look(false);
        }
        if card.way == Way::Browser {
            setup.sign_in_for(&card.message, card.key());
        }
    }

    /// Whether the user signed the agent in in a terminal. The message goes out
    /// again then.
    pub async fn check_sign_in_card(&self, card: SignInCard) -> bool {
        let setup = self.agent_setup.clone();
        let looked = async move { setup.look_at(card.key()).await };
        self.done(looked).await.unwrap_or_default()
    }
}
