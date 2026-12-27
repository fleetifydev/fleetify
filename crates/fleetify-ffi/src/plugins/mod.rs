//! The page of the plugins (`marketplace/`): what there is to discover, what is
//! installed, and where plugins come from. What they are and what is done with
//! them is the shared store's; here is what Swift sees of it.

mod page;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{
    CatalogPlugin, PluginInstall, PluginManifest, PluginOrder, PluginReview, PluginSource,
};
use fleetify_host::mcp_servers::{self, McpStore};
use fleetify_host::plugin_sign_ins::{list_error, PluginSignIns};
use fleetify_host::plugins::{Known, PluginStore};
use fleetify_viewmodel::plugins::{
    amount, components, excess_name, inventory, is_built_in, moved_at, promises, scopes, shown,
    source_name, title, web_address, Address, Plugins, Provides, Search, Shelves, SignIns, Wanted,
};
use tokio::sync::{watch, Notify};
use tokio::task::{JoinError, JoinHandle};

pub use self::page::{
    PluginAbout, PluginAgent, PluginAgentRow, PluginAmount, PluginChangelog, PluginChanges,
    PluginConnection, PluginInfo, PluginInstallLook, PluginPage, PluginPageLook, PluginPlaceLink,
    PluginRelease, PluginRowSignIn, PluginScopeRow, PluginSecretKept, PluginSecretsSaved,
    PluginServer,
};
use crate::Core;

/// Where a plugin is: its source, and its place in that.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PluginAddress {
    /// Empty where no source tells of it.
    pub source: String,
    pub path: String,
}

impl From<Address> for PluginAddress {
    fn from(address: Address) -> Self {
        Self {
            source: address.source_id,
            path: address.path,
        }
    }
}

impl From<PluginAddress> for Address {
    fn from(address: PluginAddress) -> Self {
        Self {
            source_id: address.source,
            path: address.path,
        }
    }
}

/// What the button on a card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PluginLead {
    /// Fleetify brings it: there is nothing to add, only to connect.
    Connect,
    Installed,
    Get,
}

/// What a card says of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginCard {
    /// What no other card has.
    pub id: String,
    pub address: PluginAddress,
    pub title: String,
    pub about: String,
    pub version: String,
    /// The first of its tags.
    pub tag: Option<String>,
    pub source: String,
    /// The address of its icon, which comes along in it.
    pub icon: Option<String>,
    pub lead: PluginLead,
    pub is_installed: bool,
}

impl PluginCard {
    fn of(entry: &CatalogPlugin, known: &Plugins) -> Self {
        let plugin = &entry.manifest;
        let is_installed = known.install_of(entry).is_some();
        let lead = if is_built_in(&plugin.name, entry.source_is_official) {
            PluginLead::Connect
        } else if is_installed {
            PluginLead::Installed
        } else {
            PluginLead::Get
        };
        let source = known.source(&entry.source_id);
        let source = source.map_or(&entry.source_name, |source| &source.name);
        Self {
            id: format!("{}:{}:{}", entry.source_id, entry.path, plugin.name),
            address: Address::of_entry(entry).into(),
            title: title(plugin).to_owned(),
            about: plugin.description.clone().unwrap_or_default(),
            version: format!("v{}", plugin.version),
            tag: plugin.tags.first().cloned(),
            source: source.clone(),
            icon: plugin.icon.clone(),
            lead,
            is_installed,
        }
    }
}

/// What some plugins bring, which narrows the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PluginKind {
    Mcp,
    Skills,
    Prompts,
    Hooks,
    Subagents,
    Workflows,
}

impl From<Provides> for PluginKind {
    fn from(kind: Provides) -> Self {
        match kind {
            Provides::Mcp => Self::Mcp,
            Provides::Skills => Self::Skills,
            Provides::Prompts => Self::Prompts,
            Provides::Hooks => Self::Hooks,
            Provides::Subagents => Self::Subagents,
            Provides::Workflows => Self::Workflows,
        }
    }
}

impl From<PluginKind> for Provides {
    fn from(kind: PluginKind) -> Self {
        match kind {
            PluginKind::Mcp => Self::Mcp,
            PluginKind::Skills => Self::Skills,
            PluginKind::Prompts => Self::Prompts,
            PluginKind::Hooks => Self::Hooks,
            PluginKind::Subagents => Self::Subagents,
            PluginKind::Workflows => Self::Workflows,
        }
    }
}

/// One of the kinds, and how many plugins have some of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginKindCount {
    pub kind: PluginKind,
    pub name: String,
    pub count: u32,
}

/// All there is, while the user looks for nothing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginShelves {
    pub built_in: Vec<PluginCard>,
    pub connectors: Vec<PluginCard>,
    /// The one over the others.
    pub hero: Option<PluginCard>,
    pub picks: Vec<PluginCard>,
    pub code: Vec<PluginCard>,
    pub rest: Vec<PluginCard>,
}

/// What there is to discover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginCatalog {
    pub kinds: Vec<PluginKindCount>,
    /// No source has a plugin.
    pub is_empty: bool,
    /// Something is typed that is looked for.
    pub has_query: bool,
    /// What the user looks for. None while they look for nothing.
    pub found: Option<Vec<PluginCard>>,
    pub shelves: Option<PluginShelves>,
}

/// Where an installed plugin is active.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginPlace {
    pub name: String,
    pub folder: Option<String>,
}

/// An installed plugin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginRow {
    pub id: String,
    pub address: PluginAddress,
    pub title: String,
    pub icon: Option<String>,
    pub places: Vec<PluginPlace>,
    /// How much is in it, and its version.
    pub about: String,
    /// From which version to which it can be updated.
    pub update: Option<String>,
    /// The user should look at the update before it is put in.
    pub wants_a_look: bool,
    /// Why an update waits, or didn't work.
    pub held: Option<String>,
    pub failure: Option<String>,
    pub is_on: bool,
    /// It is being turned on or off.
    pub is_switching: bool,
    /// Fleetify keeps it installed.
    pub is_kept: bool,
    /// What the user can do about its servers, if it is on and one needs them.
    pub sign_in: Option<PluginRowSignIn>,
}

impl PluginRow {
    fn of(install: &PluginInstall, now: &Known, sign_in: Option<PluginRowSignIn>) -> Self {
        let known = &now.plugins;
        let update = known.update_for(install);
        let held = known.held(&install.id).filter(|_| update.is_some());
        let count = amount(components(&install.manifest.declares), "component");
        let failure = known.failure(&install.id);
        let place = |(name, folder): (&str, Option<&str>)| PluginPlace {
            name: name.to_owned(),
            folder: folder.map(str::to_owned),
        };
        Self {
            id: install.id.clone(),
            address: Address::of_install(install).into(),
            title: title(&install.manifest).to_owned(),
            icon: install.manifest.icon.clone(),
            places: scopes(install).into_iter().map(place).collect(),
            about: format!("{count} · v{}", install.version),
            wants_a_look: held.is_some()
                || update.as_ref().is_some_and(|update| update.wants_a_look()),
            held: held.map(|why| format!("Update waiting for you: it {}", why.join("; "))),
            update: update.map(|update| format!("v{} → v{}", install.version, update.to)),
            failure: failure.map(|why| format!("Update failed: {why}")),
            is_on: install.master_enabled,
            is_switching: now.switching.contains(&install.id),
            is_kept: known.is_kept(install),
            sign_in: sign_in.filter(|_| install.master_enabled),
        }
    }
}

/// Where plugins come from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginSourceRow {
    pub id: String,
    pub name: String,
    pub about: Option<String>,
    pub repository: String,
    /// The same as an address on the web, if it is one.
    pub link: Option<String>,
    pub is_official: bool,
    pub is_on: bool,
    /// Its plugins are being read again.
    pub is_refreshing: bool,
}

impl PluginSourceRow {
    fn of(source: &PluginSource, now: &Known) -> Self {
        Self {
            id: source.id.clone(),
            name: source.name.clone(),
            about: source.description.clone().filter(|text| !text.is_empty()),
            repository: source.repo_url.clone(),
            link: web_address(&source.repo_url),
            is_official: source.is_official,
            is_on: source.enabled,
            is_refreshing: now.refreshing.contains(&source.id),
        }
    }
}

/// An MCP server that a plugin installs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginServerRow {
    pub name: String,
    /// Where it is, or what is run for it.
    pub what: String,
    /// What else it is given.
    pub notes: Vec<String>,
}

/// The names of what is of one kind.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginNames {
    pub kind: String,
    pub names: Vec<String>,
}

/// What is really in a plugin that has more than its listing says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginFound {
    /// Of what there is more.
    pub excess: Vec<String>,
    pub servers: Vec<PluginServerRow>,
    pub rest: Vec<PluginNames>,
}

impl PluginFound {
    fn of(review: &PluginReview) -> Self {
        let excess = review.excess.iter().map(|more| {
            let (found, kind) = (more.found, excess_name(&more.kind));
            format!("{found} {kind} ({} listed)", more.declared)
        });
        let (servers, rest) = inventory(&review.inventory);
        let servers = servers.into_iter().map(|server| PluginServerRow {
            name: server.name,
            what: server.what,
            notes: server.notes,
        });
        let rest = rest.into_iter().map(|(kind, names)| PluginNames {
            kind: kind.to_owned(),
            names: names.to_vec(),
        });
        Self {
            excess: excess.collect(),
            servers: servers.collect(),
            rest: rest.collect(),
        }
    }
}

/// An update with more in it than it says, which the user has to agree to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginUpdateReview {
    /// The install.
    pub id: String,
    pub found: PluginFound,
    pub is_updating: bool,
    /// Why it didn't work after the user had agreed.
    pub failure: Option<String>,
}

/// A folder that the user's own changes to a plugin were moved to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginBackupRow {
    pub plugin: String,
    pub path: String,
    /// When, in milliseconds since 1970. Only a notice has none.
    pub moved_at: Option<i64>,
}

/// What there is to say of the plugins but for what is to discover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginsLook {
    /// It is known what is installed, and which sources there are.
    pub has_installs: bool,
    pub has_sources: bool,
    pub installs: Vec<PluginRow>,
    pub sources: Vec<PluginSourceRow>,
    /// Why a list couldn't be read the last time.
    pub installs_error: Option<String>,
    pub sources_error: Option<String>,
    pub catalog_error: Option<String>,
    pub is_reading_catalog: bool,
    /// Changes of the user's that were moved just now, and those that are kept.
    pub notices: Vec<PluginBackupRow>,
    pub backups: Vec<PluginBackupRow>,
    /// The first of the updates that wait for the user.
    pub review: Option<PluginUpdateReview>,
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct PluginBrowser {
    store: PluginStore,
    mcp: McpStore,
    sign_ins: Arc<PluginSignIns>,
}

/// Tells of what changes on the page.
#[derive(uniffi::Object)]
pub struct PluginUpdates {
    /// Held by whoever waits for the next change.
    changes: tokio::sync::Mutex<Changes>,
    closed: Notify,
}

/// All that the page shows something of.
struct Changes {
    plugins: watch::Receiver<Known>,
    sign_ins: watch::Receiver<SignIns>,
    servers: watch::Receiver<mcp_servers::Known>,
}

#[uniffi::export]
impl Core {
    /// Looks once at what the sources of the plugins have now, puts in the
    /// updates that need no asking, and installs the plugin for GitHub if it is
    /// missing. The backend hears which GitHub sign-in the user chose.
    pub fn start_plugins(&self) {
        self.plugins.start();
        let github = self.github.clone();
        self.link.handle().spawn(async move { github.tell().await });
    }

    /// Opens the page of the plugins, and reads all of it again.
    pub fn plugin_browser(&self) -> PluginBrowser {
        self.plugins.look();
        let sign_ins = PluginSignIns::new(self.mcp.clone(), self.link.handle().clone());
        PluginBrowser {
            store: self.plugins.clone(),
            mcp: self.mcp.clone(),
            sign_ins: Arc::new(sign_ins),
        }
    }
}

/// What came of something that was carried out elsewhere: why it didn't work.
async fn said(done: JoinHandle<Result<(), String>>) -> Option<String> {
    let failed = |error: JoinError| Err(error.to_string());
    done.await.unwrap_or_else(failed).err()
}

impl Changes {
    /// Something changed. False once nothing does any more.
    async fn any(&mut self) -> bool {
        let changed = tokio::select! {
            changed = self.plugins.changed() => changed,
            changed = self.sign_ins.changed() => changed,
            changed = self.servers.changed() => changed,
        };
        changed.is_ok()
    }
}

#[uniffi::export]
impl PluginUpdates {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.any() => changed,
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

#[uniffi::export]
impl PluginBrowser {
    /// Whoever looks at the page takes one of its own.
    pub fn updates(&self) -> PluginUpdates {
        PluginUpdates {
            changes: tokio::sync::Mutex::new(Changes {
                plugins: self.store.watch(),
                sign_ins: self.sign_ins.watch(),
                servers: self.mcp.watch(),
            }),
            closed: Notify::new(),
        }
    }

    /// Reads all of it again.
    pub fn read(&self) {
        self.store.look();
    }

    pub fn look(&self) -> PluginsLook {
        let now = self.store.watch();
        let now = now.borrow();
        let known = &now.plugins;
        let notices = known.notices().iter().map(|notice| PluginBackupRow {
            plugin: notice.plugin.clone(),
            path: notice.path.clone(),
            moved_at: None,
        });
        let backups = known.backups().iter().map(|backup| PluginBackupRow {
            plugin: backup.plugin.clone(),
            path: backup.path.clone(),
            moved_at: moved_at(backup),
        });
        let review = known.review().map(|review| {
            let is_updating = now.updating.contains(&review.id);
            let failure = known.failure(&review.id).filter(|_| !is_updating);
            PluginUpdateReview {
                id: review.id.clone(),
                found: PluginFound::of(&review.found),
                is_updating,
                failure: failure.map(str::to_owned),
            }
        });
        let installs = known.installs().iter();
        let sources = known.sources().iter();
        let (servers, signs) = (self.mcp.watch(), self.sign_ins.watch());
        let (servers, signs) = (servers.borrow(), signs.borrow());
        let sign_in = |install: &PluginInstall| {
            let error = list_error(&servers);
            let of_row = signs.of_row(&servers.servers, &install.mcp_servers, error);
            of_row.map(Into::into)
        };
        PluginsLook {
            has_installs: known.has_installs(),
            has_sources: known.has_sources(),
            installs: installs
                .map(|install| PluginRow::of(install, &now, sign_in(install)))
                .collect(),
            sources: sources
                .map(|source| PluginSourceRow::of(source, &now))
                .collect(),
            installs_error: now.installs_error.clone(),
            sources_error: now.sources_error.clone(),
            catalog_error: now.catalog_error.clone(),
            is_reading_catalog: now.is_reading_catalog,
            notices: notices.collect(),
            backups: backups.collect(),
            review,
        }
    }

    /// What there is to discover: what `query` and `kinds` find, or all.
    pub fn catalog(&self, query: String, kinds: Vec<PluginKind>) -> PluginCatalog {
        let now = self.store.watch();
        let now = now.borrow();
        let known = &now.plugins;
        let all = known.catalog();
        let kinds: HashSet<Provides> = kinds.into_iter().map(Into::into).collect();
        let search = Search { query, kinds };
        let cards = |entries: Vec<&CatalogPlugin>| -> Vec<PluginCard> {
            let entries = entries.into_iter();
            entries.map(|entry| PluginCard::of(entry, known)).collect()
        };
        let counts = Provides::ALL.map(|kind| PluginKindCount {
            kind: kind.into(),
            name: kind.name().to_owned(),
            count: u32::try_from(kind.count(all)).unwrap_or(u32::MAX),
        });
        let found = search.is_on().then(|| cards(search.found(all)));
        let shelves = found.is_none().then(|| {
            let shelves = Shelves::of(all);
            PluginShelves {
                built_in: cards(shelves.built_in),
                connectors: cards(shelves.connectors),
                hero: shelves.hero.map(|entry| PluginCard::of(entry, known)),
                picks: cards(shelves.picks),
                code: cards(shelves.code),
                rest: cards(shelves.rest),
            }
        });
        PluginCatalog {
            kinds: counts.into(),
            is_empty: all.is_empty(),
            has_query: search.has_query(),
            found,
            shelves,
        }
    }

    // ── What is installed ──

    /// Updates an install, as the user asked.
    pub fn update(&self, id: &str) {
        self.store.update(id, None);
    }

    /// The same for all of them, one after another.
    pub fn update_all(&self) {
        self.store.update_all();
    }

    /// Updates the install `id` with all that is really in there, which the user
    /// has seen and agreed to.
    pub fn agree(&self, id: &str) {
        let agreed = {
            let now = self.store.watch();
            let now = now.borrow();
            let review = now.plugins.review().filter(|review| review.id == id);
            review.map(|review| review.found.fingerprint.clone())
        };
        if agreed.is_some() {
            self.store.update(id, agreed);
        }
    }

    /// Leaves that update as it is.
    pub fn refuse(&self, id: &str) {
        self.store.dismiss_review(id);
    }

    /// Gives the agents what a plugin brings, or takes it from them. Returns why
    /// not.
    pub async fn turn(&self, id: String, on: bool) -> Option<String> {
        said(self.store.switch(&id, on)).await
    }

    /// Takes a plugin away, everywhere. Returns why not.
    pub async fn uninstall(&self, id: String) -> Option<String> {
        said(self.store.uninstall(&id)).await
    }

    /// Reads which folders with the user's own changes are still kept.
    pub fn read_backups(&self) {
        self.store.read_backups();
    }

    pub fn dismiss_notice(&self, plugin: &str) {
        self.store.dismiss_notice(plugin);
    }

    /// The user has seen what didn't work.
    pub fn forget_failures(&self) {
        self.store.forget_failures();
    }

    // ── Their servers' sign-ins ──

    /// Has the servers looked at of what is on that nobody has looked at yet: the
    /// rows have a button to connect them.
    pub fn look_at_servers(&self) {
        let servers: Vec<String> = {
            let now = self.store.watch();
            let now = now.borrow();
            let on = now.plugins.installs().iter();
            let on = on.filter(|install| install.master_enabled);
            on.flat_map(|install| install.mcp_servers.iter().cloned())
                .collect()
        };
        self.sign_ins.look(&servers, Wanted::Unknown);
    }

    /// Has the user sign in to a server. Gives the page that is to be opened in
    /// the browser, and to be told of with [`Self::opened`]. None where it
    /// failed, which its row says.
    pub async fn sign_in(&self, server: String) -> Option<String> {
        self.sign_ins.sign_in(&server).await.ok().flatten()
    }

    /// The page of a sign-in was opened, or none could be.
    pub fn opened(&self, server: &str, is_open: bool) {
        self.sign_ins.opened(server, is_open);
    }

    /// The user doesn't go on with a sign-in.
    pub fn cancel_sign_in(&self, server: &str) {
        self.sign_ins.cancel(server);
    }

    pub fn sign_out(&self, server: &str) {
        self.sign_ins.sign_out(server);
    }

    /// Lists the servers again.
    pub fn retry_servers(&self) {
        self.sign_ins.retry();
    }

    /// The page of the plugin at `address`.
    pub fn page(&self, address: PluginAddress) -> PluginPage {
        let (store, mcp) = (self.store.clone(), self.mcp.clone());
        PluginPage::new(store, mcp, self.sign_ins.clone(), address.into())
    }

    // ── The sources ──

    /// Adds a repository, under this name if one is given. Returns why not.
    pub async fn add_source(&self, repository: String, name: String) -> Option<String> {
        let repository = repository.trim().to_owned();
        let name = source_name(&name, &repository);
        said(self.store.add_source(repository, name)).await
    }

    /// Returns why not, as the ones below.
    pub async fn remove_source(&self, id: String) -> Option<String> {
        said(self.store.remove_source(id)).await
    }

    pub async fn turn_source(&self, id: String, on: bool) -> Option<String> {
        said(self.store.enable_source(id, on)).await
    }

    /// Reads again what a source lists.
    pub async fn refresh_source(&self, id: String) -> Option<String> {
        said(self.store.refresh_source(&id)).await
    }

    // ── Installing ──

    /// What to ask the user before the plugin at `address` is installed. None if
    /// no source has it any more.
    pub fn offer(&self, address: &PluginAddress) -> Option<Arc<PluginOffer>> {
        let now = self.store.watch();
        let now = now.borrow();
        let mut all = now.plugins.catalog().iter();
        let entry = all
            .find(|entry| entry.source_id == address.source && entry.path == address.path)?
            .clone();
        Some(Arc::new(PluginOffer::new(
            self.store.clone(),
            entry.source_id,
            entry.source_name,
            entry.source_is_official,
            entry.path,
            entry.manifest,
        )))
    }
}

/// The name that a source gets for what is typed for it.
#[uniffi::export]
pub fn plugin_source_name(name: &str, repository: &str) -> String {
    source_name(name, repository)
}

/// A secret that a plugin wants.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginSecretField {
    pub key: String,
    pub label: String,
    /// Where on the web the user gets one.
    pub link: Option<String>,
}

/// What a plugin that can be installed says of itself.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginOfferLook {
    pub title: String,
    pub version: String,
    pub author: String,
    pub source: String,
    pub is_official: bool,
    /// What it brings, a line for each kind.
    pub promises: Vec<String>,
    pub secrets: Vec<PluginSecretField>,
}

/// What came of installing one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PluginInstalled {
    Done,
    /// It has more in it than it says. The next try agrees to that.
    Exceeds {
        found: PluginFound,
    },
    Failed {
        why: String,
    },
}

/// A plugin that can be installed.
#[derive(uniffi::Object)]
pub struct PluginOffer {
    store: PluginStore,
    source_id: String,
    source_name: String,
    is_official: bool,
    path: String,
    manifest: PluginManifest,
    /// What the user has seen of what is really in it.
    review: Mutex<Option<PluginReview>>,
}

impl PluginOffer {
    fn new(
        store: PluginStore,
        source_id: String,
        source_name: String,
        is_official: bool,
        path: String,
        manifest: PluginManifest,
    ) -> Self {
        Self {
            store,
            source_id,
            source_name,
            is_official,
            path,
            manifest,
            review: Mutex::default(),
        }
    }

    fn review(&self) -> MutexGuard<'_, Option<PluginReview>> {
        self.review.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl PluginOffer {
    pub fn look(&self) -> PluginOfferLook {
        let plugin = &self.manifest;
        let author = plugin.author.as_ref().map(|author| author.name.as_str());
        let author = author.filter(|name| !name.is_empty());
        let secrets = plugin.requires_secrets.iter().map(PluginSecretField::of);
        PluginOfferLook {
            title: title(plugin).to_owned(),
            version: format!("v{}", plugin.version),
            author: author.unwrap_or("Unknown").to_owned(),
            source: self.source_name.clone(),
            is_official: self.is_official,
            promises: promises(plugin),
            secrets: secrets.collect(),
        }
    }

    /// Installs it with these secrets, by their keys. Done once it is in the
    /// list.
    pub async fn install(&self, secrets: HashMap<String, String>) -> PluginInstalled {
        let mut shown = shown(&self.manifest);
        let review = self.review().as_ref().map(|one| one.fingerprint.clone());
        shown.confirmed = review;
        let secrets = secrets.into_iter().filter(|(_, value)| !value.is_empty());
        let order = PluginOrder {
            source_id: self.source_id.clone(),
            plugin_path: self.path.clone(),
            secrets: secrets.collect(),
            shown,
        };
        let installed = self.store.install(order).await;
        match installed.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(None) => PluginInstalled::Done,
            Ok(Some(review)) => {
                let found = PluginFound::of(&review);
                *self.review() = Some(review);
                PluginInstalled::Exceeds { found }
            }
            Err(why) => PluginInstalled::Failed { why },
        }
    }
}
