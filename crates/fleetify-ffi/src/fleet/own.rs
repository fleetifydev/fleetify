//! The session behind Fleet's own chat. Until the user first writes to Fleet
//! there is only a draft of it, which stays for as long as the app runs.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{AgentMode, Session, SessionChange};
use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_host::new_session::{defaults, said};
use fleetify_host::Link;
use fleetify_viewmodel::agents::Lineup;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, Outgoing};
use fleetify_viewmodel::draft::{Draft, FLEET_ID};
use fleetify_viewmodel::fleet::access::{Access, Request};
use fleetify_viewmodel::fleet::turn::{is_in_roster, to_everyone};
use fleetify_viewmodel::sessions::SessionListVm;
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::FleetMap;
use crate::composer::sending::Unsent;
use crate::draft::agents_sessions;

/// See the module's words.
pub(crate) struct Own {
    now: Mutex<Now>,
    client: Client,
    services: Arc<dyn DesktopHost>,
    sessions: SessionListVm,
    chats: ChatsVm,
    runtime: Handle,
    changed: watch::Sender<()>,
}

#[derive(Default)]
struct Now {
    draft: Option<Draft>,
    /// It is being started.
    is_starting: bool,
    /// Why it couldn't be started, and the message that was to be its first.
    failed: Option<(String, Unsent)>,
    /// The chat of the one that was started, until it shows.
    started: Option<ChatTranscriptVm>,
    /// How the agents run that Fleet starts.
    access: Access,
}

impl Own {
    pub fn new(link: &Link, sessions: SessionListVm, chats: ChatsVm) -> Self {
        Self {
            now: Mutex::default(),
            client: link.client().clone(),
            services: link.services(),
            sessions,
            chats,
            runtime: link.handle().clone(),
            changed: watch::Sender::new(()),
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        // Whole between any two calls, whoever panicked with it.
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whoever shows Fleet's chat is told by it that there is something new to
    /// look at.
    pub fn changed(&self) -> watch::Sender<()> {
        self.changed.clone()
    }

    pub fn tell(&self) {
        self.changed.send_replace(());
    }

    /// What Fleet's own session goes by.
    pub fn id(&self) -> String {
        let list = self.sessions.list().snapshot();
        list.fleet.as_deref().unwrap_or(FLEET_ID).to_owned()
    }

    /// Fleet's own chat, to show it. What the user chose for the draft stays.
    pub fn chat(&self) -> ChatTranscriptVm {
        let id = self.id();
        let mut now = self.now();
        if id != FLEET_ID {
            now.draft = None;
            let started = now.started.take();
            let started = started.filter(|chat| chat.session_id() == id);
            return started.unwrap_or_else(|| self.chats.open(&id));
        }
        let is_awaited = now.is_starting || now.failed.is_some();
        let is_kept = |draft: &Draft| is_awaited || draft.is_chosen();
        if !now.draft.as_ref().is_some_and(is_kept) {
            now.draft = Some(Draft::of_fleet(defaults(&*self.services)));
        }
        self.chats.open_new(FLEET_ID)
    }

    /// How the draft shows, using only what `lineup` has.
    pub fn session(&self, lineup: &Lineup) -> Option<Arc<Session>> {
        let mut now = self.now();
        let draft = now.draft.as_mut()?;
        draft.heal(lineup);
        Some(draft.session().clone())
    }

    /// Changes what the session is going to be.
    pub fn change(&self, change: &SessionChange) {
        if let Some(draft) = &mut self.now().draft {
            draft.change(change);
        }
        self.tell();
    }

    /// Whether it isn't there yet, nor being started.
    pub fn can_start(&self) -> bool {
        let now = self.now();
        now.draft.is_some() && !now.is_starting
    }

    /// Starts it with `message`, and does `then` once that went out. False while
    /// it is being started, or when it is there already.
    pub fn start(
        self: &Arc<Self>,
        message: Outgoing,
        unsent: Unsent,
        then: impl FnOnce() + Send + 'static,
    ) -> bool {
        let new = {
            let mut now = self.now();
            let Some(draft) = now.draft.as_ref().filter(|_| !now.is_starting) else {
                return false;
            };
            let new = draft.body("");
            now.is_starting = true;
            new
        };
        let client = self.client.clone();
        let started = async move { client.create_session(&new).await.map_err(said) };
        let started = self.runtime.spawn(started);
        let own = self.clone();
        self.runtime.spawn(async move {
            let started = started.await;
            match started.unwrap_or_else(|error| Err(error.to_string())) {
                Ok(session) => {
                    let id = session.id.clone();
                    let chat = {
                        // Whoever sees the session waits for its chat.
                        let mut now = own.now();
                        own.sessions.add(session);
                        let chat = own.chats.open(&id);
                        now.is_starting = false;
                        now.started = Some(chat.clone());
                        chat
                    };
                    chat.send(message);
                    then();
                }
                Err(why) => {
                    let mut now = own.now();
                    now.is_starting = false;
                    now.failed = Some((why, unsent));
                }
            }
            own.tell();
        });
        true
    }

    /// Why the session couldn't be started, and the message, once.
    pub fn take_failed(&self) -> Option<(String, Unsent)> {
        self.now().failed.take()
    }

    // ── The user's agents ──

    /// The sessions of the user's own agents.
    pub fn agents(&self) -> Vec<Arc<Session>> {
        let all = self.sessions.sessions().snapshot();
        agents_sessions(&self.sessions, &all).cloned().collect()
    }

    /// Tells every agent what a message to Fleet says to all of them as well.
    pub fn tell_everyone(&self, message: &Outgoing, map: Option<&FleetMap>) {
        let Some(text) = to_everyone(&message.text).filter(|text| !text.is_empty()) else {
            return;
        };
        let agents = self.agents().into_iter();
        for session in agents.filter(|one| one.archived_at.is_none() && is_in_roster(one)) {
            let told = Outgoing {
                text: text.to_owned(),
                images: message.images.clone(),
                quiet: true,
                ..Outgoing::default()
            };
            // One that wasn't given a task yet isn't on the map.
            if !map.is_some_and(|map| map.send_to(&session.id, told.clone())) {
                self.chats.open(&session.id).send(told);
            }
        }
    }

    // ── How the agents run that Fleet starts ──

    /// `None` until it was read.
    pub fn access(&self) -> Option<AgentMode> {
        self.now().access.shown()
    }

    pub fn read_access(self: &Arc<Self>) {
        self.bring_access();
    }

    pub fn set_access(self: &Arc<Self>, access: AgentMode) {
        let is_new = self.now().access.want(access);
        if is_new {
            self.tell();
            self.bring_access();
        }
    }

    /// Tells the backend what is wanted, or asks what it has.
    fn bring_access(self: &Arc<Self>) {
        let Some(mut request) = self.now().access.next_request() else {
            return;
        };
        let own = self.clone();
        self.runtime.spawn(async move {
            loop {
                let client = &own.client;
                let said = match request {
                    Request::Tell(mode) => client.set_agent_mode(mode).await.map(|()| mode),
                    Request::Ask => client.agent_mode().await,
                };
                let next = {
                    let access = &mut own.now().access;
                    let goes_on = access.came(request, said.ok());
                    goes_on.then(|| access.next_request()).flatten()
                };
                own.tell();
                match next {
                    Some(next) => request = next,
                    None => return,
                }
            }
        });
    }
}
