//! The plugins (`stores/plugin-store.ts`), as the whole app knows them. What an
//! error says is for the user.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use fleetify_client::protocol::{
    PluginChange, PluginDetail, PluginOrder, PluginReview, PluginSecret,
};
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::plugins::{refusal, shown, GitHubPlugin, Plugins};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::mcp_servers::McpStore;

/// What is known of the plugins.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub plugins: Plugins,
    /// Why a list couldn't be read the last time.
    pub installs_error: Option<String>,
    pub sources_error: Option<String>,
    pub catalog_error: Option<String>,
    pub is_reading_catalog: bool,
    /// The installs that are being updated, and those that are being switched on
    /// or off.
    pub updating: HashSet<String>,
    pub switching: HashSet<String>,
    /// The sources whose plugins are being read again.
    pub refreshing: HashSet<String>,
    /// Why the plugin for GitHub couldn't be installed.
    pub github_failure: Option<String>,
}

/// A list of the backend's.
#[derive(Clone, Copy)]
enum List {
    Installs,
    Sources,
    Catalog,
}

/// How far one was asked for.
#[derive(Default)]
struct Reads {
    asked: usize,
    is_reading: bool,
    /// Which one was answered last.
    answered: watch::Sender<usize>,
}

/// Who wants an update.
#[derive(Clone)]
enum Wish {
    /// The user, of this one. With what they agreed to of what it has more than
    /// it says, if they did.
    One(Option<String>),
    /// The user, of all there are.
    All,
    /// Nobody: it needs no asking.
    Safe,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct PluginStore {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    mcp: McpStore,
    now: watch::Sender<Known>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    installs: Reads,
    sources: Reads,
    catalog: Reads,
    /// Whether the catalog that is asked for is the one that the sources have
    /// now, and not what the backend remembers of it.
    is_anew: bool,
    /// Held by what changes an install. The backend doesn't keep changes apart:
    /// an update would put back what is uninstalled meanwhile.
    turns: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    is_sweeping: bool,
    /// The plugin for GitHub, which Fleetify installs itself, is on its way.
    is_adding_github: bool,
}

impl State {
    fn reads(&mut self, list: List) -> &mut Reads {
        match list {
            List::Installs => &mut self.installs,
            List::Sources => &mut self.sources,
            List::Catalog => &mut self.catalog,
        }
    }
}

impl Known {
    fn error(&mut self, list: List) -> &mut Option<String> {
        match list {
            List::Installs => &mut self.installs_error,
            List::Sources => &mut self.sources_error,
            List::Catalog => &mut self.catalog_error,
        }
    }
}

impl PluginStore {
    pub fn new(client: Client, runtime: Handle, mcp: McpStore) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                runtime,
                mcp,
                now: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Known> {
        self.kept.now.subscribe()
    }

    /// Looks at everything as the app starts, and installs the plugin for
    /// GitHub if it is missing.
    pub fn start(&self) {
        self.state().is_adding_github = true;
        let (this, looked) = (self.clone(), self.look());
        self.kept.runtime.spawn(async move {
            // It fails if the app is closing.
            let _ = looked.await;
            this.add_github().await;
        });
    }

    /// Reads everything again, the catalog from the sources themselves, and
    /// puts in the updates that need no asking. Done once it is read.
    pub fn look(&self) -> JoinHandle<()> {
        let reads = (
            self.read_installs(),
            self.read_sources(),
            self.read_catalog(true),
        );
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            tokio::join!(reads.0, reads.1, reads.2);
            this.sweep();
        })
    }

    /// Installs the plugin for GitHub if it is missing. [`Known::github_failure`]
    /// says why it can't.
    pub fn set_up_github(&self) {
        if std::mem::replace(&mut self.state().is_adding_github, true) {
            return;
        }
        self.kept
            .now
            .send_if_modified(|now| now.github_failure.take().is_some());
        let reads = (self.read_installs(), self.read_catalog(false));
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            tokio::join!(reads.0, reads.1);
            this.add_github().await;
        });
    }

    /// The same once the plugins are read.
    async fn add_github(&self) {
        let failure = self.install_github().await.err();
        if let Some(why) = &failure {
            tracing::warn!(%why, "the plugin for GitHub couldn't be installed");
        }
        self.state().is_adding_github = false;
        self.kept
            .now
            .send_modify(|now| now.github_failure = failure);
    }

    async fn install_github(&self) -> Result<(), String> {
        const MORE: &str = "The GitHub plugin ships more than its listing shows.";
        const UNLISTED: &str =
            "GitHub was set up, but the plugin list couldn't be refreshed. Retry.";
        let order = {
            let now = self.kept.now.borrow();
            // What was read before may be out of date, and says nothing then.
            let error = now.installs_error.as_ref().or(now.catalog_error.as_ref());
            if let Some(why) = error {
                return Err(why.clone());
            }
            match now.plugins.github() {
                GitHubPlugin::Installed => return Ok(()),
                GitHubPlugin::Refused(why) => return Err(why.to_owned()),
                GitHubPlugin::Missing(entry) => PluginOrder {
                    source_id: entry.source_id.clone(),
                    plugin_path: entry.path.clone(),
                    secrets: BTreeMap::new(),
                    shown: shown(&entry.manifest),
                },
            }
        };
        if self.put_in(order).await?.is_some() {
            return Err(MORE.to_owned());
        }
        if matches!(
            self.kept.now.borrow().plugins.github(),
            GitHubPlugin::Installed
        ) {
            Ok(())
        } else {
            Err(UNLISTED.to_owned())
        }
    }

    /// Reads what is installed. Asked for at once, and done when it is awaited.
    fn read_installs(&self) -> impl Future<Output = ()> + Send + 'static {
        let client = self.kept.client.clone();
        let call = async move { client.plugins().await };
        self.read(List::Installs, Plugins::list_installs, call)
    }

    fn read_sources(&self) -> impl Future<Output = ()> + Send + 'static {
        let client = self.kept.client.clone();
        let call = async move { client.plugin_sources().await };
        self.read(List::Sources, Plugins::list_sources, call)
    }

    fn read_catalog(&self, anew: bool) -> impl Future<Output = ()> + Send + 'static {
        let anew = {
            let mut state = self.state();
            // This one's answer takes the place of the one that is on its way.
            state.is_anew = anew || state.is_anew && state.catalog.is_reading;
            // At once: another thread may ask, too.
            state.catalog.is_reading = true;
            state.is_anew
        };
        let client = self.kept.client.clone();
        let call = async move { client.plugin_catalog(anew).await };
        self.read(List::Catalog, Plugins::list_catalog, call)
    }

    /// Asks for a list, and keeps it. Done once it is here, or one that was
    /// asked for later.
    fn read<T: Send + 'static>(
        &self,
        list: List,
        keep: fn(&mut Plugins, T),
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> impl Future<Output = ()> + Send + 'static {
        let nth = {
            let mut state = self.state();
            let reads = state.reads(list);
            reads.asked += 1;
            reads.is_reading = true;
            reads.asked
        };
        if matches!(list, List::Catalog) {
            let show = |now: &mut Known| !std::mem::replace(&mut now.is_reading_catalog, true);
            self.kept.now.send_if_modified(show);
        }
        let this = self.clone();
        async move {
            let answer = call.await;
            let later = {
                let mut state = this.state();
                let reads = state.reads(list);
                if reads.asked == nth {
                    this.kept.now.send_modify(|now| {
                        let kept = answer.map(|all| keep(&mut now.plugins, all));
                        *now.error(list) = kept.err().map(|why| refusal(&why));
                        if matches!(list, List::Catalog) {
                            now.is_reading_catalog = false;
                        }
                    });
                    reads.is_reading = false;
                    reads.answered.send_replace(nth);
                    None
                } else {
                    // One that was asked for later knows more.
                    Some(reads.answered.subscribe())
                }
            };
            if let Some(mut answered) = later {
                // It fails if the app is closing.
                let _ = answered.wait_for(|answered| *answered > nth).await;
            }
        }
    }

    /// Reads where the user's own changes to plugins were moved. The notices
    /// say it too, so nobody is told if that fails.
    pub fn read_backups(&self) {
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            match this.kept.client.plugin_backups().await {
                Ok(all) => this.kept.now.send_modify(|now| {
                    let at = SystemTime::now().duration_since(UNIX_EPOCH);
                    let at = at.map_or(0, |at| i64::try_from(at.as_millis()).unwrap_or(i64::MAX));
                    now.plugins.list_backups(all, at);
                }),
                Err(why) => tracing::debug!(%why, "couldn't list the plugins' backups"),
            }
        });
    }

    /// Says that the user's own changes to a plugin are in the folder `path`.
    fn notice(&self, plugin: &str, path: Option<String>) {
        if let Some(path) = path {
            self.change(|plugins| plugins.notice(plugin, path));
            self.read_backups();
        }
    }

    pub fn dismiss_notice(&self, plugin: &str) {
        self.change(|plugins| plugins.dismiss_notice(plugin));
    }

    pub fn dismiss_review(&self, id: &str) {
        self.change(|plugins| plugins.dismiss_review(id));
    }

    pub fn forget_failures(&self) {
        self.change(Plugins::forget_failures);
    }

    fn change(&self, change: impl FnOnce(&mut Plugins)) {
        self.kept.now.send_modify(|now| change(&mut now.plugins));
    }

    /// The MCP servers of the plugins may have changed: lists them again, and
    /// has the backend look at them.
    fn look_at_servers(&self) {
        self.kept.mcp.read();
        self.kept.mcp.refresh();
    }

    /// Installs a plugin. Gives what the user has to agree to first, if there
    /// is something. Done once the plugin is in the list.
    pub fn install(&self, order: PluginOrder) -> JoinHandle<Result<Option<PluginReview>, String>> {
        let this = self.clone();
        self.kept
            .runtime
            .spawn(async move { this.put_in(order).await })
    }

    async fn put_in(&self, order: PluginOrder) -> Result<Option<PluginReview>, String> {
        let done = self.kept.client.install_plugin(&order).await;
        let done = match done.map_err(|why| refusal(&why))? {
            PluginChange::Done(done) => done,
            PluginChange::Exceeds(found) => return Ok(Some(*found)),
            PluginChange::Held(reasons) => return Err(reasons.join("; ")),
        };
        if let Some(id) = &done.install_id {
            self.notice(id, done.backup);
        }
        self.look_at_servers();
        self.read_installs().await;
        Ok(None)
    }

    /// What to hold while the install `id` is changed.
    fn turn(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut state = self.state();
        state.turns.entry(id.to_owned()).or_default().clone()
    }

    /// Updates an install, as the user asked. `confirmed` stands for what they
    /// agreed to of what the update has more than it says. What came of it is in
    /// [`Known::plugins`].
    pub fn update(&self, id: &str, confirmed: Option<String>) {
        self.update_each(vec![id.to_owned()], Wish::One(confirmed));
    }

    /// The same for all of them, one after another.
    pub fn update_all(&self) {
        let all = self.kept.now.borrow().plugins.updatable();
        self.update_each(all, Wish::All);
    }

    /// Puts in the updates that need no asking, one after another.
    fn sweep(&self) {
        let safe = self.kept.now.borrow().plugins.safe_updates();
        if safe.is_empty() || std::mem::replace(&mut self.state().is_sweeping, true) {
            return;
        }
        let swept = self.update_each(safe, Wish::Safe);
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let _ = swept.await;
            this.state().is_sweeping = false;
        });
    }

    fn update_each(&self, ids: Vec<String>, wish: Wish) -> JoinHandle<()> {
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            for id in ids {
                this.update_one(&id, wish.clone()).await;
            }
        })
    }

    async fn update_one(&self, id: &str, wish: Wish) {
        // Two at once would write to the same folder.
        let is_first = |now: &mut Known| now.updating.insert(id.to_owned());
        if !self.kept.now.send_if_modified(is_first) {
            return;
        }
        let turn = self.turn(id);
        let _turn = turn.lock().await;
        // It may be gone by now, or the user has changed their mind.
        if self.is_wanted(id, &wish) {
            let is_asked = !matches!(wish, Wish::Safe);
            let mut shown = self.kept.now.borrow().plugins.shown(id);
            if let Wish::One(confirmed) = wish {
                shown.confirmed = confirmed;
            }
            let client = &self.kept.client;
            let answer = client.update_plugin(id, &shown, is_asked).await;
            self.keep(id, answer.map_err(|why| refusal(&why)), is_asked);
            self.read_installs().await;
        }
        self.kept.now.send_modify(|now| {
            now.updating.remove(id);
        });
    }

    /// Whether there is still an install to update as somebody wished.
    fn is_wanted(&self, id: &str, wish: &Wish) -> bool {
        let is_in = |ids: Vec<String>| ids.iter().any(|one| one == id);
        let now = self.kept.now.borrow();
        match wish {
            Wish::One(_) => now.plugins.install(id).is_some(),
            Wish::All => is_in(now.plugins.updatable()),
            Wish::Safe => is_in(now.plugins.safe_updates()),
        }
    }

    /// Takes note of what came of an update.
    fn keep(&self, id: &str, answer: Result<PluginChange, String>, is_asked: bool) {
        const MORE: &str = "ships more than its listing shows";
        match answer {
            Ok(PluginChange::Done(done)) => {
                self.change(|plugins| plugins.settle(id));
                self.notice(id, done.backup);
                self.look_at_servers();
            }
            Ok(PluginChange::Exceeds(found)) if is_asked => {
                self.change(|plugins| plugins.ask(id, *found));
            }
            Ok(PluginChange::Exceeds(_)) => {
                self.change(|plugins| plugins.hold(id, vec![MORE.to_owned()]));
            }
            Ok(PluginChange::Held(reasons)) => self.change(|plugins| plugins.hold(id, reasons)),
            Err(why) if is_asked => self.change(|plugins| plugins.fail(id, why)),
            Err(why) => tracing::warn!(why, "a plugin couldn't be updated"),
        }
    }

    /// Takes a plugin away, everywhere, once nothing else changes it. Done once
    /// it is out of the list. Goes on whether it is waited for or not, as all
    /// that changes something here.
    pub fn uninstall(&self, id: &str) -> JoinHandle<Result<(), String>> {
        let (this, id, turn) = (self.clone(), id.to_owned(), self.turn(id));
        self.kept.runtime.spawn(async move {
            let _turn = turn.lock().await;
            let answer = this.kept.client.uninstall_plugin(&id).await;
            if answer.is_ok() {
                this.change(|plugins| plugins.settle(&id));
            }
            this.moved(&id, answer).await
        })
    }

    /// Gives the agents what a plugin brings, or takes it from them.
    pub fn switch(&self, id: &str, on: bool) -> JoinHandle<Result<(), String>> {
        let is_first = |now: &mut Known| now.switching.insert(id.to_owned());
        let is_first = self.kept.now.send_if_modified(is_first);
        let (this, id, turn) = (self.clone(), id.to_owned(), self.turn(id));
        self.kept.runtime.spawn(async move {
            if !is_first {
                return Ok(());
            }
            let _turn = turn.lock().await;
            let answer = this.kept.client.enable_plugin(&id, on).await;
            let answer = this.moved(&id, answer).await;
            this.kept.now.send_modify(|now| {
                now.switching.remove(&id);
            });
            answer
        })
    }

    /// Lists what is installed after an install was changed, and says where the
    /// user's own changes to it are now.
    async fn moved(
        &self,
        id: &str,
        answer: Result<Option<String>, ClientError>,
    ) -> Result<(), String> {
        let answer = answer.map_err(|why| refusal(&why));
        let answer = answer.map(|backup| self.notice(id, backup));
        self.kept.mcp.read_quietly();
        self.read_installs().await;
        answer
    }

    /// Whether a plugin's safe updates need no asking.
    pub fn let_update(&self, id: &str, on: bool) -> JoinHandle<Result<(), String>> {
        let (this, id) = (self.clone(), id.to_owned());
        self.kept.runtime.spawn(async move {
            let answer = this.kept.client.set_plugin_updates(&id, on).await;
            this.read_installs().await;
            answer.map_err(|why| refusal(&why))
        })
    }

    /// Adds a repository to the sources. Done once it is in the list.
    pub fn add_source(&self, repo_url: String, name: String) -> JoinHandle<Result<(), String>> {
        self.change_sources(
            |client| async move { client.add_plugin_source(&repo_url, &name).await },
        )
    }

    pub fn remove_source(&self, id: String) -> JoinHandle<Result<(), String>> {
        self.change_sources(|client| async move { client.remove_plugin_source(&id).await })
    }

    pub fn enable_source(&self, id: String, on: bool) -> JoinHandle<Result<(), String>> {
        self.change_sources(|client| async move { client.enable_plugin_source(&id, on).await })
    }

    /// Changes the sources, and lists them and their plugins again. Also if
    /// that fails: it may be done all the same.
    fn change_sources<F>(&self, call: impl FnOnce(Client) -> F) -> JoinHandle<Result<(), String>>
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        let (this, changed) = (self.clone(), call(self.kept.client.clone()));
        self.kept.runtime.spawn(async move {
            let answer = changed.await;
            // The catalog may take the sources a while: it comes later.
            this.kept.runtime.spawn(this.read_catalog(false));
            this.read_sources().await;
            answer.map_err(|why| refusal(&why))
        })
    }

    /// Reads again what a source lists.
    pub fn refresh_source(&self, id: &str) -> JoinHandle<Result<(), String>> {
        let is_first = |now: &mut Known| now.refreshing.insert(id.to_owned());
        let is_first = self.kept.now.send_if_modified(is_first);
        let (this, id) = (self.clone(), id.to_owned());
        self.kept.runtime.spawn(async move {
            if !is_first {
                return Ok(());
            }
            let answer = this.kept.client.refresh_plugin_source(&id).await;
            this.read_catalog(false).await;
            this.kept.now.send_modify(|now| {
                now.refreshing.remove(&id);
            });
            answer.map_err(|why| refusal(&why))
        })
    }

    /// All about the plugin at `path` in a source.
    pub fn detail(
        &self,
        source_id: String,
        path: String,
    ) -> JoinHandle<Result<PluginDetail, String>> {
        self.ask(|client| async move { client.plugin_detail(&source_id, &path).await })
    }

    /// The secrets that an install wants.
    pub fn secrets(&self, id: String) -> JoinHandle<Result<Vec<PluginSecret>, String>> {
        self.ask(|client| async move { client.plugin_secrets(&id).await })
    }

    /// Keeps the `secrets` of an install, and forgets those that are empty.
    /// Gives which it has then.
    pub fn set_secrets(
        &self,
        id: String,
        secrets: BTreeMap<String, String>,
    ) -> JoinHandle<Result<Vec<PluginSecret>, String>> {
        self.ask(|client| async move { client.set_plugin_secrets(&id, &secrets).await })
    }

    fn ask<T, F>(&self, call: impl FnOnce(Client) -> F) -> JoinHandle<Result<T, String>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, ClientError>> + Send + 'static,
    {
        let asked = call(self.kept.client.clone());
        self.kept
            .runtime
            .spawn(async move { asked.await.map_err(|why| refusal(&why)) })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.kept
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
