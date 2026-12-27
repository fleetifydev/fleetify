//! The MCP servers that every agent gets (`stores/mcp-store.ts`). One for the
//! whole app. What an error says is for the user.
//!
//! What a server is set up with can hold secrets, and so can what a bundle is
//! told: none of it is noted.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::McpBundle;
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::mcp::{refusal, McpServers};
use fleetify_viewmodel::plugins::uses_github;
use fleetify_viewmodel::Collation;
use serde_json::{Map, Value};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// The most that the backend takes of a bundle.
const BUNDLE_LIMIT: u64 = 100 * 1024 * 1024;

/// What is known of the servers.
#[derive(Clone, Default)]
pub struct Known {
    pub servers: McpServers,
    /// What went wrong the last time they were read or looked at.
    pub error: Option<String>,
    pub is_reading: bool,
    /// The backend looks at all of them.
    pub is_refreshing: bool,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct McpStore {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    order: Collation,
    now: watch::Sender<Known>,
    state: Mutex<State>,
}

/// How often something was done. What was asked for later knows more.
#[derive(Default)]
struct State {
    reads: usize,
    refreshes: usize,
    /// This app changed the list. One that was asked for before that doesn't
    /// know of it.
    changes: usize,
}

impl McpStore {
    pub fn new(client: Client, runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                runtime,
                order: Collation::new("en-US"),
                now: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Known> {
        self.kept.now.subscribe()
    }

    /// Reads the list again.
    pub fn read(&self) {
        self.start_reading(&mut self.state(), true);
    }

    /// The same, and what went wrong before still shows.
    pub fn read_quietly(&self) {
        self.start_reading(&mut self.state(), false);
    }

    fn start_reading(&self, state: &mut State, forgets: bool) {
        state.reads += 1;
        self.kept.now.send_modify(|now| {
            now.is_reading = true;
            if forgets {
                now.error = None;
            }
        });
        let (this, nth) = (self.clone(), state.reads);
        self.kept.runtime.spawn(async move { this.list(nth).await });
    }

    async fn list(&self, nth: usize) {
        loop {
            let changes = self.state().changes;
            let answer = self.kept.client.mcp_servers().await;
            let state = self.state();
            if state.reads != nth {
                return;
            }
            if answer.is_ok() && state.changes != changes {
                continue;
            }
            self.kept.now.send_modify(|now| {
                now.is_reading = false;
                match answer {
                    Ok(all) => now.servers.list(all, &self.kept.order),
                    Err(why) => now.error = Some(refusal(&why)),
                }
            });
            return;
        }
    }

    /// Has the backend look at all of them, and reads the list again: somebody
    /// may have changed the file they are saved in.
    pub fn refresh(&self) {
        let nth = {
            let mut state = self.state();
            state.refreshes += 1;
            self.kept.now.send_modify(|now| now.is_refreshing = true);
            state.refreshes
        };
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let answer = this.kept.client.probe_mcp_servers().await;
            let mut state = this.state();
            if state.refreshes != nth {
                return;
            }
            this.start_reading(&mut state, true);
            this.kept.now.send_modify(|now| {
                now.is_refreshing = false;
                now.error = answer.err().map(|why| refusal(&why));
            });
        });
    }

    /// Has the backend look at one. Goes on whether it is waited for or not.
    pub fn probe(&self, name: &str) -> JoinHandle<()> {
        self.kept.now.send_modify(|now| now.servers.check(name));
        let (this, name) = (self.clone(), name.to_owned());
        self.kept.runtime.spawn(async move {
            let found = this.kept.client.probe_mcp_server(&name).await;
            let found = found.map_err(|why| refusal(&why));
            this.kept.now.send_modify(|now| {
                if let Err(why) = &found {
                    now.error = Some(why.clone());
                }
                now.servers.found(&name, found);
            });
        })
    }

    /// Has the backend look at those that use the GitHub sign-in.
    pub fn probe_github(&self) {
        let names: Vec<String> = {
            let now = self.kept.now.borrow();
            let all = now.servers.all().iter();
            let all = all.filter(|server| uses_github(server));
            all.map(|server| server.name.clone()).collect()
        };
        for name in names {
            // It goes on by itself.
            drop(self.probe(&name));
        }
    }

    /// Saves a server, a new one or in place of the one with its name.
    ///
    /// # Errors
    ///
    /// When it couldn't be saved.
    pub async fn save(
        &self,
        name: &str,
        config: &Map<String, Value>,
        is_new: bool,
    ) -> Result<(), String> {
        let client = &self.kept.client;
        let saved = if is_new {
            client.add_mcp_server(name, config).await
        } else {
            client.set_mcp_server(name, config).await
        };
        let saved = saved.map_err(|why| refusal(&why))?;
        self.change(|servers| servers.keep(saved, &self.kept.order));
        Ok(())
    }

    /// Forgets a server.
    ///
    /// # Errors
    ///
    /// When it couldn't be removed.
    pub async fn remove(&self, name: &str) -> Result<(), String> {
        said(self.kept.client.remove_mcp_server(name)).await?;
        self.change(|servers| servers.remove(name));
        Ok(())
    }

    /// Begins a sign-in. Gives the page where the user goes on with it.
    ///
    /// # Errors
    ///
    /// When the server can't be signed in to.
    pub async fn sign_in(&self, name: &str) -> Result<String, String> {
        said(self.kept.client.sign_in_to_mcp_server(name)).await
    }

    /// # Errors
    ///
    /// When the backend refuses it.
    pub async fn sign_out(&self, name: &str) -> Result<(), String> {
        said(self.kept.client.sign_out_of_mcp_server(name)).await
    }

    /// The file they are saved in.
    ///
    /// # Errors
    ///
    /// When the backend can't say.
    pub async fn file(&self) -> Result<String, String> {
        said(self.kept.client.mcp_file()).await
    }

    /// Opens that file in what the user has for it.
    ///
    /// # Errors
    ///
    /// When it can't be opened.
    pub async fn open_file(&self) -> Result<(), String> {
        said(self.kept.client.open_mcp_file()).await
    }

    /// Has the backend read the MCP bundle at `path`.
    ///
    /// # Errors
    ///
    /// When the file can't be read, is too large, or isn't a bundle.
    pub async fn read_bundle(&self, path: &Path) -> Result<McpBundle, String> {
        let about = tokio::fs::metadata(path).await;
        let about = about.map_err(|error| error.to_string())?;
        if about.len() > BUNDLE_LIMIT {
            return Err("The file is larger than 100 MB.".to_owned());
        }
        let file = tokio::fs::read(path).await;
        let file = file.map_err(|error| error.to_string())?;
        said(self.kept.client.read_mcp_bundle(file.into())).await
    }

    /// Installs the bundle `id` with what the user set. Its server shows then,
    /// and is looked at.
    ///
    /// # Errors
    ///
    /// When it couldn't be installed.
    pub async fn install(&self, id: &str, settings: &Map<String, Value>) -> Result<(), String> {
        said(self.kept.client.install_mcp_bundle(id, settings)).await?;
        self.read();
        self.refresh();
        Ok(())
    }

    fn change(&self, change: impl FnOnce(&mut McpServers)) {
        let mut state = self.state();
        state.changes += 1;
        self.kept.now.send_modify(|now| change(&mut now.servers));
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two uses, whoever panicked with it.
        let state = self.kept.state.lock();
        state.unwrap_or_else(PoisonError::into_inner)
    }
}

async fn said<T>(call: impl Future<Output = Result<T, ClientError>>) -> Result<T, String> {
    call.await.map_err(|why| refusal(&why))
}
