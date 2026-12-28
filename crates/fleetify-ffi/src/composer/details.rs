//! The details of the session of a composer, beside its chat.

use std::sync::{Arc, Mutex, PoisonError};

use fleetify_host::branches::SessionBranches;
use fleetify_host::details::{Known, SessionDetails};
use fleetify_viewmodel::chat::details::{DetailPart, DetailSection};
use tokio::sync::{watch, Notify};

use super::Composer;
use crate::routines::now;

/// The details while they show.
#[derive(uniffi::Object)]
pub struct DetailsBook {
    details: Arc<SessionDetails>,
    branches: Option<Arc<SessionBranches>>,
    told: Mutex<watch::Receiver<()>>,
    closed: Notify,
}

#[uniffi::export]
impl Composer {
    /// The details of its session. They are another once `is_of` says no.
    pub fn details(&self) -> Arc<DetailsBook> {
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

    /// What they show, from the top. Nothing for a session that isn't there.
    pub fn sections(&self, composer: &Composer) -> Vec<DetailSection> {
        let own = composer.now();
        let Some(session) = own.session() else {
            return Vec::new();
        };
        let all = own.sessions.0.iter();
        let nested = all.filter(|one| one.parent_id.as_ref() == Some(&session.id));
        let nested: Vec<_> = nested.cloned().collect();
        let now = now();
        let usage = composer.links.chats.usage().snapshot();
        self.details.sections(&Known {
            session,
            nested: &nested,
            transcript: &own.seen,
            context: own.context(),
            plan: &usage.line(session, now),
            // The bridge is for the macOS app alone.
            is_mac: true,
            now,
        })
    }

    /// What the call `id` opens onto.
    pub fn parts_of(&self, composer: &Composer, id: &str) -> Vec<DetailPart> {
        self.details.parts_of(id, &composer.now().seen, now())
    }

    /// The user's rules, to change them. `None` while they aren't known.
    pub fn rules(&self) -> Option<String> {
        self.details.rules()
    }

    pub fn save_rules(&self, rules: &str) {
        self.details.save_rules(rules);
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
        let goes_on = tokio::select! {
            told = told.changed() => told.is_ok(),
            () = self.closed.notified() => false,
        };
        let mut own = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        *own = told;
        goes_on
    }

    pub fn close(&self) {
        self.closed.notify_one();
    }
}
