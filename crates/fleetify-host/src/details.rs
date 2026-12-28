//! What the details of a session need beyond its chat: the user's rules for it,
//! what it has used, and its branch with the pull request.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::Session;
use fleetify_client::Client;
use fleetify_viewmodel::chat::details::{sections, DetailPart, DetailSection, Facts, Trail};
use fleetify_viewmodel::chat::orders::Context;
use fleetify_viewmodel::chat::Transcript;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::branches::SessionBranches;

/// The details of a session, while they show.
pub struct SessionDetails {
    id: String,
    client: Client,
    runtime: Handle,
    /// `None` for a session without a folder here.
    branches: Option<Arc<SessionBranches>>,
    now: watch::Sender<Read>,
    asks: Mutex<Asks>,
    /// What the messages say that the session did, as they were last.
    trail: Mutex<Arc<Trail>>,
}

/// What was read of it so far.
#[derive(Debug, Clone, Default, PartialEq)]
struct Read {
    /// `None` until they were read.
    rules: Option<String>,
    totals: Value,
    is_marking: bool,
    /// Why the last thing that the user did here didn't work.
    trouble: Option<String>,
}

#[derive(Default)]
struct Asks {
    totals: Option<AbortHandle>,
    /// How many messages there were when they were asked for.
    messages: Option<usize>,
}

/// What the app knows of the session by itself.
pub struct Known<'a> {
    pub session: &'a Session,
    pub nested: &'a [Arc<Session>],
    pub transcript: &'a Transcript,
    pub context: Context,
    pub plan: &'a str,
    pub is_mac: bool,
    pub now: i64,
}

impl SessionDetails {
    pub fn new(
        session: &str,
        branches: Option<Arc<SessionBranches>>,
        client: Client,
        runtime: Handle,
    ) -> Arc<Self> {
        let this = Arc::new(Self {
            id: session.to_owned(),
            client,
            runtime,
            branches,
            now: watch::Sender::default(),
            asks: Mutex::default(),
            trail: Mutex::default(),
        });
        this.read_rules(false);
        this
    }

    /// Reads the user's rules. `tells` them why that didn't work.
    fn read_rules(&self, tells: bool) {
        let (client, now, id) = (self.client.clone(), self.now.clone(), self.id.clone());
        self.runtime.spawn(async move {
            let read = client.session_rules(&id).await;
            now.send_if_modified(|now| {
                match read {
                    Ok(rules) => now.rules = Some(rules),
                    Err(why) if tells => now.trouble = Some(why.to_string()),
                    Err(_) => return false,
                }
                true
            });
        });
    }

    fn trail(&self, transcript: &Transcript) -> Arc<Trail> {
        let mut trail = self.trail.lock().unwrap_or_else(PoisonError::into_inner);
        if !trail.is_of(&transcript.messages) {
            *trail = Arc::new(Trail::of(&transcript.messages));
        }
        trail.clone()
    }

    fn asks(&self) -> MutexGuard<'_, Asks> {
        self.asks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes when what it shows may be another, but for what the app knows by
    /// itself.
    pub fn watch(&self) -> watch::Receiver<()> {
        let (tell, told) = watch::channel(());
        let mut now = self.now.subscribe();
        let mut strip = self.branches.as_ref().map(|branches| branches.watch());
        self.runtime.spawn(async move {
            loop {
                let branches = async {
                    match &mut strip {
                        Some(strip) => strip.changed().await.is_ok(),
                        None => std::future::pending().await,
                    }
                };
                let goes_on = tokio::select! {
                    changed = now.changed() => changed.is_ok(),
                    changed = branches => changed,
                    () = tell.closed() => false,
                };
                if !goes_on || tell.send(()).is_err() {
                    return;
                }
            }
        });
        told
    }

    /// What the panel shows.
    pub fn sections(&self, known: &Known<'_>) -> Vec<DetailSection> {
        self.read_totals(known.transcript);
        let read = self.now.borrow().clone();
        let strip = self.branches.as_ref().map(|branches| branches.now());
        let facts = Facts {
            session: known.session,
            nested: known.nested,
            transcript: known.transcript,
            trail: &self.trail(known.transcript),
            context: known.context,
            plan: known.plan,
            totals: &read.totals,
            rules: read.rules.as_deref(),
            git: strip.as_ref().map(|strip| &strip.git),
            pull: strip.as_ref().and_then(|strip| strip.pulls.of_branch()),
            is_marking: read.is_marking,
            is_mac: known.is_mac,
            now: known.now,
        };
        sections(&facts)
    }

    /// What the call `id` opens onto.
    pub fn parts_of(&self, id: &str, transcript: &Transcript, now: i64) -> Vec<DetailPart> {
        self.trail(transcript).parts_of(id, now)
    }

    /// Asks what the session has used, once for each number of messages between
    /// its turns.
    fn read_totals(&self, transcript: &Transcript) {
        let count = transcript.messages.len();
        let mut asks = self.asks();
        if transcript.turn.running || asks.messages == Some(count) {
            return;
        }
        asks.messages = Some(count);
        if let Some(before) = asks.totals.take() {
            before.abort();
        }
        let (client, now, id) = (self.client.clone(), self.now.clone(), self.id.clone());
        let read = self.runtime.spawn(async move {
            if let Ok(mut all) = client.usage_of(&id).await {
                let totals = all[&id].take();
                now.send_if_modified(|now| {
                    let is_new = now.totals != totals;
                    now.totals = totals;
                    is_new
                });
            }
        });
        asks.totals = Some(read.abort_handle());
    }

    /// The user's rules, to change them. `None` while they aren't known: they
    /// are read again then, as what is written would take their place.
    pub fn rules(&self) -> Option<String> {
        let rules = self.now.borrow().rules.clone();
        if rules.is_none() {
            self.read_rules(true);
        }
        rules
    }

    /// Why the last thing that the user did here didn't work. It is told once.
    pub fn trouble(&self) -> Option<String> {
        let mut trouble = None;
        self.now.send_if_modified(|now| {
            trouble = now.trouble.take();
            false
        });
        trouble
    }

    pub fn save_rules(&self, rules: &str) {
        let (client, now) = (self.client.clone(), self.now.clone());
        let (id, rules) = (self.id.clone(), rules.to_owned());
        self.runtime.spawn(async move {
            let saved = client.set_session_rules(&id, &rules).await;
            now.send_modify(|now| match saved {
                Ok(rules) => now.rules = Some(rules),
                Err(why) => now.trouble = Some(why.to_string()),
            });
        });
    }

    /// Takes the pull request of the session's branch out of its draft.
    pub fn mark_ready(&self) {
        let Some(branches) = self.branches.clone() else {
            return;
        };
        let strip = branches.now();
        let Some(number) = strip.pulls.of_branch().map(|pull| pull.number) else {
            return;
        };
        let begins = self.now.send_if_modified(|now| {
            let begins = !now.is_marking;
            now.is_marking = true;
            begins
        });
        if !begins {
            return;
        }
        let now = self.now.clone();
        self.runtime.spawn(async move {
            let why = branches.mark_ready(number).await.err();
            now.send_modify(|now| (now.is_marking, now.trouble) = (false, why));
        });
    }
}
