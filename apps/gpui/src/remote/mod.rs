//! The user's servers, and ssh's questions while it connects to them.

mod prompt;

use std::future::Future;

use fleetify_client::protocol::{ConfigHost, ServerRemoved, ServerSetup, ServerTest};
use fleetify_client::Client;
use fleetify_host::remote_servers::{self, Known};
use fleetify_viewmodel::remote::{Deed, Servers};
use gpui::{Context, SharedString, Task};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::{JoinError, JoinHandle};

pub use self::prompt::Prompts;

/// The servers as the window shows them.
pub struct RemoteServers {
    runtime: Handle,
    servers: remote_servers::RemoteServers,
    changes: watch::Receiver<Known>,
    /// How they were when they last changed.
    now: Known,
    _follows: Task<()>,
}

impl RemoteServers {
    /// Follows the servers of `account`.
    pub fn new(
        runtime: Handle,
        client: Client,
        account: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let servers = remote_servers::RemoteServers::new(client, runtime.clone());
        servers.follow(account);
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

    pub fn known(&self) -> &Servers {
        &self.now.servers
    }

    pub fn error(&self) -> Option<SharedString> {
        self.now.error.clone().map(Into::into)
    }

    /// Shows how they are now. What is changed here shows at once.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.now.clone_from(&self.changes.borrow());
        cx.notify();
    }

    /// Reads the list again.
    pub fn read(&self) {
        let servers = self.servers.clone();
        self.runtime.spawn(async move { servers.read().await });
    }

    /// Does something about a connection. How it goes comes as its state.
    pub fn run(&self, deed: Deed, id: &str) -> impl Future<Output = Result<(), String>> {
        let (servers, id) = (self.servers.clone(), id.to_owned());
        self.ask(async move { servers.run(deed, &id).await })
    }

    /// Tries out a server that isn't saved, until the future is dropped.
    pub fn test(&self, setup: ServerSetup) -> impl Future<Output = Result<ServerTest, String>> {
        let servers = self.servers.clone();
        let test = self.runtime.spawn(async move { servers.test(setup).await });
        let mut test = Stops(test);
        async move { answered((&mut test.0).await) }
    }

    /// Saves a new server, or what is new about the server `id`. `tested` is
    /// what was tried out before, and what became of it.
    pub fn save(
        &self,
        id: Option<String>,
        setup: ServerSetup,
        tested: Option<(ServerSetup, ServerTest)>,
    ) -> impl Future<Output = Result<(), String>> {
        let servers = self.servers.clone();
        self.ask(async move { servers.save(id.as_deref(), setup, tested).await })
    }

    /// Forgets a server. Why not, if it stays.
    pub fn remove(&self, id: &str) -> impl Future<Output = Result<ServerRemoved, String>> {
        let (servers, id) = (self.servers.clone(), id.to_owned());
        self.ask(async move { servers.remove(&id).await })
    }

    /// The hosts of the user's ssh config that aren't saved yet.
    pub fn hosts(&self) -> impl Future<Output = Vec<ConfigHost>> {
        let servers = self.servers.clone();
        let asked = self.runtime.spawn(async move { servers.hosts().await });
        async move { asked.await.unwrap_or_default() }
    }

    /// Asks the question `id` now.
    pub fn open_prompt(&mut self, id: &str, cx: &mut Context<Self>) {
        self.servers.open_prompt(id);
        self.catch_up(cx);
    }

    /// Answers a question. `None` cancels what asks it.
    fn answer(&mut self, id: &str, answer: Option<String>, cx: &mut Context<Self>) {
        self.servers.answer(id, answer);
        self.catch_up(cx);
    }

    /// Has the core do something. It is done whether that is waited for or not.
    fn ask<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> {
        let work = self.runtime.spawn(work);
        async move { answered(work.await) }
    }
}

fn answered<T>(answer: Result<Result<T, String>, JoinError>) -> Result<T, String> {
    answer.unwrap_or_else(|error| Err(error.to_string()))
}

/// Work that stops when nobody waits for it any more.
struct Stops<T>(JoinHandle<T>);

impl<T> Drop for Stops<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
