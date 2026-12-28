//! The card on which Fleet asks where a new agent is to work.

use std::sync::Arc;

use fleetify_client::protocol::{ServerMode, ServerPlace};
use fleetify_host::remote_servers::Known;
use fleetify_host::server_folders::ServerFolders;
use fleetify_host::spawn_cards;
use fleetify_viewmodel::chat::spawn::{Look, Place, Spawn};
use fleetify_viewmodel::chat::Block;
use fleetify_viewmodel::remote::folders::Browsing;
use fleetify_viewmodel::sessions::SessionListVm;
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

use super::Chat;
use crate::draft::remote::{Looks, RemotePlaces};

/// One such card. A command takes effect at once: look at it afterwards.
#[derive(uniffi::Object)]
pub struct SpawnCard {
    card: spawn_cards::SpawnCard,
    /// Those of the server that the agent goes to.
    folders: ServerFolders,
    sessions: SessionListVm,
}

impl SpawnCard {
    fn new(card: spawn_cards::SpawnCard, sessions: SessionListVm, runtime: Handle) -> Self {
        let folders = ServerFolders::new(card.servers().clone(), runtime);
        let this = Self {
            card,
            folders,
            sessions,
        };
        this.read_folders();
        this
    }

    fn looks(&self) -> Looks<'_> {
        Looks {
            servers: self.card.servers(),
            folders: &self.folders,
        }
    }

    /// Reads the usual folder of the server that the agent is to run on.
    fn read_folders(&self) {
        let Look::Asks { asks } = self.look() else {
            return;
        };
        if let Place::OnServer {
            id,
            is_known: true,
            folder: None,
        } = asks.place
        {
            let now = self.folders.watch();
            let is_there = now.borrow().as_ref().is_some_and(|now| now.server == id);
            if !is_there {
                self.folders.open(&id, ServerPlace::Usual);
            }
        }
    }
}

#[uniffi::export]
impl Chat {
    /// The card in the message with this ID, if it has one.
    pub fn spawn_card(&self, message_id: &str) -> Option<Arc<SpawnCard>> {
        let transcript = self.vm.transcript().snapshot();
        let mut messages = transcript.messages.iter();
        let message = messages.find(|message| message.id == message_id)?;
        let form = message.content.iter().find_map(|block| match block {
            Block::SpawnForm(form) => Some(form),
            _ => None,
        })?;
        let card = self.spawns.open(message_id, form);
        Some(Arc::new(SpawnCard::new(
            card,
            self.sessions.clone(),
            self.runtime.clone(),
        )))
    }
}

#[uniffi::export]
impl SpawnCard {
    pub fn look(&self) -> Look {
        let known = self.card.servers().watch();
        let now = self.card.watch();
        let mut look = now.borrow().look(&known.borrow().servers);
        if let Look::Made {
            tool,
            session: Some(made),
            ..
        } = &mut look
        {
            let sessions = self.sessions.sessions().snapshot().0;
            if let Some(made) = sessions.iter().find(|session| session.id == *made) {
                *tool = Some(made.tool.clone());
            }
        }
        look
    }

    /// What shows of the server that the agent goes to.
    pub fn places(&self) -> RemotePlaces {
        self.looks().places(|_| (ServerMode::Run, None))
    }

    /// Follows it from now on.
    pub fn updates(self: Arc<Self>) -> Arc<SpawnCardUpdates> {
        Arc::new(SpawnCardUpdates {
            seen: Mutex::new((
                self.card.watch(),
                self.card.servers().watch(),
                self.folders.watch(),
            )),
            card: self,
            is_over: Notify::new(),
        })
    }

    /// The agent goes to this server.
    pub fn pick_server(&self, name: &str) {
        self.card.pick_server(name);
        self.read_folders();
    }

    /// It works in this folder. Without one another is to be picked.
    pub fn pick_folder(&self, folder: Option<String>) {
        self.card.change(|card| card.pick_folder(folder));
        self.read_folders();
    }

    /// It works in the folder of its server that shows.
    pub fn pick_server_folder(&self) {
        let now = self.folders.watch();
        let folder = {
            let now = now.borrow();
            let folder = now.as_ref().and_then(Browsing::picks);
            folder.map(str::to_owned)
        };
        if let Some(folder) = folder {
            self.card.change(|card| card.pick_server_folder(folder));
        }
    }

    pub fn call_off(&self) {
        self.card.change(Spawn::call_off);
    }

    /// Makes the agent, if everything is there for it.
    pub fn create(&self) {
        self.card.create();
    }

    /// Reads the user's servers again.
    pub async fn read_servers(&self) {
        self.card.read_servers().await;
    }

    /// Opens a part of the way to the folder that shows.
    pub fn open_crumb(&self, nth: usize) {
        self.looks().open_crumb(nth);
    }

    /// Opens the folder above the one that shows.
    pub fn open_above(&self) {
        self.looks().open_above();
    }

    /// Opens a folder in the one that shows.
    pub fn open_inside(&self, name: &str) {
        self.looks().open_inside(name);
    }

    /// Tries again what failed.
    pub fn open_again(&self) {
        self.looks().open_again();
    }
}

type Seen = (
    watch::Receiver<Spawn>,
    watch::Receiver<Known>,
    watch::Receiver<Option<Browsing>>,
);

/// Tells when something of a card is new.
#[derive(uniffi::Object)]
pub struct SpawnCardUpdates {
    card: Arc<SpawnCard>,
    /// Held by whoever waits for the next one.
    seen: Mutex<Seen>,
    is_over: Notify,
}

#[uniffi::export]
impl SpawnCardUpdates {
    /// Waits until something is new. False once this is closed. One caller at a
    /// time.
    pub async fn next(&self) -> bool {
        let mut seen = self.seen.lock().await;
        let (card, servers, folders) = &mut *seen;
        let goes_on = tokio::select! {
            changed = card.changed() => changed.is_ok(),
            changed = servers.changed() => changed.is_ok(),
            changed = folders.changed() => changed.is_ok(),
            () = self.is_over.notified() => false,
        };
        self.card.read_folders();
        goes_on
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.is_over.notify_one();
    }
}
