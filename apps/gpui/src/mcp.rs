//! The MCP servers that every agent gets, as the whole app knows them.

use std::future::Future;
use std::path::PathBuf;

use fleetify_client::protocol::McpBundle;
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::mcp::{refusal, McpServers};
use fleetify_viewmodel::plugins::uses_github;
use fleetify_viewmodel::Collation;
use gpui::{Context, SharedString, Task};
use serde_json::{Map, Value};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::ask::ask;

/// The most that the backend takes of a bundle.
const BUNDLE_LIMIT: u64 = 100 * 1024 * 1024;

pub struct McpStore {
    runtime: Handle,
    client: Client,
    order: Collation,
    known: McpServers,
    /// How often this app has changed the list.
    changes: usize,
    /// What went wrong the last time they were read or looked at.
    error: Option<SharedString>,
    reading: Option<Task<()>>,
    refreshing: Option<Task<()>>,
}

impl McpStore {
    pub fn new(runtime: Handle, client: Client) -> Self {
        Self {
            runtime,
            client,
            order: Collation::new("en-US"),
            known: McpServers::default(),
            changes: 0,
            error: None,
            reading: None,
            refreshing: None,
        }
    }

    pub fn known(&self) -> &McpServers {
        &self.known
    }

    pub fn error(&self) -> Option<SharedString> {
        self.error.clone()
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    pub fn is_refreshing(&self) -> bool {
        self.refreshing.is_some()
    }

    /// Reads the list again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.read_quietly(cx);
    }

    /// The same, and what went wrong before still shows.
    pub fn read_quietly(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let changes = self.changes;
        let asked = self.ask(async move { client.mcp_servers().await });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match answer {
                    // The list may be from before the change.
                    Ok(_) if this.changes != changes => return this.read_quietly(cx),
                    Ok(all) => this.known.list(all, &this.order),
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Has the backend look at all of them, and reads the list again: somebody
    /// may have changed the file they are saved in.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let asked = self.ask(async move { client.probe_mcp_servers().await });
        self.refreshing = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = None;
                this.read(cx);
                if let Err(why) = answer {
                    this.error = Some(why.into());
                }
            });
        }));
        cx.notify();
    }

    /// Has the backend look at one. Goes on whether it is waited for or not.
    pub fn probe(&mut self, name: &str, cx: &mut Context<Self>) -> impl Future<Output = ()> {
        self.known.check(name);
        cx.notify();
        let (client, name) = (self.client.clone(), name.to_owned());
        let probed = name.clone();
        let asked = self.ask(async move { client.probe_mcp_server(&probed).await });
        let (done, is_done) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let found = asked.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(why) = &found {
                    this.error = Some(why.clone().into());
                }
                this.known.found(&name, found);
                cx.notify();
            });
            // Nobody may wait for it.
            let _ = done.send(());
        })
        .detach();
        async move {
            let _ = is_done.await;
        }
    }

    /// Has the backend look at those that use the GitHub sign-in.
    pub fn probe_github(&mut self, cx: &mut Context<Self>) {
        let all = self.known.all().iter().filter(|server| uses_github(server));
        let names: Vec<_> = all.map(|server| server.name.clone()).collect();
        for name in names {
            // It goes on by itself.
            drop(self.probe(&name, cx));
        }
    }

    /// Saves a server, a new one or in place of the one with its name. Goes on
    /// for as long as the task is kept.
    pub fn save(
        &self,
        name: String,
        config: Map<String, Value>,
        is_new: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let client = self.client.clone();
        let asked = self.ask(async move {
            if is_new {
                client.add_mcp_server(&name, &config).await
            } else {
                client.set_mcp_server(&name, &config).await
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = asked.await?;
            let _ = this.update(cx, |this, cx| {
                this.changes += 1;
                this.known.keep(saved, &this.order);
                cx.notify();
            });
            Ok(())
        })
    }

    pub fn remove(&self, name: &str, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (client, name) = (self.client.clone(), name.to_owned());
        let removed = name.clone();
        let asked = self.ask(async move { client.remove_mcp_server(&name).await });
        cx.spawn(async move |this, cx| {
            asked.await?;
            let _ = this.update(cx, |this, cx| {
                this.changes += 1;
                this.known.remove(&removed);
                cx.notify();
            });
            Ok(())
        })
    }

    /// Begins a sign-in. Gives the page where the user goes on with it.
    pub fn sign_in(&self, name: &str) -> impl Future<Output = Result<String, String>> {
        let (client, name) = (self.client.clone(), name.to_owned());
        self.ask(async move { client.sign_in_to_mcp_server(&name).await })
    }

    pub fn sign_out(&self, name: &str) -> impl Future<Output = Result<(), String>> {
        let (client, name) = (self.client.clone(), name.to_owned());
        self.ask(async move { client.sign_out_of_mcp_server(&name).await })
    }

    /// The file they are saved in.
    pub fn file(&self) -> impl Future<Output = Result<String, String>> {
        let client = self.client.clone();
        self.ask(async move { client.mcp_file().await })
    }

    pub fn open_file(&self) -> impl Future<Output = Result<(), String>> {
        let client = self.client.clone();
        self.ask(async move { client.open_mcp_file().await })
    }

    /// Has the backend read the MCP bundle at `path`.
    pub fn read_bundle(&self, path: PathBuf) -> impl Future<Output = Result<McpBundle, String>> {
        let client = self.client.clone();
        let read = self.runtime.spawn(async move {
            let about = tokio::fs::metadata(&path).await;
            let about = about.map_err(|error| error.to_string())?;
            if about.len() > BUNDLE_LIMIT {
                return Err("The file is larger than 100 MB.".to_owned());
            }
            let file = tokio::fs::read(&path).await;
            let file = file.map_err(|error| error.to_string())?;
            let bundle = client.read_mcp_bundle(file.into()).await;
            bundle.map_err(|error| refusal(&error))
        });
        async move { read.await.unwrap_or_else(|error| Err(error.to_string())) }
    }

    /// Installs the bundle `id` with what the user set. Its server shows then,
    /// and is looked at.
    pub fn install(
        &self,
        id: String,
        settings: Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let client = self.client.clone();
        let asked = self.ask(async move { client.install_mcp_bundle(&id, &settings).await });
        cx.spawn(async move |this, cx| {
            asked.await?;
            let _ = this.update(cx, |this, cx| {
                this.read(cx);
                this.refresh(cx);
            });
            Ok(())
        })
    }

    fn ask<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> {
        ask(&self.runtime, refusal, call)
    }
}
