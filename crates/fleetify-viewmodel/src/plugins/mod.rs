//! The plugins (`stores/plugin-store.ts`, `marketplace/`): what the sources
//! list, what is installed, and what waits for the user.

mod catalog;
mod changelog;
mod connection;
mod contents;
mod updates;

use std::collections::HashMap;
use std::sync::Arc;

use fleetify_client::protocol::{
    CatalogPlugin, PluginBackup, PluginDetail, PluginInstall, PluginManifest, PluginReview,
    PluginScopeKind, PluginShown, PluginSource,
};
use fleetify_client::ClientError;
use serde_json::Value;
use url::Url;

pub use self::catalog::{is_built_in, Provides, Search, Shelves};
pub use self::changelog::{releases, Release, ReleasePart};
pub use self::connection::{
    is_offered, is_remote, uses_github, Connection, RowSignIn, SignInRow, SignIns, Wanted,
};
pub use self::contents::{
    amount, components, excess_name, inventory, promises, provider_rows, ProviderRow, ServerRow,
};
pub use self::updates::{is_same_version, Update};
use crate::clock;
use crate::js::trim;

/// How long a folder with the user's own changes is listed: the backend keeps
/// it as long.
const BACKUP_DAYS: i64 = 30;

/// What is known of the plugins.
#[derive(Debug, Clone, Default)]
pub struct Plugins {
    /// Nothing until they are read. Shared with whoever has a copy of this.
    installs: Option<Arc<[PluginInstall]>>,
    sources: Option<Arc<[PluginSource]>>,
    catalog: Option<Arc<[CatalogPlugin]>>,
    /// Why updates that nobody asked for wait for the user, by install.
    held: HashMap<String, Vec<String>>,
    /// Why updates that the user asked for didn't work, by install.
    failed: HashMap<String, String>,
    /// Updates with more in them than they say, which the user has to agree
    /// to one after another.
    reviews: Vec<Review>,
    notices: Vec<Notice>,
    backups: Vec<PluginBackup>,
}

/// An update that the user has to agree to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// The install.
    pub id: String,
    pub found: PluginReview,
}

/// How the plugin for GitHub stands, which Fleetify installs itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubPlugin<'a> {
    Installed,
    /// This one is to be installed.
    Missing(&'a CatalogPlugin),
    /// It can't be: why.
    Refused(&'static str),
}

/// Where the user's own changes to a plugin's files have just gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub plugin: String,
    pub path: String,
}

impl Plugins {
    pub fn list_installs(&mut self, installs: Vec<PluginInstall>) {
        self.installs = Some(installs.into());
    }

    pub fn list_sources(&mut self, sources: Vec<PluginSource>) {
        self.sources = Some(sources.into());
    }

    pub fn list_catalog(&mut self, catalog: Vec<CatalogPlugin>) {
        self.catalog = Some(catalog.into());
    }

    /// Whether the lists were read at all: one with nothing in it says no more
    /// until then.
    pub fn has_installs(&self) -> bool {
        self.installs.is_some()
    }

    pub fn has_sources(&self) -> bool {
        self.sources.is_some()
    }

    pub fn has_catalog(&self) -> bool {
        self.catalog.is_some()
    }

    pub fn installs(&self) -> &[PluginInstall] {
        self.installs.as_deref().unwrap_or_default()
    }

    pub fn sources(&self) -> &[PluginSource] {
        self.sources.as_deref().unwrap_or_default()
    }

    pub fn catalog(&self) -> &[CatalogPlugin] {
        self.catalog.as_deref().unwrap_or_default()
    }

    pub fn install(&self, id: &str) -> Option<&PluginInstall> {
        self.installs().iter().find(|install| install.id == id)
    }

    pub fn source(&self, id: &str) -> Option<&PluginSource> {
        self.sources().iter().find(|source| source.id == id)
    }

    /// What an install updates from: the same place in the same source. A
    /// plugin of that name from another source is another plugin. Where it is
    /// from isn't known of an old one, so its name has to do.
    pub fn entry_for(&self, install: &PluginInstall) -> Option<&CatalogPlugin> {
        self.catalog()
            .iter()
            .find(|entry| is_from(install, &entry.source_id, &entry.path, &entry.manifest.name))
    }

    /// What is installed of a plugin in the catalog.
    pub fn install_of(&self, entry: &CatalogPlugin) -> Option<&PluginInstall> {
        let mut installs = self.installs().iter();
        installs
            .find(|install| is_from(install, &entry.source_id, &entry.path, &entry.manifest.name))
    }

    /// The same of one whose page is open. One that Fleetify brings itself may
    /// be from another row of its own source.
    pub fn install_of_detail(&self, detail: &PluginDetail) -> Option<&PluginInstall> {
        let name = &detail.manifest.name;
        let mut installs = self.installs().iter();
        let exact =
            installs.find(|install| is_from(install, &detail.source_id, &detail.path, name));
        exact.or_else(|| {
            let mut installs = self.installs().iter();
            installs
                .find(|install| install.plugin_name == *name && self.is_kept(install))
                .filter(|_| self.is_detail_built_in(detail))
        })
    }

    /// Whether Fleetify installs the plugin of a page itself, and keeps it.
    pub fn is_detail_built_in(&self, detail: &PluginDetail) -> bool {
        let is_official = detail.source_is_official || self.is_official(&detail.source_id);
        is_built_in(&detail.manifest.name, is_official)
    }

    /// The same of an install: the user can't remove it.
    pub fn is_kept(&self, install: &PluginInstall) -> bool {
        let source = install.source_id.as_deref().unwrap_or_default();
        is_built_in(&install.plugin_name, self.is_official(source))
    }

    fn is_official(&self, source_id: &str) -> bool {
        let source = self.source(source_id);
        source.is_some_and(|source| source.is_official)
    }

    /// How the plugin for GitHub stands, once the installs and the catalog are
    /// read (`lib/github-connection.ts`).
    pub fn github(&self) -> GitHubPlugin<'_> {
        const NOT_YET: &str = "GitHub isn't in the official plugin catalog yet.";
        const TAKEN: &str = "Another plugin named github is installed. Remove it in Plugins → \
                             Installed so Fleetify can set up GitHub.";
        const NAME: &str = "github";
        // Two while the source's row under its old name exists beside the new.
        let official = self
            .catalog()
            .iter()
            .filter(|entry| entry.source_is_official && entry.manifest.name == NAME);
        let Some(entry) = official.clone().next() else {
            return GitHubPlugin::Refused(NOT_YET);
        };
        if official
            .clone()
            .any(|entry| self.install_of(entry).is_some())
        {
            return GitHubPlugin::Installed;
        }
        if self.installs().iter().any(|one| one.plugin_name == NAME) {
            return GitHubPlugin::Refused(TAKEN);
        }
        // An older one wants a token that the user would have to paste.
        if !entry.manifest.requires_secrets.is_empty() {
            return GitHubPlugin::Refused(NOT_YET);
        }
        GitHubPlugin::Missing(entry)
    }

    /// The update there is for an install, if its source lists a newer version.
    pub fn update_for(&self, install: &PluginInstall) -> Option<Update> {
        Update::between(install, &self.entry_for(install)?.manifest)
    }

    /// The installs that there is an update for.
    pub fn updatable(&self) -> Vec<String> {
        let installs = self.installs().iter();
        installs
            .filter(|install| self.update_for(install).is_some())
            .map(|install| install.id.clone())
            .collect()
    }

    /// The ones to update without asking: those that the user lets, with
    /// nothing in the update that they should look at.
    pub fn safe_updates(&self) -> Vec<String> {
        let installs = self.installs().iter();
        installs
            .filter(|install| install.auto_update)
            .filter(|install| {
                self.update_for(install)
                    .is_some_and(|update| update.is_safe())
            })
            .map(|install| install.id.clone())
            .collect()
    }

    /// What the user sees of an install's update. Nothing where no source lists
    /// it.
    pub fn shown(&self, id: &str) -> PluginShown {
        let entry = self.install(id).and_then(|install| self.entry_for(install));
        entry
            .map(|entry| shown(&entry.manifest))
            .unwrap_or_default()
    }

    /// Why an update waits for the user.
    pub fn held(&self, id: &str) -> Option<&[String]> {
        self.held.get(id).map(Vec::as_slice)
    }

    pub fn hold(&mut self, id: &str, reasons: Vec<String>) {
        self.held.insert(id.to_owned(), reasons);
    }

    /// Why the user's last try to update an install didn't work.
    pub fn failure(&self, id: &str) -> Option<&str> {
        self.failed.get(id).map(String::as_str)
    }

    pub fn fail(&mut self, id: &str, why: String) {
        self.failed.insert(id.to_owned(), why);
    }

    /// The page that showed what didn't work is left.
    pub fn forget_failures(&mut self) {
        self.failed.clear();
    }

    /// Nothing is left to say of an install's update: it is in, or the install
    /// is gone.
    pub fn settle(&mut self, id: &str) {
        self.held.remove(id);
        self.failed.remove(id);
        self.reviews.retain(|review| review.id != id);
    }

    /// The update that the user has to agree to next.
    pub fn review(&self) -> Option<&Review> {
        self.reviews.first()
    }

    /// Has the user agree to an update.
    pub fn ask(&mut self, id: &str, found: PluginReview) {
        self.failed.remove(id);
        self.reviews.retain(|review| review.id != id);
        self.reviews.push(Review {
            id: id.to_owned(),
            found,
        });
    }

    /// The user doesn't agree to it.
    pub fn dismiss_review(&mut self, id: &str) {
        self.reviews.retain(|review| review.id != id);
    }

    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    /// Says where the user's own changes to a plugin went.
    pub fn notice(&mut self, plugin: &str, path: String) {
        self.dismiss_notice(plugin);
        self.notices.push(Notice {
            plugin: plugin.to_owned(),
            path,
        });
    }

    pub fn dismiss_notice(&mut self, plugin: &str) {
        self.notices.retain(|notice| notice.plugin != plugin);
    }

    /// Takes in the folders with the user's own changes that aren't about to
    /// go. `now` is in Unix milliseconds.
    pub fn list_backups(&mut self, mut backups: Vec<PluginBackup>, now: i64) {
        let oldest = now - BACKUP_DAYS * 24 * 60 * 60 * 1000;
        backups.retain(|backup| moved_at(backup).is_some_and(|at| at >= oldest));
        self.backups = backups;
    }

    pub fn backups(&self) -> &[PluginBackup] {
        &self.backups
    }

    /// The page of a plugin that no source tells of, from what is installed.
    pub fn local_detail(&self, at: &Address) -> Option<PluginDetail> {
        let install = self
            .installs()
            .iter()
            .find(|install| at.leads_to(install))?;
        let path = install.plugin_path.as_deref();
        let is_from_source = install.source_id.as_ref().is_some_and(|id| !id.is_empty());
        let path = if is_from_source {
            path.unwrap_or_default()
        } else {
            path.filter(|path| !path.is_empty()).unwrap_or(&at.path)
        };
        Some(PluginDetail {
            source_id: install.source_id.clone().unwrap_or_default(),
            source_name: "Installed".to_owned(),
            source_is_official: false,
            path: path.to_owned(),
            manifest: install.manifest.clone(),
            readme_md: None,
            changelog_md: None,
            repo_url: String::new(),
        })
    }
}

fn is_from(install: &PluginInstall, source_id: &str, path: &str, name: &str) -> bool {
    match install.source_id.as_deref().filter(|id| !id.is_empty()) {
        Some(from) => {
            from == source_id && install.plugin_path.as_deref().unwrap_or_default() == path
        }
        None => install.plugin_name == name,
    }
}

/// What the user sees of a plugin that they install or update.
pub fn shown(plugin: &PluginManifest) -> PluginShown {
    PluginShown {
        version: Some(plugin.version.clone()),
        declares: Some(plugin.declares.clone()),
        confirmed: None,
    }
}

/// Which plugin a page is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    /// Empty where no source is known.
    pub source_id: String,
    /// Where it is in there, or its name where no source is known.
    pub path: String,
}

impl Address {
    pub fn of_entry(entry: &CatalogPlugin) -> Self {
        Self {
            source_id: entry.source_id.clone(),
            path: entry.path.clone(),
        }
    }

    pub fn of_install(install: &PluginInstall) -> Self {
        match install.source_id.clone().filter(|id| !id.is_empty()) {
            Some(source_id) => Self {
                source_id,
                path: install.plugin_path.clone().unwrap_or_default(),
            },
            None => Self {
                source_id: String::new(),
                path: install.plugin_name.clone(),
            },
        }
    }

    /// Whether a source can be asked for it.
    pub fn has_source(&self) -> bool {
        !self.source_id.is_empty()
    }

    fn leads_to(&self, install: &PluginInstall) -> bool {
        let from = install.source_id.as_deref().filter(|id| !id.is_empty());
        let path = install.plugin_path.as_deref();
        match from.filter(|_| self.has_source()) {
            Some(from) => {
                from == self.source_id
                    && (path.unwrap_or_default() == self.path || install.plugin_name == self.path)
            }
            None => {
                path == Some(&*self.path)
                    || install.plugin_name == self.path
                    || install.manifest.name == self.path
            }
        }
    }
}

/// What a plugin is called.
pub fn title(plugin: &PluginManifest) -> &str {
    let title = plugin.display_name.as_deref();
    title
        .filter(|title| !trim(title).is_empty())
        .unwrap_or(&plugin.name)
}

/// Where an install is active, and the folder where that is one: a name for
/// each place that is on.
pub fn scopes(install: &PluginInstall) -> Vec<(&str, Option<&str>)> {
    let on = install.enablements.iter().filter(|scope| scope.is_enabled);
    on.map(|scope| match scope.kind {
        PluginScopeKind::User => ("All projects", None),
        PluginScopeKind::Project => {
            let folder = scope.folder.as_deref();
            (folder.unwrap_or("Project"), folder)
        }
    })
    .collect()
}

/// When the user's own changes were moved, in Unix milliseconds.
pub fn moved_at(backup: &PluginBackup) -> Option<i64> {
    clock::parse(&backup.time)
}

/// `url` where a page may lead to it: whoever makes a plugin writes it.
pub fn web_address(url: &str) -> Option<String> {
    let url = Url::parse(trim(url)).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

/// An address as it is shown: without `https://`, and without GitHub's name
/// where that goes without saying.
pub fn short_address(url: &str, is_repository: bool) -> &str {
    let bare = ["https://", "http://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme));
    if is_repository {
        let bare = bare.and_then(|bare| bare.strip_prefix("github.com/"));
        return bare.unwrap_or(url);
    }
    bare.unwrap_or(url)
}

/// What a source is called whose user gave it no name: the repository's.
pub fn source_name(name: &str, repo_url: &str) -> String {
    let name = trim(name);
    if !name.is_empty() {
        return name.to_owned();
    }
    let url = trim(repo_url).trim_end_matches('/');
    let path = short_address(url, true);
    path.strip_suffix(".git").unwrap_or(path).to_owned()
}

/// What to say of a call about the plugins that didn't work.
pub fn refusal(error: &ClientError) -> String {
    let ClientError::Refused { status, message } = error else {
        return error.to_string();
    };
    let message = trim(message);
    let answer: Value = serde_json::from_str(message).unwrap_or_default();
    let said = ["detail", "error", "message"];
    let said = said.map(|name| answer[name].as_str().unwrap_or_default());
    let said = said.into_iter().find(|said| !said.is_empty());
    let plain = (answer.is_null() && !message.is_empty()).then_some(message);
    said.or(plain)
        .map_or_else(|| format!("HTTP {status}"), str::to_owned)
}

/// Whether everything that an SVG refers to is in itself. An entity could hide
/// what it isn't, so there must be none.
pub fn names_no_file(svg: &str) -> bool {
    let mut links = svg.split("href").skip(1);
    !svg.contains("<!ENTITY")
        && links.all(|after| {
            let link = after.trim_start().strip_prefix('=').map(str::trim_start);
            let link = link.and_then(|link| link.strip_prefix(['"', '\'']));
            link.is_some_and(|link| {
                let link = link.trim_start();
                link.starts_with('#') || link.starts_with("data:image/")
            })
        })
}
