//! The MCP servers that every agent gets, as the window shows them.

use std::future::Future;
use std::path::PathBuf;

use fleetify_client::protocol::McpBundle;
use fleetify_client::Client;
use fleetify_host::mcp_servers::{self, Known};
use fleetify_viewmodel::mcp::McpServers;
use fleetify_viewmodel::plugins::uses_github;
use gpui::{Context, SharedString, Task};
use serde_json::{Map, Value};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::ask::run;

pub struct McpStore {
    runtime: Handle,
    servers: mcp_servers::McpStore,
    changes: watch::Receiver<Known>,
    /// How they were when they last changed.
    now: Known,
    _follows: Task<()>,
}

impl McpStore {
    pub fn new(runtime: Handle, client: Client, cx: &mut Context<Self>) -> Self {
        let servers = mcp_servers::McpStore::new(client, runtime.clone());
        let changes = servers.watch();
        let mut changed = changes.clone();
        let follows = cx.spawn(async move |this, cx| {
            while changed.changed().await.is_ok() {
                if this.update(cx, Self::catch_up).is_err() {
                    return;
                }
            }
        });
        Self {
            runtime,
            servers,
            changes,
            now: Known::default(),
            _follows: follows,
        }
    }

    /// What the whole app has of them.
    pub fn shared(&self) -> mcp_servers::McpStore {
        self.servers.clone()
    }

    pub fn known(&self) -> &McpServers {
        &self.now.servers
    }

    pub fn error(&self) -> Option<SharedString> {
        self.now.error.clone().map(Into::into)
    }

    pub fn is_reading(&self) -> bool {
        self.now.is_reading
    }

    pub fn is_refreshing(&self) -> bool {
        self.now.is_refreshing
    }

    /// Shows how they are now. What is changed here shows at once.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.now.clone_from(&self.changes.borrow());
        cx.notify();
    }

    /// Reads the list again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.servers.read();
        self.catch_up(cx);
    }

    /// The same, and what went wrong before still shows.
    pub fn read_quietly(&mut self, cx: &mut Context<Self>) {
        self.servers.read_quietly();
        self.catch_up(cx);
    }

    /// Has the backend look at all of them, and reads the list again: somebody
    /// may have changed the file they are saved in.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.servers.refresh();
        self.catch_up(cx);
    }

    /// Has the backend look at one. Goes on whether it is waited for or not.
    pub fn probe(&mut self, name: &str, cx: &mut Context<Self>) -> Task<()> {
        let probed = self.servers.probe(name);
        self.catch_up(cx);
        cx.spawn(async move |this, cx| {
            // It says itself what went wrong.
            let _ = probed.await;
            let _ = this.update(cx, Self::catch_up);
        })
    }

    /// Has the backend look at those that use the GitHub sign-in.
    pub fn probe_github(&mut self, cx: &mut Context<Self>) {
        let all = self.known().all().iter();
        let all = all.filter(|server| uses_github(server));
        let names: Vec<_> = all.map(|server| server.name.clone()).collect();
        for name in names {
            // It goes on by itself.
            drop(self.probe(&name, cx));
        }
    }

    /// Saves a server, a new one or in place of the one with its name. Goes on
    /// whether it is waited for or not.
    pub fn save(
        &self,
        name: String,
        config: Map<String, Value>,
        is_new: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let servers = self.servers.clone();
        self.change(
            async move { servers.save(&name, &config, is_new).await },
            cx,
        )
    }

    pub fn remove(&self, name: &str, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (servers, name) = (self.servers.clone(), name.to_owned());
        self.change(async move { servers.remove(&name).await }, cx)
    }

    /// Begins a sign-in. Gives the page where the user goes on with it.
    pub fn sign_in(&self, name: &str) -> impl Future<Output = Result<String, String>> {
        let (servers, name) = (self.servers.clone(), name.to_owned());
        run(&self.runtime, async move { servers.sign_in(&name).await })
    }

    pub fn sign_out(&self, name: &str) -> impl Future<Output = Result<(), String>> {
        let (servers, name) = (self.servers.clone(), name.to_owned());
        run(&self.runtime, async move { servers.sign_out(&name).await })
    }

    /// The file they are saved in.
    pub fn file(&self) -> impl Future<Output = Result<String, String>> {
        let servers = self.servers.clone();
        run(&self.runtime, async move { servers.file().await })
    }

    pub fn open_file(&self) -> impl Future<Output = Result<(), String>> {
        let servers = self.servers.clone();
        run(&self.runtime, async move { servers.open_file().await })
    }

    /// Has the backend read the MCP bundle at `path`.
    pub fn read_bundle(&self, path: PathBuf) -> impl Future<Output = Result<McpBundle, String>> {
        let servers = self.servers.clone();
        run(
            &self.runtime,
            async move { servers.read_bundle(&path).await },
        )
    }

    /// Installs the bundle `id` with what the user set. Its server shows then,
    /// and is looked at.
    pub fn install(
        &self,
        id: String,
        settings: Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let servers = self.servers.clone();
        self.change(async move { servers.install(&id, &settings).await }, cx)
    }

    /// Has the core change something, which shows before it is said to be done.
    fn change(
        &self,
        work: impl Future<Output = Result<(), String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let done = run(&self.runtime, work);
        cx.spawn(async move |this, cx| {
            let answer = done.await;
            let _ = this.update(cx, Self::catch_up);
            answer
        })
    }
}
