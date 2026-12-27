//! The plugins, as the whole app knows them (`stores/plugin-store.ts`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use fleetify_client::protocol::{
    PluginChange, PluginDetail, PluginOrder, PluginReview, PluginSecret,
};
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::plugins::{refusal, shown, GitHubPlugin, Plugins};
use gpui::{AsyncApp, Context, Entity, SharedString, Task, WeakEntity};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex};

use crate::ask::ask;
use crate::mcp::McpStore;

/// A list of the backend's, as far as it was asked for.
#[derive(Default)]
struct Reads {
    asked: usize,
    is_reading: bool,
    /// What went wrong the last time.
    error: Option<SharedString>,
    /// Which one was answered last.
    answered: watch::Sender<usize>,
}

/// How far the plugin for GitHub is, which Fleetify installs itself.
#[derive(Default)]
enum GitHubSetUp {
    /// Nobody has looked yet, or it is installed.
    #[default]
    Settled,
    Underway,
    Failed(SharedString),
}

/// Which list.
type Which = fn(&mut PluginStore) -> &mut Reads;

/// Who wants an update.
enum Wish {
    /// The user, of this one. With what they agreed to of what it has more than
    /// it says, if they did.
    One(Option<String>),
    /// The user, of all there are.
    All,
    /// Nobody: it needs no asking.
    Safe,
}

pub struct PluginStore {
    runtime: Handle,
    client: Client,
    mcp: Entity<McpStore>,
    known: Plugins,
    installs: Reads,
    sources: Reads,
    catalog: Reads,
    /// Whether the catalog that is asked for is the one that the sources have
    /// now, and not what the backend remembers of it.
    is_anew: bool,
    /// The installs that are being updated, and those that are being switched on
    /// or off.
    updating: HashSet<String>,
    switching: HashSet<String>,
    /// Held by what changes an install. The backend doesn't keep changes apart:
    /// an update would put back what is uninstalled meanwhile.
    turns: HashMap<String, Arc<Mutex<()>>>,
    /// The sources whose plugins are being read again.
    refreshing: HashSet<String>,
    is_sweeping: bool,
    github: GitHubSetUp,
}

impl PluginStore {
    pub fn new(runtime: Handle, client: Client, mcp: Entity<McpStore>) -> Self {
        Self {
            runtime,
            client,
            mcp,
            known: Plugins::default(),
            installs: Reads::default(),
            sources: Reads::default(),
            catalog: Reads::default(),
            is_anew: false,
            updating: HashSet::new(),
            switching: HashSet::new(),
            turns: HashMap::new(),
            refreshing: HashSet::new(),
            is_sweeping: false,
            github: GitHubSetUp::default(),
        }
    }

    pub fn known(&self) -> &Plugins {
        &self.known
    }

    pub fn installs_error(&self) -> Option<SharedString> {
        self.installs.error.clone()
    }

    pub fn sources_error(&self) -> Option<SharedString> {
        self.sources.error.clone()
    }

    pub fn catalog_error(&self) -> Option<SharedString> {
        self.catalog.error.clone()
    }

    pub fn is_reading_catalog(&self) -> bool {
        self.catalog.is_reading
    }

    pub fn is_updating(&self, id: &str) -> bool {
        self.updating.contains(id)
    }

    pub fn is_switching(&self, id: &str) -> bool {
        self.switching.contains(id)
    }

    pub fn is_refreshing(&self, source: &str) -> bool {
        self.refreshing.contains(source)
    }

    /// Looks at everything as the app starts, and installs the plugin for
    /// GitHub if it is missing.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        let looked = self.look(cx);
        self.github_after(looked, cx);
    }

    /// Reads everything again, the catalog from the sources themselves, and
    /// puts in the updates that need no asking. Done once it is read.
    pub fn look(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let reads = [
            self.read_installs(cx),
            self.read_sources(cx),
            self.read_catalog(true, cx),
        ];
        cx.spawn(async move |this, cx| {
            for read in reads {
                read.await;
            }
            let _ = this.update(cx, Self::sweep);
        })
    }

    /// Why the plugin for GitHub couldn't be installed.
    pub fn github_failure(&self) -> Option<SharedString> {
        match &self.github {
            GitHubSetUp::Failed(why) => Some(why.clone()),
            GitHubSetUp::Settled | GitHubSetUp::Underway => None,
        }
    }

    /// Installs the plugin for GitHub if it is missing. It says in
    /// [`Self::github_failure`] why it can't.
    pub fn set_up_github(&mut self, cx: &mut Context<Self>) {
        if matches!(self.github, GitHubSetUp::Underway) {
            return;
        }
        let reads = [self.read_installs(cx), self.read_catalog(false, cx)];
        let read = cx.spawn(async move |_, _| {
            for read in reads {
                read.await;
            }
        });
        self.github_after(read, cx);
    }

    /// The same once the plugins are `read`.
    fn github_after(&mut self, read: Task<()>, cx: &mut Context<Self>) {
        self.github = GitHubSetUp::Underway;
        cx.notify();
        cx.spawn(async move |this, cx| {
            read.await;
            let done = Self::add_github(&this, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.github = match done {
                    Ok(()) => GitHubSetUp::Settled,
                    Err(why) => {
                        tracing::warn!(%why, "the plugin for GitHub couldn't be installed");
                        GitHubSetUp::Failed(why)
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    async fn add_github(this: &WeakEntity<Self>, cx: &mut AsyncApp) -> Result<(), SharedString> {
        const MORE: &str = "The GitHub plugin ships more than its listing shows.";
        const UNLISTED: &str =
            "GitHub was set up, but the plugin list couldn't be refreshed. Retry.";
        let installing = this.update(cx, |this, cx| {
            // What was read before may be out of date, and says nothing then.
            let error = this.installs.error.as_ref().or(this.catalog.error.as_ref());
            if let Some(why) = error {
                return Err(why.clone());
            }
            let order = match this.known.github() {
                GitHubPlugin::Installed => return Ok(None),
                GitHubPlugin::Refused(why) => return Err(why.into()),
                GitHubPlugin::Missing(entry) => PluginOrder {
                    source_id: entry.source_id.clone(),
                    plugin_path: entry.path.clone(),
                    secrets: BTreeMap::new(),
                    shown: shown(&entry.manifest),
                },
            };
            Ok(Some(this.install(order, cx)))
        });
        // The app is closing.
        let Ok(installing) = installing else {
            return Ok(());
        };
        let Some(installing) = installing? else {
            return Ok(());
        };
        if installing.await?.is_some() {
            return Err(MORE.into());
        }
        let is_listed = this.read_with(cx, |this, _| {
            matches!(this.known.github(), GitHubPlugin::Installed)
        });
        if is_listed.unwrap_or(true) {
            Ok(())
        } else {
            Err(UNLISTED.into())
        }
    }

    pub fn read_installs(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let client = self.client.clone();
        let call = async move { client.plugins().await };
        self.read(|this| &mut this.installs, Plugins::list_installs, call, cx)
    }

    fn read_sources(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let client = self.client.clone();
        let call = async move { client.plugin_sources().await };
        self.read(|this| &mut this.sources, Plugins::list_sources, call, cx)
    }

    fn read_catalog(&mut self, anew: bool, cx: &mut Context<Self>) -> Task<()> {
        // This one's answer takes the place of the one that is on its way.
        self.is_anew = anew || self.is_anew && self.catalog.is_reading;
        let (client, anew) = (self.client.clone(), self.is_anew);
        let call = async move { client.plugin_catalog(anew).await };
        self.read(|this| &mut this.catalog, Plugins::list_catalog, call, cx)
    }

    /// Asks for a list, and keeps it. Done once it is here, or one that was
    /// asked for later.
    fn read<T: Send + 'static>(
        &mut self,
        which: Which,
        keep: fn(&mut Plugins, T),
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let asked = self.ask(call);
        let reads = which(self);
        reads.asked += 1;
        reads.is_reading = true;
        let nth = reads.asked;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let later = this.update(cx, |this, cx| {
                // One that was asked for later knows more.
                let reads = which(this);
                if reads.asked != nth {
                    return Some(reads.answered.subscribe());
                }
                let error = answer.map(|all| keep(&mut this.known, all)).err();
                let reads = which(this);
                reads.is_reading = false;
                reads.error = error.map(Into::into);
                reads.answered.send_replace(nth);
                cx.notify();
                None
            });
            if let Ok(Some(mut answered)) = later {
                // It fails if the app is closing.
                let _ = answered.wait_for(|answered| *answered > nth).await;
            }
        })
    }

    /// Reads where the user's own changes to plugins were moved. The notices
    /// say it too, so nobody is told if that fails.
    pub fn read_backups(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let asked = self.ask(async move { client.plugin_backups().await });
        cx.spawn(async move |this, cx| match asked.await {
            Ok(all) => {
                let _ = this.update(cx, |this, cx| {
                    let now = chrono::Utc::now().timestamp_millis();
                    this.known.list_backups(all, now);
                    cx.notify();
                });
            }
            Err(why) => tracing::debug!(why, "couldn't list the plugins' backups"),
        })
        .detach();
    }

    /// Says that the user's own changes to a plugin are in the folder `path`.
    fn notice(&mut self, plugin: &str, path: Option<String>, cx: &mut Context<Self>) {
        if let Some(path) = path {
            self.known.notice(plugin, path);
            self.read_backups(cx);
        }
    }

    pub fn dismiss_notice(&mut self, plugin: &str, cx: &mut Context<Self>) {
        self.known.dismiss_notice(plugin);
        cx.notify();
    }

    pub fn dismiss_review(&mut self, id: &str, cx: &mut Context<Self>) {
        self.known.dismiss_review(id);
        cx.notify();
    }

    pub fn forget_failures(&mut self, cx: &mut Context<Self>) {
        self.known.forget_failures();
        cx.notify();
    }

    /// The MCP servers of the plugins may have changed: lists them again, and
    /// has the backend look at them.
    fn look_at_servers(&self, cx: &mut Context<Self>) {
        self.mcp.update(cx, |mcp, cx| {
            mcp.read(cx);
            mcp.refresh(cx);
        });
    }

    /// Installs a plugin. Gives what the user has to agree to first, if there
    /// is something. Done once the plugin is in the list.
    pub fn install(
        &self,
        order: PluginOrder,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<PluginReview>, String>> {
        let client = self.client.clone();
        let asked = self.ask(async move { client.install_plugin(&order).await });
        cx.spawn(async move |this, cx| {
            let done = match asked.await? {
                PluginChange::Done(done) => done,
                PluginChange::Exceeds(found) => return Ok(Some(*found)),
                PluginChange::Held(reasons) => return Err(reasons.join("; ")),
            };
            Self::list_again(&this, cx, |this, cx| {
                if let Some(id) = &done.install_id {
                    this.notice(id, done.backup, cx);
                }
                this.look_at_servers(cx);
            })
            .await;
            Ok(None)
        })
    }

    /// What to hold while the install `id` is changed.
    fn turn(&mut self, id: &str) -> Arc<Mutex<()>> {
        self.turns.entry(id.to_owned()).or_default().clone()
    }

    /// Reads what is installed after a change, of which `kept` takes note
    /// first.
    async fn list_again(
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
        kept: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        let read = this.update(cx, |this, cx| {
            kept(this, cx);
            this.read_installs(cx)
        });
        if let Ok(read) = read {
            read.await;
        }
    }

    /// Updates an install, as the user asked. `confirmed` stands for what they
    /// agreed to of what the update has more than it says. What came of it is in
    /// [`Self::known`].
    pub fn update(&mut self, id: String, confirmed: Option<String>, cx: &mut Context<Self>) {
        let wish = Wish::One(confirmed);
        cx.spawn(async move |this, cx| Self::update_one(&this, cx, id, wish).await)
            .detach();
    }

    /// The same for all of them, one after another.
    pub fn update_all(&mut self, cx: &mut Context<Self>) {
        let all = self.known.updatable();
        self.update_each(all, || Wish::All, cx).detach();
    }

    /// Puts in the updates that need no asking, one after another.
    fn sweep(&mut self, cx: &mut Context<Self>) {
        let safe = self.known.safe_updates();
        if self.is_sweeping || safe.is_empty() {
            return;
        }
        self.is_sweeping = true;
        let swept = self.update_each(safe, || Wish::Safe, cx);
        cx.spawn(async move |this, cx| {
            swept.await;
            let _ = this.update(cx, |this, _| this.is_sweeping = false);
        })
        .detach();
    }

    fn update_each(
        &self,
        ids: Vec<String>,
        wish: fn() -> Wish,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            for id in ids {
                Self::update_one(&this, cx, id, wish()).await;
            }
        })
    }

    async fn update_one(this: &WeakEntity<Self>, cx: &mut AsyncApp, id: String, wish: Wish) {
        let turn = this.update(cx, |this, cx| {
            // Two at once would write to the same folder.
            if !this.updating.insert(id.clone()) {
                return None;
            }
            cx.notify();
            Some(this.turn(&id))
        });
        let Ok(Some(turn)) = turn else { return };
        let _turn = turn.lock().await;
        let is_asked = !matches!(wish, Wish::Safe);
        let asked = this.update(cx, |this, _| {
            // It may be gone by now, or the user has changed their mind.
            if !this.is_wanted(&id, &wish) {
                return None;
            }
            let mut shown = this.known.shown(&id);
            if let Wish::One(confirmed) = wish {
                shown.confirmed = confirmed;
            }
            let (client, id) = (this.client.clone(), id.clone());
            Some(this.ask(async move { client.update_plugin(&id, &shown, is_asked).await }))
        });
        if let Ok(Some(asked)) = asked {
            let answer = asked.await;
            Self::list_again(this, cx, |this, cx| this.keep(&id, answer, is_asked, cx)).await;
        }
        let _ = this.update(cx, |this, cx| {
            this.updating.remove(&id);
            cx.notify();
        });
    }

    /// Whether there is still an install to update as somebody wished.
    fn is_wanted(&self, id: &str, wish: &Wish) -> bool {
        let is_in = |ids: Vec<String>| ids.iter().any(|one| one == id);
        match wish {
            Wish::One(_) => self.known.install(id).is_some(),
            Wish::All => is_in(self.known.updatable()),
            Wish::Safe => is_in(self.known.safe_updates()),
        }
    }

    /// Takes note of what came of an update.
    fn keep(
        &mut self,
        id: &str,
        answer: Result<PluginChange, String>,
        is_asked: bool,
        cx: &mut Context<Self>,
    ) {
        const MORE: &str = "ships more than its listing shows";
        match answer {
            Ok(PluginChange::Done(done)) => {
                self.known.settle(id);
                self.notice(id, done.backup, cx);
                self.look_at_servers(cx);
            }
            Ok(PluginChange::Exceeds(found)) if is_asked => self.known.ask(id, *found),
            Ok(PluginChange::Exceeds(_)) => self.known.hold(id, vec![MORE.to_owned()]),
            Ok(PluginChange::Held(reasons)) => self.known.hold(id, reasons),
            Err(why) if is_asked => self.known.fail(id, why),
            Err(why) => tracing::warn!(why, "a plugin couldn't be updated"),
        }
    }

    /// Takes a plugin away, everywhere, once nothing else changes it. Done once
    /// it is out of the list.
    pub fn uninstall(&mut self, id: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let (client, of, turn) = (self.client.clone(), id.clone(), self.turn(&id));
        let call = async move { client.uninstall_plugin(&of).await };
        cx.spawn(async move |this, cx| {
            let _turn = turn.lock().await;
            let Ok(asked) = this.update(cx, |this, _| this.ask(call)) else {
                return Ok(());
            };
            let answer = asked.await;
            Self::list_again(&this, cx, |this, cx| {
                if let Ok(backup) = &answer {
                    this.known.settle(&id);
                    this.notice(&id, backup.clone(), cx);
                }
                this.mcp.update(cx, McpStore::read_quietly);
            })
            .await;
            answer.map(|_| ())
        })
    }

    /// Gives the agents what a plugin brings, or takes it from them.
    pub fn switch(
        &mut self,
        id: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if !self.switching.insert(id.clone()) {
            return Task::ready(Ok(()));
        }
        cx.notify();
        let (client, of, turn) = (self.client.clone(), id.clone(), self.turn(&id));
        let call = async move { client.enable_plugin(&of, on).await };
        cx.spawn(async move |this, cx| {
            let _turn = turn.lock().await;
            let Ok(asked) = this.update(cx, |this, _| this.ask(call)) else {
                return Ok(());
            };
            let answer = asked.await;
            Self::list_again(&this, cx, |this, cx| {
                if let Ok(backup) = &answer {
                    this.notice(&id, backup.clone(), cx);
                }
                this.mcp.update(cx, McpStore::read_quietly);
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.switching.remove(&id);
                cx.notify();
            });
            answer.map(|_| ())
        })
    }

    /// Whether a plugin's safe updates need no asking.
    pub fn let_update(
        &self,
        id: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let client = self.client.clone();
        let asked = self.ask(async move { client.set_plugin_updates(&id, on).await });
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            Self::list_again(&this, cx, |_, _| ()).await;
            answer
        })
    }

    /// Adds a repository to the sources. Done once it is in the list.
    pub fn add_source(
        &self,
        repo_url: String,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.change_sources(
            |client| async move { client.add_plugin_source(&repo_url, &name).await },
            cx,
        )
    }

    pub fn remove_source(&self, id: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        self.change_sources(
            |client| async move { client.remove_plugin_source(&id).await },
            cx,
        )
    }

    pub fn enable_source(
        &self,
        id: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.change_sources(
            |client| async move { client.enable_plugin_source(&id, on).await },
            cx,
        )
    }

    /// Changes the sources, and lists them and their plugins again. Also if
    /// that fails: it may be done all the same.
    fn change_sources<F>(
        &self,
        call: impl FnOnce(Client) -> F,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>>
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        let changed = self.ask(call(self.client.clone()));
        cx.spawn(async move |this, cx| {
            let answer = changed.await;
            let read = this.update(cx, |this, cx| {
                // The catalog may take the sources a while: it comes later.
                this.read_catalog(false, cx).detach();
                this.read_sources(cx)
            });
            if let Ok(read) = read {
                read.await;
            }
            answer
        })
    }

    /// Reads again what a source lists.
    pub fn refresh_source(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if !self.refreshing.insert(id.clone()) {
            return Task::ready(Ok(()));
        }
        cx.notify();
        let (client, of) = (self.client.clone(), id.clone());
        let asked = self.ask(async move { client.refresh_plugin_source(&of).await });
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let read = this.update(cx, |this, cx| this.read_catalog(false, cx));
            if let Ok(read) = read {
                read.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.refreshing.remove(&id);
                cx.notify();
            });
            answer
        })
    }

    /// All about the plugin at `path` in a source.
    pub fn detail(
        &self,
        source_id: String,
        path: String,
    ) -> impl Future<Output = Result<PluginDetail, String>> {
        let client = self.client.clone();
        self.ask(async move { client.plugin_detail(&source_id, &path).await })
    }

    /// The secrets that an install wants.
    pub fn secrets(&self, id: String) -> impl Future<Output = Result<Vec<PluginSecret>, String>> {
        let client = self.client.clone();
        self.ask(async move { client.plugin_secrets(&id).await })
    }

    /// Keeps the `secrets` of an install, and forgets those that are empty.
    /// Gives which it has then.
    pub fn set_secrets(
        &self,
        id: String,
        secrets: BTreeMap<String, String>,
    ) -> impl Future<Output = Result<Vec<PluginSecret>, String>> {
        let client = self.client.clone();
        self.ask(async move { client.set_plugin_secrets(&id, &secrets).await })
    }

    fn ask<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> {
        ask(&self.runtime, refusal, call)
    }
}
