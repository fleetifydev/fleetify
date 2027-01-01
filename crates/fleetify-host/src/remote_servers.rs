//! The user's servers, and ssh's questions while it connects to them
//! (`stores/remote-store.ts`, `settings/remote/`). One for the whole app: it
//! follows them for as long as it is there. What an error says is for the user.
//!
//! ssh's questions are answered with passwords: an answer goes to the backend,
//! and is neither kept nor noted.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use fleetify_client::protocol::{
    Attachment, ConfigHost, PromptAnswer, ServerEvent, ServerFolder, ServerPlace, ServerRemoved,
    ServerSetup, ServerState, ServerTest, ToAttach,
};
use fleetify_client::servers::{follow, Following};
use fleetify_client::Client;
use fleetify_viewmodel::chat::RefusalCard;
use fleetify_viewmodel::remote::attached::Change;
use fleetify_viewmodel::remote::{changes, refusal, session, Deed, Servers};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

use crate::ui_state::UiStateStore;

/// What is known of the servers.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub servers: Servers,
    /// Why they couldn't be read.
    pub error: Option<String>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct RemoteServers {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    now: watch::Sender<Known>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Whose servers they are, once that was said.
    account: Option<Option<String>>,
    /// How many accounts they were of. What was asked for one says nothing of
    /// the next one's.
    turn: usize,
    /// How often they were read.
    asked: usize,
    /// How often one was saved or removed. A list that was asked for before
    /// that doesn't know of it.
    changed: usize,
    answers: Option<mpsc::Sender<PromptAnswer>>,
    following: Option<AbortHandle>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(following) = state.following.take() {
            following.abort();
        }
    }
}

impl RemoteServers {
    pub fn new(client: Client, runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                runtime,
                now: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Known> {
        self.kept.now.subscribe()
    }

    /// Follows the servers of `account`, and forgets those of another.
    pub fn follow(&self, account: Option<String>) {
        let mut state = self.state();
        if state.account.as_ref() == Some(&account) {
            return;
        }
        state.account = Some(account);
        state.turn += 1;
        self.kept.now.send_replace(Known::default());
        // The backend gives a socket to the user whose token opened it.
        let (Following { events, answers }, task) = follow(self.kept.client.transport());
        self.kept.runtime.spawn(task);
        let heard = hear(Arc::downgrade(&self.kept), state.turn, events);
        let following = self.kept.runtime.spawn(heard).abort_handle();
        state.answers = Some(answers);
        if let Some(before) = state.following.replace(following) {
            before.abort();
        }
    }

    /// Reads the list again. Returns once it is known.
    pub async fn read(&self) {
        let (turn, asked, mut changed) = {
            let mut state = self.state();
            state.asked += 1;
            (state.turn, state.asked, state.changed)
        };
        loop {
            let answer = self.kept.client.servers().await;
            let state = self.state();
            // One that was asked for later knows more.
            if (state.turn, state.asked) != (turn, asked) {
                return;
            }
            if state.changed != changed {
                changed = state.changed;
                continue;
            }
            self.kept.now.send_modify(|now| match answer {
                Ok(all) => {
                    now.servers.list(all);
                    now.error = None;
                }
                Err(why) => now.error = Some(refusal(&why)),
            });
            return;
        }
    }

    /// Has the backend save the servers that Fleetify 0.4.0 kept itself, for
    /// whoever is signed in. It does so once the list was read, for the backend
    /// answers then. What it couldn't save is tried again at the next sign-in.
    pub fn take_old(&self, remembered: &UiStateStore) {
        let old = remembered.get().old_servers;
        if old.is_empty() {
            return;
        }
        let (kept, mut known) = (Arc::downgrade(&self.kept), self.watch());
        let remembered = remembered.clone();
        self.kept.runtime.spawn(async move {
            if known.wait_for(|now| now.servers.is_listed()).await.is_err() {
                return;
            }
            let Some(kept) = kept.upgrade() else { return };
            // Not why: that may name one of them.
            let Ok(taken) = kept.client.take_old_servers(&old).await else {
                tracing::warn!("couldn't save the servers of before");
                return;
            };
            let (saved, skipped) = (taken.imported, taken.skipped);
            tracing::info!(saved, skipped, "took over the servers of before");
            remembered.update(|state| state.old_servers.clear());
            if saved > 0 {
                Self { kept }.read().await;
            }
        });
    }

    /// Connects to the server `id` unless it is connected, and reads the folder
    /// `at` there. `reads` is called in between.
    ///
    /// # Errors
    ///
    /// When it can't be reached, or can't read the folder.
    pub(crate) async fn folder(
        &self,
        id: &str,
        at: &ServerPlace,
        reads: impl FnOnce(),
    ) -> Result<ServerFolder, String> {
        let client = &self.kept.client;
        if !self.is_connected(id) {
            let state = client.connect_server(id).await;
            if let ServerState::Error { why, .. } = state.map_err(|why| refusal(&why))? {
                return Err(why.message);
            }
        }
        reads();
        let folder = client.server_folder(id, at).await;
        folder.map_err(|why| refusal(&why))
    }

    pub(crate) fn is_connected(&self, id: &str) -> bool {
        let now = self.kept.now.borrow();
        let state = now.servers.get(id).map(|server| &server.state);
        matches!(state, Some(ServerState::Connected { .. }))
    }

    /// Changes the servers whose tools the agent of `session` gets, and returns
    /// what it has then. It may have others than the app knows of: those stay.
    ///
    /// # Errors
    ///
    /// When the backend refuses it.
    pub async fn attach(&self, session: &str, change: Change) -> Result<Vec<Attachment>, String> {
        let client = &self.kept.client;
        let had = client.attached_servers(session).await;
        let had = had.map_err(|why| refusal(&why))?.into_iter();
        let had = had.map(|had| ToAttach {
            connection_id: had.server.connection_id,
            workdir: had.workdir,
        });
        let all = change.of(had.collect());
        let attached = client.attach_servers(session, &all);
        attached.await.map_err(|why| refusal(&why))
    }

    /// Does something about the connection to the server `id`. How it goes
    /// comes as its state.
    ///
    /// # Errors
    ///
    /// When the backend refuses it.
    pub async fn run(&self, deed: Deed, id: &str) -> Result<(), String> {
        let client = &self.kept.client;
        let done = match deed {
            Deed::Connect => client.connect_server(id).await.map(drop),
            Deed::Disconnect => client.disconnect_server(id).await,
            Deed::Probe => client.probe_server(id).await.map(drop),
        };
        done.map_err(|why| refusal(&why))
    }

    /// Whether what `card` was refused for is fixed by now. `folder` is the
    /// session's folder there.
    ///
    /// # Errors
    ///
    /// When it can't be found out.
    pub async fn is_fixed(
        &self,
        card: &RefusalCard,
        folder: Option<String>,
    ) -> Result<bool, String> {
        let client = &self.kept.client;
        if card.reason == "no_folder" {
            let Some(folder) = folder else {
                return Ok(false);
            };
            let place = ServerPlace::Folder(folder);
            return Ok(client
                .server_folder(&card.connection_id, &place)
                .await
                .is_ok());
        }
        let found = client.probe_server(&card.connection_id).await;
        let found = found.map_err(|why| refusal(&why))?;
        Ok(session::is_fixed(card, &found))
    }

    /// Tries out a server that isn't saved, until the future is dropped.
    ///
    /// # Errors
    ///
    /// When it can't be tried as it is filled in.
    pub async fn test(&self, mut setup: ServerSetup) -> Result<ServerTest, String> {
        if setup.name.is_empty() {
            // All of it is checked, and ssh has no use for a name.
            "test".clone_into(&mut setup.name);
        }
        let tested = self.kept.client.test_server(&setup).await;
        tested.map_err(|why| refusal(&why))
    }

    /// Saves a new server, or what is new about the server `id`. `tested` is
    /// what was tried out before, and what became of it.
    ///
    /// # Errors
    ///
    /// When it couldn't be saved.
    pub async fn save(
        &self,
        id: Option<&str>,
        setup: ServerSetup,
        tested: Option<(ServerSetup, ServerTest)>,
    ) -> Result<(), String> {
        let turn = self.state().turn;
        let saved = match id {
            Some(id) => {
                let change = {
                    let now = self.kept.now.borrow();
                    // Else it was removed, or is another account's.
                    let server = now.servers.get(id);
                    let server = server.ok_or("This server is no longer saved.")?;
                    changes(&setup, &server.setup)
                };
                if change.is_empty() {
                    return Ok(());
                }
                self.kept.client.change_server(id, change).await
            }
            None => self.kept.client.add_server(&setup).await,
        };
        let saved = saved.map_err(|why| refusal(&why))?;
        self.change(turn, |servers| servers.keep(saved, tested));
        Ok(())
    }

    /// Forgets the server `id`, unless sessions use it.
    ///
    /// # Errors
    ///
    /// When it couldn't be removed.
    pub async fn remove(&self, id: &str) -> Result<ServerRemoved, String> {
        let turn = self.state().turn;
        let removed = self.kept.client.remove_server(id).await;
        let removed = removed.map_err(|why| refusal(&why))?;
        if removed == ServerRemoved::Gone {
            self.change(turn, |servers| servers.remove(id));
        }
        Ok(removed)
    }

    /// The hosts of the user's ssh config that aren't saved yet. None where it
    /// can't be read: there is nothing to offer then.
    pub async fn hosts(&self) -> Vec<ConfigHost> {
        self.kept
            .client
            .ssh_config_hosts()
            .await
            .unwrap_or_default()
    }

    /// Asks the question `id` now.
    pub fn open_prompt(&self, id: &str) {
        self.kept.now.send_modify(|now| now.servers.open_prompt(id));
    }

    /// Answers the question `id`. `None` cancels what asks it.
    pub fn answer(&self, id: &str, answer: Option<String>) {
        let state = self.state();
        self.kept.now.send_modify(|now| now.servers.drop_prompt(id));
        if let Some(answers) = &state.answers {
            let id = id.to_owned();
            // Without a socket nobody is there to take it, and the question
            // comes again.
            let _ = answers.try_send(PromptAnswer { id, answer });
        }
    }

    /// Notes what became of a server, unless they are another account's now.
    fn change(&self, turn: usize, change: impl FnOnce(&mut Servers)) {
        let mut state = self.state();
        if state.turn == turn {
            state.changed += 1;
            self.kept.now.send_modify(|now| change(&mut now.servers));
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two uses, whoever panicked with it.
        let state = self.kept.state.lock();
        state.unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes what the socket says for as long as somebody has the servers.
async fn hear(kept: Weak<Kept>, turn: usize, mut events: mpsc::Receiver<ServerEvent>) {
    while let Some(event) = events.recv().await {
        let Some(kept) = kept.upgrade() else { return };
        let this = RemoteServers { kept };
        let is_unknown = {
            let state = this.state();
            if state.turn != turn {
                return;
            }
            let mut is_unknown = false;
            this.kept
                .now
                .send_modify(|now| is_unknown = now.servers.hear(event));
            is_unknown
        };
        if is_unknown {
            let runtime = this.kept.runtime.clone();
            runtime.spawn(async move { this.read().await });
        }
    }
}
