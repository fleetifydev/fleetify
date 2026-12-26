//! The plugins, as the window shows them (`stores/plugin-store.ts`).

use std::collections::BTreeMap;
use std::future::Future;

use fleetify_client::protocol::{PluginDetail, PluginOrder, PluginReview, PluginSecret};
use fleetify_client::Client;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::plugins::{self, Known};
use fleetify_viewmodel::plugins::Plugins;
use gpui::{Context, SharedString, Task};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub struct PluginStore {
    plugins: plugins::PluginStore,
    changes: watch::Receiver<Known>,
    /// How they were when they last changed.
    now: Known,
    _follows: Task<()>,
}

impl PluginStore {
    pub fn new(runtime: Handle, client: Client, mcp: McpStore, cx: &mut Context<Self>) -> Self {
        let plugins = plugins::PluginStore::new(client, runtime, mcp);
        let changes = plugins.watch();
        let mut changed = changes.clone();
        let follows = cx.spawn(async move |this, cx| {
            while changed.changed().await.is_ok() {
                if this.update(cx, Self::catch_up).is_err() {
                    return;
                }
            }
        });
        Self {
            plugins,
            changes,
            now: Known::default(),
            _follows: follows,
        }
    }

    pub fn known(&self) -> &Plugins {
        &self.now.plugins
    }

    pub fn installs_error(&self) -> Option<SharedString> {
        self.now.installs_error.clone().map(Into::into)
    }

    pub fn sources_error(&self) -> Option<SharedString> {
        self.now.sources_error.clone().map(Into::into)
    }

    pub fn catalog_error(&self) -> Option<SharedString> {
        self.now.catalog_error.clone().map(Into::into)
    }

    pub fn is_reading_catalog(&self) -> bool {
        self.now.is_reading_catalog
    }

    pub fn is_updating(&self, id: &str) -> bool {
        self.now.updating.contains(id)
    }

    pub fn is_switching(&self, id: &str) -> bool {
        self.now.switching.contains(id)
    }

    pub fn is_refreshing(&self, source: &str) -> bool {
        self.now.refreshing.contains(source)
    }

    /// Shows how they are now. What is changed here shows at once.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.now.clone_from(&self.changes.borrow());
        cx.notify();
    }

    /// Looks at everything as the app starts, and installs the plugin for
    /// GitHub if it is missing.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.plugins.start();
        self.catch_up(cx);
    }

    /// Reads everything again, the catalog from the sources themselves, and
    /// puts in the updates that need no asking.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.plugins.look();
        self.catch_up(cx);
    }

    /// Why the plugin for GitHub couldn't be installed.
    pub fn github_failure(&self) -> Option<SharedString> {
        self.now.github_failure.clone().map(Into::into)
    }

    /// Installs the plugin for GitHub if it is missing. It says in
    /// [`Self::github_failure`] why it can't.
    pub fn set_up_github(&mut self, cx: &mut Context<Self>) {
        self.plugins.set_up_github();
        self.catch_up(cx);
    }

    /// Reads where the user's own changes to plugins were moved.
    pub fn read_backups(&self) {
        self.plugins.read_backups();
    }

    pub fn dismiss_notice(&mut self, plugin: &str, cx: &mut Context<Self>) {
        self.plugins.dismiss_notice(plugin);
        self.catch_up(cx);
    }

    pub fn dismiss_review(&mut self, id: &str, cx: &mut Context<Self>) {
        self.plugins.dismiss_review(id);
        self.catch_up(cx);
    }

    pub fn forget_failures(&mut self, cx: &mut Context<Self>) {
        self.plugins.forget_failures();
        self.catch_up(cx);
    }

    /// Installs a plugin. Gives what the user has to agree to first, if there
    /// is something. Done once the plugin is in the list.
    pub fn install(
        &self,
        order: PluginOrder,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<PluginReview>, String>> {
        Self::done(self.plugins.install(order), cx)
    }

    /// Updates an install, as the user asked. `confirmed` stands for what they
    /// agreed to of what the update has more than it says. What came of it is in
    /// [`Self::known`].
    pub fn update(&mut self, id: &str, confirmed: Option<String>, cx: &mut Context<Self>) {
        self.plugins.update(id, confirmed);
        self.catch_up(cx);
    }

    /// The same for all of them, one after another.
    pub fn update_all(&mut self, cx: &mut Context<Self>) {
        self.plugins.update_all();
        self.catch_up(cx);
    }

    /// Takes a plugin away, everywhere, once nothing else changes it. Done once
    /// it is out of the list.
    pub fn uninstall(&self, id: &str, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        Self::done(self.plugins.uninstall(id), cx)
    }

    /// Gives the agents what a plugin brings, or takes it from them.
    pub fn switch(
        &mut self,
        id: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let switched = self.plugins.switch(id, on);
        self.catch_up(cx);
        Self::done(switched, cx)
    }

    /// Whether a plugin's safe updates need no asking.
    pub fn let_update(
        &self,
        id: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        Self::done(self.plugins.let_update(id, on), cx)
    }

    /// Adds a repository to the sources. Done once it is in the list.
    pub fn add_source(
        &self,
        repo_url: String,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        Self::done(self.plugins.add_source(repo_url, name), cx)
    }

    pub fn remove_source(&self, id: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        Self::done(self.plugins.remove_source(id), cx)
    }

    pub fn enable_source(
        &self,
        id: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        Self::done(self.plugins.enable_source(id, on), cx)
    }

    /// Reads again what a source lists.
    pub fn refresh_source(&mut self, id: &str, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let refreshed = self.plugins.refresh_source(id);
        self.catch_up(cx);
        Self::done(refreshed, cx)
    }

    /// All about the plugin at `path` in a source.
    pub fn detail(
        &self,
        source_id: String,
        path: String,
    ) -> impl Future<Output = Result<PluginDetail, String>> {
        Self::said(self.plugins.detail(source_id, path))
    }

    /// The secrets that an install wants.
    pub fn secrets(&self, id: String) -> impl Future<Output = Result<Vec<PluginSecret>, String>> {
        Self::said(self.plugins.secrets(id))
    }

    /// Keeps the `secrets` of an install, and forgets those that are empty.
    /// Gives which it has then.
    pub fn set_secrets(
        &self,
        id: String,
        secrets: BTreeMap<String, String>,
    ) -> impl Future<Output = Result<Vec<PluginSecret>, String>> {
        Self::said(self.plugins.set_secrets(id, secrets))
    }

    /// Done once the change is, and this shows it.
    fn done<T: 'static>(
        change: JoinHandle<Result<T, String>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, String>> {
        cx.spawn(async move |this, cx| {
            let changed = Self::said(change).await;
            let _ = this.update(cx, Self::catch_up);
            changed
        })
    }

    async fn said<T>(asked: JoinHandle<Result<T, String>>) -> Result<T, String> {
        asked.await.unwrap_or_else(|error| Err(error.to_string()))
    }
}
