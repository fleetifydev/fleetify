//! The user's servers, and ssh's questions while it connects to them.

mod prompt;

use std::future::Future;

use fleetify_client::protocol::{Attachment, ConfigHost, ServerRemoved, ServerSetup, ServerTest};
use fleetify_client::Client;
use fleetify_host::remote_servers::{self, Known};
use fleetify_host::server_folders::ServerFolders;
use fleetify_viewmodel::chat::RefusalCard;
use fleetify_viewmodel::remote::attached::Change;
use fleetify_viewmodel::remote::{Deed, Servers};
use gpui::{Context, SharedString, Task};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use self::prompt::Prompts;
use crate::ask::{done, run};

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

    /// The servers themselves, for what works with them out of the window's sight.
    pub fn kept(&self) -> remote_servers::RemoteServers {
        self.servers.clone()
    }

    pub fn known(&self) -> &Servers {
        &self.now.servers
    }

    pub fn error(&self) -> Option<SharedString> {
        self.now.error.clone().map(Into::into)
    }

    /// Changes the servers whose tools the agent of `session` gets.
    pub fn attach(
        &self,
        session: &str,
        change: Change,
    ) -> impl Future<Output = Result<Vec<Attachment>, String>> {
        let (own, session) = (self.servers.clone(), session.to_owned());
        run(
            &self.runtime,
            async move { own.attach(&session, change).await },
        )
    }

    /// Their folders, for one who picks from them.
    pub fn folders(&self) -> ServerFolders {
        ServerFolders::new(self.servers.clone(), self.runtime.clone())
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
        run(&self.runtime, async move { servers.run(deed, &id).await })
    }

    /// Shows what ssh asks for the server `id`, or connects to it, which has ssh
    /// ask.
    pub fn sign_in(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(question) = self.known().question_of(id).map(str::to_owned) {
            return self.open_prompt(&question, cx);
        }
        // How it goes comes as the connection's state.
        drop(self.run(Deed::Connect, id));
    }

    /// Whether what `card` was refused for is fixed by now.
    pub fn is_fixed(
        &self,
        card: &RefusalCard,
        folder: Option<String>,
    ) -> impl Future<Output = Result<bool, String>> {
        let (servers, card) = (self.servers.clone(), card.clone());
        run(&self.runtime, async move {
            servers.is_fixed(&card, folder).await
        })
    }

    /// Tries out a server that isn't saved, until the future is dropped.
    pub fn test(&self, setup: ServerSetup) -> impl Future<Output = Result<ServerTest, String>> {
        let servers = self.servers.clone();
        let test = self.runtime.spawn(async move { servers.test(setup).await });
        let mut test = Stops(test);
        async move { done((&mut test.0).await) }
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
        run(&self.runtime, async move {
            servers.save(id.as_deref(), setup, tested).await
        })
    }

    /// Forgets a server. Why not, if it stays.
    pub fn remove(&self, id: &str) -> impl Future<Output = Result<ServerRemoved, String>> {
        let (servers, id) = (self.servers.clone(), id.to_owned());
        run(&self.runtime, async move { servers.remove(&id).await })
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
}

/// Work that stops when nobody waits for it any more.
struct Stops<T>(JoinHandle<T>);

impl<T> Drop for Stops<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
