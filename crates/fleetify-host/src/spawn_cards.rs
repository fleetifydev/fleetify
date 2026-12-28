//! The cards on which Fleet asks where a new agent is to work, for as long as the
//! app runs: what was picked on one, or made with it, stays while its chat is
//! closed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::SpawnForm;
use fleetify_client::Client;
use fleetify_viewmodel::chat::spawn::Spawn;
use fleetify_viewmodel::sessions::SessionListVm;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::new_session::said;
use crate::remote_servers::RemoteServers;

/// Cheap to clone.
#[derive(Clone)]
pub struct SpawnCards {
    client: Client,
    servers: RemoteServers,
    sessions: SessionListVm,
    runtime: Handle,
    /// By the messages that they are in.
    cards: Arc<Mutex<HashMap<String, watch::Sender<Spawn>>>>,
}

impl SpawnCards {
    pub fn new(
        client: Client,
        servers: RemoteServers,
        sessions: SessionListVm,
        runtime: Handle,
    ) -> Self {
        Self {
            client,
            servers,
            sessions,
            runtime,
            cards: Arc::default(),
        }
    }

    /// The card in the message `message`, which `form` is about.
    pub fn open(&self, message: &str, form: &SpawnForm) -> SpawnCard {
        let mut cards = self.cards();
        let known = cards.get(message).cloned();
        let is_known = known.is_some();
        let now = known.unwrap_or_else(|| {
            let now = watch::Sender::new(Spawn::new(form));
            cards.insert(message.to_owned(), now.clone());
            now
        });
        let card = SpawnCard {
            all: self.clone(),
            now,
        };
        if !is_known && card.now.borrow().wants_servers() {
            let servers = self.servers.clone();
            self.runtime.spawn(async move { servers.read().await });
        }
        card
    }

    fn cards(&self) -> MutexGuard<'_, HashMap<String, watch::Sender<Spawn>>> {
        self.cards.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Cheap to clone.
#[derive(Clone)]
pub struct SpawnCard {
    all: SpawnCards,
    now: watch::Sender<Spawn>,
}

impl SpawnCard {
    pub fn watch(&self) -> watch::Receiver<Spawn> {
        self.now.subscribe()
    }

    pub fn servers(&self) -> &RemoteServers {
        &self.all.servers
    }

    /// Reads them again.
    pub async fn read_servers(&self) {
        let servers = self.all.servers.clone();
        let _ = self
            .all
            .runtime
            .spawn(async move { servers.read().await })
            .await;
    }

    pub fn change(&self, change: impl FnOnce(&mut Spawn)) {
        self.now.send_modify(change);
    }

    pub fn pick_server(&self, name: &str) {
        let known = self.all.servers.watch();
        self.change(|card| card.pick_server(name, &known.borrow().servers));
    }

    /// Makes the agent, if everything is there for it.
    pub fn create(&self) {
        let known = self.all.servers.watch();
        let mut draft = None;
        self.change(|card| draft = card.start(&known.borrow().servers));
        let Some(draft) = draft else { return };
        let (client, now) = (self.all.client.clone(), self.now.clone());
        let sessions = self.all.sessions.clone();
        self.all.runtime.spawn(async move {
            let made = client.spawn_session(&draft).await;
            let made = made.map_err(said).map(|session| {
                let id = session.id.clone();
                sessions.add(session);
                id
            });
            now.send_modify(|card| card.end(made));
        });
    }
}
