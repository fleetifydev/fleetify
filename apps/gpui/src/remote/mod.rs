//! The user's servers, and ssh's questions while it connects to them.

mod prompt;

use std::future::Future;

use fleetify_client::protocol::{ConfigHost, PromptAnswer, ServerRemoved, ServerSetup, ServerTest};
use fleetify_client::servers::{follow, Following};
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::remote::{changes, refusal, Servers};
use gpui::{AsyncApp, Context, SharedString, Task, WeakEntity};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinHandle};

pub use self::prompt::Prompts;

/// What is done with the connection to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Connect,
    Disconnect,
    /// Look again what there is.
    Probe,
}

pub struct RemoteServers {
    runtime: Handle,
    client: Client,
    /// Whose they are, once that was asked.
    account: Option<Option<String>>,
    known: Servers,
    /// Why they couldn't be read.
    error: Option<SharedString>,
    answers: Option<mpsc::Sender<PromptAnswer>>,
    following: Task<()>,
    reading: Task<()>,
}

impl RemoteServers {
    pub fn new(runtime: Handle, client: Client) -> Self {
        Self {
            runtime,
            client,
            account: None,
            known: Servers::default(),
            error: None,
            answers: None,
            following: Task::ready(()),
            reading: Task::ready(()),
        }
    }

    pub fn known(&self) -> &Servers {
        &self.known
    }

    pub fn error(&self) -> Option<SharedString> {
        self.error.clone()
    }

    /// Follows the servers of `account`, and forgets those of another.
    pub fn follow(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        if self.account.as_ref() == Some(&account) {
            return;
        }
        self.account = Some(account);
        self.known = Servers::default();
        self.error = None;
        self.reading = Task::ready(());
        let (
            Following {
                mut events,
                answers,
            },
            task,
        ) = follow(self.client.transport());
        self.answers = Some(answers);
        self.runtime.spawn(task);
        self.following = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let told = this.update(cx, |this, cx| {
                    if this.known.hear(event) {
                        this.read(cx);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        cx.notify();
    }

    /// Reads the list again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let asked = self.ask(async move { client.servers().await });
        self.reading = cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(all) => {
                        this.known.list(all);
                        this.error = None;
                    }
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        });
    }

    /// Does something about a connection. How it goes comes as its state.
    pub fn run(&self, deed: Deed, id: &str) -> impl Future<Output = Result<(), String>> {
        let (client, id) = (self.client.clone(), id.to_owned());
        self.ask(async move {
            match deed {
                Deed::Connect => client.connect_server(&id).await,
                Deed::Disconnect => client.disconnect_server(&id).await,
                Deed::Probe => client.probe_server(&id).await,
            }
        })
    }

    /// Tries out a server that isn't saved, until the future is dropped.
    pub fn test(&self, setup: ServerSetup) -> impl Future<Output = Result<ServerTest, String>> {
        let client = self.client.clone();
        let mut test = Stops(
            self.runtime
                .spawn(async move { client.test_server(&setup).await }),
        );
        async move { answered((&mut test.0).await) }
    }

    /// Saves a new server, or what is new about the server `id`. `tested` is
    /// what was tried out before, and what became of it. Goes on for as long as
    /// the task is kept.
    pub fn save(
        &self,
        id: Option<&str>,
        setup: ServerSetup,
        tested: Option<(ServerSetup, ServerTest)>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let change = match id.map(|id| self.known.get(id)) {
            Some(Some(server)) => Some((server.id.clone(), changes(&setup, &server.setup))),
            // Removed, or another account's.
            Some(None) => return Task::ready(Err("This server is no longer saved.".to_owned())),
            None => None,
        };
        if matches!(&change, Some((_, change)) if change.is_empty()) {
            return Task::ready(Ok(()));
        }
        let client = self.client.clone();
        let asked = self.ask(async move {
            match change {
                Some((id, change)) => client.change_server(&id, change).await,
                None => client.add_server(&setup).await,
            }
        });
        let account = self.account.clone();
        cx.spawn(async move |this, cx| {
            let saved = asked.await?;
            update_of(&this, &account, cx, |this| {
                this.known.keep(saved, tested);
            });
            Ok(())
        })
    }

    /// Forgets a server. Why not, if it stays.
    pub fn remove(&self, id: &str, cx: &mut Context<Self>) -> Task<Result<ServerRemoved, String>> {
        let (client, id) = (self.client.clone(), id.to_owned());
        let removed = id.clone();
        let asked = self.ask(async move { client.remove_server(&id).await });
        let account = self.account.clone();
        cx.spawn(async move |this, cx| {
            let answer = asked.await?;
            if answer == ServerRemoved::Gone {
                update_of(&this, &account, cx, |this| this.known.remove(&removed));
            }
            Ok(answer)
        })
    }

    /// The hosts of the user's ssh config that aren't saved yet.
    pub fn hosts(&self) -> impl Future<Output = Result<Vec<ConfigHost>, String>> {
        let client = self.client.clone();
        self.ask(async move { client.ssh_config_hosts().await })
    }

    /// Asks the question `id` now.
    pub fn open_prompt(&mut self, id: &str, cx: &mut Context<Self>) {
        self.known.open_prompt(id);
        cx.notify();
    }

    /// Answers a question. `None` cancels what asks it.
    fn answer(&mut self, id: &str, answer: Option<String>, cx: &mut Context<Self>) {
        self.known.drop_prompt(id);
        if let Some(answers) = &self.answers {
            let id = id.to_owned();
            // Without a socket nobody is there to take it, and the question
            // comes again.
            let _ = answers.try_send(PromptAnswer { id, answer });
        }
        cx.notify();
    }

    /// Has the core make a call. It is made whether its answer is waited for or
    /// not.
    fn ask<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> {
        let call = self.runtime.spawn(call);
        async move { answered(call.await) }
    }
}

fn answered<T>(answer: Result<Result<T, ClientError>, JoinError>) -> Result<T, String> {
    match answer {
        Ok(answer) => answer.map_err(|error| refusal(&error)),
        Err(error) => Err(error.to_string()),
    }
}

/// Changes what is known, unless it is of another account by now.
fn update_of(
    servers: &WeakEntity<RemoteServers>,
    account: &Option<Option<String>>,
    cx: &mut AsyncApp,
    change: impl FnOnce(&mut RemoteServers),
) {
    let _ = servers.update(cx, |this, cx| {
        if this.account == *account {
            change(this);
            cx.notify();
        }
    });
}

/// Work that stops when nobody waits for it any more.
struct Stops<T>(JoinHandle<T>);

impl<T> Drop for Stops<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
