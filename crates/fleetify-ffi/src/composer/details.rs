//! The details of the session of a composer, beside its chat.

use std::sync::{Arc, Mutex, PoisonError};

use fleetify_host::branches::SessionBranches;
use fleetify_host::details::{Known, SessionDetails};
use fleetify_host::mcp_servers::Known as McpKnown;
use fleetify_viewmodel::chat::details::{DetailPart, DetailSection};
use fleetify_viewmodel::chat::Transcript;
use tokio::sync::{watch, Notify};

use super::Composer;
use crate::routines::now;

/// The details while they show.
#[derive(uniffi::Object)]
pub struct DetailsBook {
    details: Arc<SessionDetails>,
    branches: Option<Arc<SessionBranches>>,
    told: Mutex<watch::Receiver<()>>,
    connectors: Mutex<watch::Receiver<McpKnown>>,
    /// What they were read from last.
    seen: Mutex<Seen>,
    closed: Notify,
}

/// The messages, whether the agent works, and its agents.
type Seen = (usize, bool, usize);

fn seen(transcript: &Transcript) -> Seen {
    let messages = Arc::as_ptr(&transcript.messages) as usize;
    let agents = Arc::as_ptr(&transcript.subagents) as usize;
    (messages, transcript.turn.running, agents)
}

#[uniffi::export]
impl Composer {
    /// The details of its session. They are another once `is_of` says no.
    pub fn details(&self) -> Arc<DetailsBook> {
        // How the connectors stand.
        self.links.mcp.read_quietly();
        let branches = self.now().branches.clone();
        let details = SessionDetails::new(
            self.links.chat.session_id(),
            branches.clone(),
            self.links.client.clone(),
            self.links.runtime.clone(),
        );
        Arc::new(DetailsBook {
            told: Mutex::new(details.watch()),
            details,
            branches,
            connectors: Mutex::new(self.links.mcp.watch()),
            seen: Mutex::default(),
            closed: Notify::new(),
        })
    }
}

#[uniffi::export]
impl DetailsBook {
    /// Whether they are of the folder that the session has now.
    pub fn is_of(&self, composer: &Composer) -> bool {
        match (&self.branches, &composer.now().branches) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (None, None) => true,
            _ => false,
        }
    }

    /// Whether the chat has something for them since they were read. A piece of
    /// an answer isn't: they have every call, and are large for a long session.
    pub fn has_news(&self, composer: &Composer) -> bool {
        let had = *self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        had != seen(&composer.now().seen)
    }

    /// What they show, from the top. Nothing for a session that isn't there.
    /// `served_at` is where the terminals of its folder say that a server is.
    pub fn sections(&self, composer: &Composer, served_at: Option<String>) -> Vec<DetailSection> {
        let own = composer.now();
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = seen(&own.seen);
        let Some(session) = own.session() else {
            return Vec::new();
        };
        let all = own.sessions.0.iter();
        let nested = all.filter(|one| one.parent_id.as_ref() == Some(&session.id));
        let nested: Vec<_> = nested.cloned().collect();
        let now = now();
        let usage = composer.links.chats.usage().snapshot();
        let mcp = composer.links.mcp.watch();
        let mcp = mcp.borrow();
        self.details.sections(&Known {
            session,
            nested: &nested,
            transcript: &own.seen,
            context: own.context(),
            plan: &usage.line(session, now),
            connectors: mcp.servers.is_listed().then(|| mcp.servers.all()),
            served_at: served_at.as_deref(),
            // The bridge is for the macOS app alone.
            is_mac: true,
            now,
        })
    }

    /// What the call `id` opens onto.
    pub fn parts_of(&self, composer: &Composer, id: &str) -> Vec<DetailPart> {
        self.details.parts_of(id, &composer.now().seen, now())
    }

    /// What the command `id` opens onto in a list of commands.
    pub fn terminal_of(&self, composer: &Composer, id: &str) -> Vec<DetailPart> {
        self.details.terminal_of(id, &composer.now().seen)
    }

    /// The user's rules, to change them. `None` while they aren't known.
    pub fn rules(&self) -> Option<String> {
        self.details.rules()
    }

    pub fn save_rules(&self, rules: &str) {
        self.details.save_rules(rules);
    }

    /// Asks GitHub how the pull request stands.
    pub fn refresh_pull(&self) {
        self.details.refresh_pull();
    }

    /// Takes the pull request out of its draft.
    pub fn mark_ready(&self) {
        self.details.mark_ready();
    }

    /// Why the last thing that the user did here didn't work. It is told once.
    pub fn trouble(&self) -> Option<String> {
        self.details.trouble()
    }

    /// Waits until something changed that the chat doesn't tell. False once they
    /// are closed.
    pub async fn next(&self) -> bool {
        let mut told = {
            let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            told.clone()
        };
        let mut connectors = {
            let known = self.connectors.lock();
            known.unwrap_or_else(PoisonError::into_inner).clone()
        };
        let goes_on = tokio::select! {
            told = told.changed() => told.is_ok(),
            told = connectors.changed() => told.is_ok(),
            () = self.closed.notified() => false,
        };
        let mut own = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        *own = told;
        drop(own);
        let mut own = self.connectors.lock();
        **own.as_mut().unwrap_or_else(|poisoned| poisoned.get_mut()) = connectors;
        goes_on
    }

    pub fn close(&self) {
        self.closed.notify_one();
    }
}
