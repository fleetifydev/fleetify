//! The page of one plugin (`marketplace/detail/`): what its source tells of it,
//! or what is installed of it, its servers' sign-ins and its secrets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{PluginDetail, PluginInstall, PluginScopeKind, PluginSecret};
use fleetify_desktop::pictures;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::plugin_sign_ins::{list_error, PluginSignIns};
use fleetify_host::plugins::{Known, PluginStore};
use fleetify_viewmodel::library::agent_title;
use fleetify_viewmodel::plugins::{
    is_same_version, names_no_file, provider_rows, releases, short_address, title, web_address,
    Address, Connection, RowSignIn, SignInRow, Update, Wanted,
};

use super::{said, PluginOffer, PluginSecretField};
use crate::Core;

/// What a plugin's row has for its servers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PluginRowSignIn {
    /// The user is at one of them, in the browser.
    Waiting,
    /// Why nothing is known of any server.
    Unknown { why: String },
    /// The first that they have to sign in to.
    Connect {
        server: String,
        /// The app itself is signed in to it.
        is_github: bool,
        /// What went wrong the last time.
        error: Option<String>,
    },
}

impl From<RowSignIn> for PluginRowSignIn {
    fn from(row: RowSignIn) -> Self {
        match row {
            RowSignIn::Waiting => Self::Waiting,
            RowSignIn::Unknown(why) => Self::Unknown { why },
            RowSignIn::Connect {
                server,
                is_github,
                error,
            } => Self::Connect {
                server,
                is_github,
                error,
            },
        }
    }
}

/// How a server stands, as far as a sign-in goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PluginConnection {
    /// Somebody looks, or is about to.
    Checking,
    Connected,
    /// The user has to sign in to it.
    SignedOut,
    Unreachable,
}

/// A server that the page shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginServer {
    pub name: String,
    /// The app itself is signed in to it.
    pub is_github: bool,
    pub connection: PluginConnection,
    /// What was wrong with it.
    pub why: Option<String>,
    pub is_busy: bool,
    /// The user is at it, in the browser.
    pub is_waiting: bool,
    /// What went wrong as they signed in or out.
    pub error: Option<String>,
}

impl PluginServer {
    fn of(row: SignInRow, error: Option<String>) -> Self {
        Self {
            name: row.name,
            is_github: row.is_github,
            connection: match row.connection {
                Connection::Checking => PluginConnection::Checking,
                Connection::Connected => PluginConnection::Connected,
                Connection::SignedOut => PluginConnection::SignedOut,
                Connection::Unreachable => PluginConnection::Unreachable,
            },
            why: row.why,
            is_busy: row.is_busy,
            is_waiting: row.is_waiting,
            error,
        }
    }
}

/// Where the plugin is active.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginScopeRow {
    /// In every project.
    pub is_all: bool,
    pub folder: Option<String>,
}

/// What is installed of the plugin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginInstallLook {
    pub id: String,
    pub version: String,
    pub title: String,
    /// The version that it can be updated to.
    pub update: Option<String>,
    /// Why an update didn't work.
    pub failure: Option<String>,
    /// Fleetify keeps it installed.
    pub is_kept: bool,
    /// Safe updates need no asking.
    pub updates_itself: bool,
    pub scopes: Vec<PluginScopeRow>,
    pub servers: Vec<PluginServer>,
    /// Why nothing is known of any server.
    pub servers_error: Option<String>,
}

/// How many of what an agent gets.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginAmount {
    pub count: u32,
    pub name: String,
}

/// What an agent gets of the plugin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginAgentRow {
    /// Nothing where it is for whichever agent there is.
    pub agent: Option<String>,
    pub title: String,
    pub amounts: Vec<PluginAmount>,
}

/// An address, which leads somewhere if it is one on the web.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginPlaceLink {
    pub text: String,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginAgent {
    pub id: String,
    pub title: String,
}

/// What the card beside the page says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginInfo {
    pub repository: Option<PluginPlaceLink>,
    pub homepage: Option<PluginPlaceLink>,
    pub license: Option<String>,
    pub agents: Vec<PluginAgent>,
    pub tags: Vec<String>,
    pub secrets: Vec<PluginSecretField>,
    /// The oldest Fleetify that it works with.
    pub least: Option<String>,
}

/// The changes of one sort. Each is in markdown.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginChanges {
    pub title: Option<String>,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginRelease {
    pub version: String,
    pub date: Option<String>,
    pub is_installed: bool,
    pub parts: Vec<PluginChanges>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PluginChangelog {
    None,
    /// One that isn't written version by version, in markdown.
    Plain {
        text: String,
    },
    Releases {
        all: Vec<PluginRelease>,
    },
}

/// What there is to say of the plugin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginAbout {
    pub title: String,
    pub version: String,
    pub is_official: bool,
    pub author: String,
    pub source: String,
    pub what: String,
    pub icon: Option<String>,
    /// In markdown.
    pub readme: Option<String>,
    pub changelog: PluginChangelog,
    pub agents: Vec<PluginAgentRow>,
    pub info: PluginInfo,
    pub install: Option<PluginInstallLook>,
    /// Fleetify installs it itself, and hasn't yet.
    pub is_set_up: bool,
    /// Why it couldn't.
    pub set_up_failure: Option<String>,
}

/// Neither of these while its source is still asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct PluginPageLook {
    pub about: Option<PluginAbout>,
    /// Why there is nothing to say.
    pub missing: Option<String>,
}

/// A secret of an installed plugin. What was given never comes back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginSecretKept {
    pub field: PluginSecretField,
    /// The user has given one.
    pub is_set: bool,
}

/// What came of saving some.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PluginSecretsSaved {
    /// Which there are then.
    Saved {
        all: Vec<PluginSecretKept>,
    },
    Failed {
        why: String,
    },
}

impl PluginSecretField {
    pub(super) fn of(secret: &PluginSecret) -> Self {
        Self {
            key: secret.key.clone(),
            label: secret.label.clone(),
            link: web_address(secret.url.as_deref().unwrap_or_default()),
        }
    }
}

fn kept(all: &[PluginSecret]) -> Vec<PluginSecretKept> {
    let all = all.iter().map(|secret| PluginSecretKept {
        field: PluginSecretField::of(secret),
        is_set: secret.is_set,
    });
    all.collect()
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct PluginPage {
    store: PluginStore,
    mcp: McpStore,
    sign_ins: Arc<PluginSignIns>,
    address: Address,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    known: Told,
    /// The install, with its version, that the servers were looked at for.
    looked_at: Option<(String, String)>,
    /// The plugin was to be installed, as Fleetify does itself with some.
    has_set_up: bool,
}

/// What is known of the plugin.
#[derive(Default)]
enum Told {
    #[default]
    Reading,
    Missing(String),
    Here {
        detail: Box<PluginDetail>,
        /// Only what is installed tells of it.
        is_local: bool,
    },
}

const NOT_FOUND: &str = "Plugin not found";

impl PluginPage {
    pub(super) fn new(
        store: PluginStore,
        mcp: McpStore,
        sign_ins: Arc<PluginSignIns>,
        address: Address,
    ) -> Self {
        Self {
            store,
            mcp,
            sign_ins,
            address,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn about(&self, detail: &PluginDetail, now: &Known) -> PluginAbout {
        let (plugin, known) = (&detail.manifest, &now.plugins);
        let install = known.install_of_detail(detail);
        let is_built_in = known.is_detail_built_in(detail);
        let author = plugin.author.as_ref().map(|author| author.name.as_str());
        let source = if detail.source_is_official {
            "Fleetify Official".to_owned()
        } else {
            format!("from {}", detail.source_name)
        };
        let readme = detail.readme_md.clone();
        let agents = provider_rows(plugin).into_iter().map(|row| PluginAgentRow {
            agent: row.agent,
            title: row.title.to_owned(),
            amounts: amounts(row.counts),
        });
        PluginAbout {
            title: title(plugin).to_owned(),
            version: format!("v{}", plugin.version),
            is_official: detail.source_is_official,
            author: author.unwrap_or("anonymous").to_owned(),
            source,
            what: plugin.description.clone().unwrap_or_default(),
            icon: plugin.icon.clone(),
            readme: readme.filter(|text| !text.trim().is_empty()),
            changelog: changelog(detail, install),
            agents: agents.collect(),
            info: info(detail),
            is_set_up: is_built_in && install.is_none(),
            set_up_failure: now.github_failure.clone(),
            install: install.map(|install| {
                let is_kept = is_built_in || known.is_kept(install);
                self.install_look(install, detail, is_kept, known.failure(&install.id))
            }),
        }
    }

    fn install_look(
        &self,
        install: &PluginInstall,
        detail: &PluginDetail,
        is_kept: bool,
        failure: Option<&str>,
    ) -> PluginInstallLook {
        let on = install.enablements.iter().filter(|scope| scope.is_enabled);
        let scopes = on.map(|scope| PluginScopeRow {
            is_all: scope.kind == PluginScopeKind::User,
            folder: scope.folder.clone(),
        });
        let (servers, signs) = (self.mcp.watch(), self.sign_ins.watch());
        let (servers, signs) = (servers.borrow(), signs.borrow());
        let rows = signs.rows(&servers.servers, &install.mcp_servers);
        let rows = rows.into_iter().map(|row| {
            let error = signs.errors.get(&row.name).cloned();
            PluginServer::of(row, error)
        });
        PluginInstallLook {
            id: install.id.clone(),
            version: install.version.clone(),
            title: title(&install.manifest).to_owned(),
            update: Update::between(install, &detail.manifest).map(|update| update.to),
            failure: failure.map(str::to_owned),
            is_kept,
            updates_itself: install.auto_update,
            scopes: scopes.collect(),
            servers: rows.collect(),
            servers_error: list_error(&servers).map(str::to_owned),
        }
    }
}

fn amounts(all: Vec<(usize, String)>) -> Vec<PluginAmount> {
    let all = all.into_iter().map(|(count, name)| PluginAmount {
        count: u32::try_from(count).unwrap_or(u32::MAX),
        name,
    });
    all.collect()
}

fn changelog(detail: &PluginDetail, install: Option<&PluginInstall>) -> PluginChangelog {
    let text = detail.changelog_md.as_deref();
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        return PluginChangelog::None;
    };
    let releases = releases(text);
    if releases.is_empty() {
        return PluginChangelog::Plain {
            text: text.to_owned(),
        };
    }
    let releases = releases.into_iter().map(|release| {
        let is_installed =
            install.is_some_and(|install| is_same_version(&release.version, &install.version));
        let parts = release.parts.into_iter().map(|part| PluginChanges {
            title: (!part.title.is_empty()).then_some(part.title),
            items: part.items,
        });
        PluginRelease {
            is_installed,
            parts: parts.collect(),
            version: release.version,
            date: release.date,
        }
    });
    PluginChangelog::Releases {
        all: releases.collect(),
    }
}

fn info(detail: &PluginDetail) -> PluginInfo {
    let plugin = &detail.manifest;
    let some = |text: Option<&String>| text.filter(|text| !text.is_empty()).cloned();
    let repository = short_address(&detail.repo_url, true);
    let homepage = plugin.homepage.as_deref().and_then(web_address);
    let agents = plugin.providers.iter().map(|id| PluginAgent {
        id: id.clone(),
        title: agent_title(id).to_owned(),
    });
    let secrets = plugin.requires_secrets.iter().map(PluginSecretField::of);
    PluginInfo {
        // Nothing tells of one that is only installed.
        repository: (!repository.is_empty()).then(|| PluginPlaceLink {
            text: repository.to_owned(),
            link: web_address(&detail.repo_url),
        }),
        homepage: homepage.map(|at| PluginPlaceLink {
            text: short_address(&at, false).to_owned(),
            link: Some(at),
        }),
        license: some(plugin.license.as_ref()),
        agents: agents.collect(),
        tags: plugin.tags.clone(),
        secrets: secrets.collect(),
        least: some(plugin.min_fleetify_version.as_ref()),
    }
}

#[uniffi::export]
impl PluginPage {
    /// Reads what the plugin's source says of it. Done once it is known.
    pub async fn read(&self) {
        let answer = if self.address.has_source() {
            let (source, path) = (self.address.source_id.clone(), self.address.path.clone());
            let asked = self.store.detail(source, path).await;
            asked.unwrap_or_else(|error| Err(error.to_string()))
        } else {
            Err(NOT_FOUND.to_owned())
        };
        let now = self.store.watch();
        let local = || now.borrow().plugins.local_detail(&self.address);
        let (detail, is_local) = match answer {
            Ok(detail) => (Some(detail), false),
            Err(why) => {
                let local = local();
                if local.is_none() {
                    self.state().known = Told::Missing(why);
                    return;
                }
                (local, true)
            }
        };
        if let Some(detail) = detail {
            self.state().known = Told::Here {
                detail: Box::new(detail),
                is_local,
            };
        }
    }

    /// Keeps up with what is installed: has the servers looked at of what was
    /// just installed or updated, and what Fleetify installs itself installed.
    /// To be called as something changes.
    pub fn follow(&self) {
        let now = self.store.watch();
        let now = now.borrow();
        let known = &now.plugins;
        let mut state = self.state();
        let State {
            known: Told::Here { detail, is_local },
            looked_at,
            has_set_up,
        } = &mut *state
        else {
            return;
        };
        if *is_local {
            match known.local_detail(&self.address) {
                Some(local) => **detail = local,
                None => {
                    state.known = Told::Missing(NOT_FOUND.to_owned());
                    return;
                }
            }
        }
        let install = known.install_of_detail(detail);
        let is_missing = install.is_none() && known.is_detail_built_in(detail);
        let sets_up = is_missing && !std::mem::replace(has_set_up, is_missing || *has_set_up);
        let at = install.map(|install| (install.id.clone(), install.version.clone()));
        let is_new = *looked_at != at;
        *looked_at = at;
        let servers = install.filter(|_| is_new);
        let servers = servers.map(|install| install.mcp_servers.clone());
        // One that failed waits for the user.
        let sets_up = sets_up && now.github_failure.is_none();
        drop((state, now));
        if sets_up {
            self.store.set_up_github();
        }
        if let Some(servers) = servers {
            self.sign_ins.look(&servers, Wanted::All);
        }
    }

    pub fn look(&self) -> PluginPageLook {
        let now = self.store.watch();
        let now = now.borrow();
        match &self.state().known {
            Told::Reading => PluginPageLook::default(),
            Told::Missing(why) => PluginPageLook {
                missing: Some(why.clone()),
                about: None,
            },
            Told::Here { detail, .. } => PluginPageLook {
                about: Some(self.about(detail, &now)),
                missing: None,
            },
        }
    }

    /// What to ask the user before it is installed.
    pub fn offer(&self) -> Option<Arc<PluginOffer>> {
        match &self.state().known {
            Told::Here { detail, .. } => Some(Arc::new(PluginOffer::new(
                self.store.clone(),
                detail.source_id.clone(),
                detail.source_name.clone(),
                detail.source_is_official,
                detail.path.clone(),
                detail.manifest.clone(),
            ))),
            _ => None,
        }
    }

    /// Tries once more to install what Fleetify installs itself.
    pub fn set_up(&self) {
        self.store.set_up_github();
    }

    /// Whether safe updates of the install `id` need no asking. Returns why it
    /// couldn't be changed.
    pub async fn let_update(&self, id: String, on: bool) -> Option<String> {
        said(self.store.let_update(&id, on)).await
    }

    /// The secrets of the install `id`. Until the backend has said it, there are
    /// those that the plugin says it wants.
    pub fn asked_secrets(&self, id: &str) -> Vec<PluginSecretKept> {
        let now = self.store.watch();
        let now = now.borrow();
        let install = now.plugins.install(id);
        install.map_or_else(Vec::new, |install| kept(&install.manifest.requires_secrets))
    }

    /// None if the backend can't say.
    pub async fn secrets(&self, id: String) -> Option<Vec<PluginSecretKept>> {
        match self.store.secrets(id).await {
            Ok(Ok(all)) => Some(kept(&all)),
            Ok(Err(why)) => {
                tracing::debug!(why, "couldn't list a plugin's secrets");
                None
            }
            Err(_) => None,
        }
    }

    /// Keeps these, by their keys, and forgets those that are empty.
    pub async fn save_secrets(
        &self,
        id: String,
        secrets: HashMap<String, String>,
    ) -> PluginSecretsSaved {
        let saved = self.store.set_secrets(id, secrets.into_iter().collect());
        match saved.await.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(all) => PluginSecretsSaved::Saved { all: kept(&all) },
            Err(why) => PluginSecretsSaved::Failed { why },
        }
    }
}

#[uniffi::export]
impl Core {
    /// The picture at this address on the web, such as one of a README or of an
    /// account on GitHub. It is fetched apart from the app, and not from the
    /// user's own network. None where there is none that may be shown.
    pub async fn picture(&self, address: String) -> Option<Vec<u8>> {
        const KINDS: [&str; 8] = [
            "image/png",
            "image/jpeg",
            "image/jpg",
            "image/webp",
            "image/gif",
            "image/bmp",
            "image/tiff",
            "image/svg+xml",
        ];
        let fetched = async move { pictures::fetch(&address).await };
        let picture = match self.link.handle().spawn(fetched).await.ok()? {
            Ok(picture) => picture,
            Err(why) => {
                // The address may say who the user is.
                tracing::debug!(why = why.reason(), "a picture didn't load");
                return None;
            }
        };
        let is_whole = picture.kind != "image/svg+xml"
            || std::str::from_utf8(&picture.bytes).is_ok_and(names_no_file);
        (KINDS.contains(&&*picture.kind) && is_whole).then_some(picture.bytes)
    }
}
