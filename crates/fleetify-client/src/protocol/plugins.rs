//! The plugins: the catalogs that list them, and those that are installed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::chat::{readable, words};

/// What a plugin says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default, deserialize_with = "words")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default, deserialize_with = "words")]
    pub description: Option<String>,
    #[serde(default)]
    pub author: Option<PluginAuthor>,
    /// The oldest Fleetify that it is for.
    #[serde(default, deserialize_with = "words")]
    pub min_fleetify_version: Option<String>,
    /// The agents that it is for.
    #[serde(default, deserialize_with = "readable")]
    pub providers: Vec<String>,
    #[serde(default, deserialize_with = "readable")]
    pub tags: Vec<String>,
    /// The kinds of things in it. Empty where it says only how many
    /// ([`Self::declares`]).
    #[serde(default, deserialize_with = "readable")]
    pub provides: Vec<String>,
    /// An image as a `data:` address. Any other address is never asked for:
    /// its server would learn who looks.
    #[serde(default, deserialize_with = "words")]
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "readable")]
    pub requires_secrets: Vec<PluginSecret>,
    #[serde(default)]
    pub declares: Declares,
    #[serde(default, deserialize_with = "words")]
    pub homepage: Option<String>,
    #[serde(default, deserialize_with = "words")]
    pub license: Option<String>,
}

/// Who made a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginAuthor {
    pub name: String,
}

/// A key or the like that a plugin wants from the user.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginSecret {
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// Where the user gets one.
    #[serde(default, deserialize_with = "words")]
    pub url: Option<String>,
    /// Whether the user has given one. Only an installed plugin says it, and
    /// what was given never comes back.
    #[serde(default, rename = "set")]
    pub is_set: bool,
}

/// How much a plugin says it brings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Declares {
    pub mcp_servers: usize,
    pub templates: usize,
    pub workflows: usize,
    pub prompts: usize,
    /// What it brings to one agent, by the agent's id.
    pub providers: BTreeMap<String, ProviderDeclares>,
}

/// What a plugin brings to one agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderDeclares {
    pub skills: usize,
    pub commands: usize,
    pub hooks: usize,
}

/// A plugin that is installed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginInstall {
    pub id: String,
    #[serde(default)]
    pub plugin_name: String,
    #[serde(default)]
    pub version: String,
    /// The catalog it is from. None where that isn't known.
    #[serde(default)]
    pub source_id: Option<String>,
    /// Where it is in there: empty or nothing where it is all there is.
    #[serde(default)]
    pub plugin_path: Option<String>,
    /// Whether the agents have what it brings.
    #[serde(default = "yes")]
    pub master_enabled: bool,
    /// Whether updates that are safe need no asking.
    #[serde(default = "yes")]
    pub auto_update: bool,
    pub manifest: PluginManifest,
    #[serde(default, deserialize_with = "readable")]
    pub enablements: Vec<PluginScope>,
    /// What its MCP servers are called.
    #[serde(default, deserialize_with = "readable")]
    pub mcp_servers: Vec<String>,
}

fn yes() -> bool {
    true
}

/// Where a plugin was installed for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginScope {
    #[serde(rename = "scope_type")]
    pub kind: PluginScopeKind,
    /// The project's folder.
    #[serde(default, rename = "scope_id")]
    pub folder: Option<String>,
    #[serde(default = "yes", rename = "enabled")]
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginScopeKind {
    /// Every project of the user.
    User,
    #[serde(other)]
    Project,
}

/// A repository that lists plugins, or is one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginSource {
    pub id: String,
    pub name: String,
    #[serde(default, deserialize_with = "words")]
    pub description: Option<String>,
    #[serde(default)]
    pub repo_url: String,
    /// Whether it is Fleetify's own.
    #[serde(default)]
    pub is_official: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// A plugin that a source lists.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CatalogPlugin {
    pub source_id: String,
    #[serde(default)]
    pub source_name: String,
    #[serde(default)]
    pub source_is_official: bool,
    /// Where it is in there: empty where it is all there is.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub featured: bool,
    /// Whether it leads to a service that the user signs in to.
    #[serde(default)]
    pub connector: bool,
    pub manifest: PluginManifest,
}

/// All about a plugin that a source lists, in its latest version.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginDetail {
    pub source_id: String,
    #[serde(default)]
    pub source_name: String,
    #[serde(default)]
    pub source_is_official: bool,
    #[serde(default)]
    pub path: String,
    pub manifest: PluginManifest,
    /// In markdown, as its maker wrote it.
    #[serde(default)]
    pub readme_md: Option<String>,
    #[serde(default)]
    pub changelog_md: Option<String>,
    #[serde(default)]
    pub repo_url: String,
}

/// A folder that the user's own changes to a plugin were moved to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginBackup {
    pub plugin: String,
    pub path: String,
    /// In RFC 3339.
    pub time: String,
}

/// What the user was shown of a plugin. The backend installs that and nothing
/// else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PluginShown {
    #[serde(rename = "expected_version", skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(rename = "expected_declares", skip_serializing_if = "Option::is_none")]
    pub declares: Option<Declares>,
    /// The [`PluginReview::fingerprint`] that the user agreed to.
    #[serde(rename = "confirm_inventory", skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<String>,
}

/// What a plugin is installed with. It holds secrets, so it can't be printed.
#[derive(Clone, Serialize)]
pub struct PluginOrder {
    pub source_id: String,
    pub plugin_path: String,
    pub secrets: BTreeMap<String, String>,
    #[serde(flatten)]
    pub shown: PluginShown,
}

/// What came of installing or updating a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginChange {
    Done(PluginDone),
    /// It has more in it than it says. Nothing was done: the user has to agree
    /// to what is in it.
    Exceeds(Box<PluginReview>),
    /// Nobody asked for the update, and it brings what the user has to look at:
    /// why, in the words that end "it …".
    Held(Vec<String>),
}

/// A plugin is as it was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PluginDone {
    /// Which one it is. Only after installing one.
    #[serde(default)]
    pub install_id: Option<String>,
    /// Where the user's own changes to its files are now, if there were any.
    #[serde(default)]
    pub backup: Option<String>,
}

/// What is really in a plugin that says less.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginReview {
    #[serde(default)]
    pub inventory: PluginInventory,
    #[serde(default, deserialize_with = "readable")]
    pub excess: Vec<PluginExcess>,
    /// Stands for exactly this.
    pub fingerprint: String,
}

/// What there is more of than a plugin says.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginExcess {
    pub kind: String,
    pub declared: usize,
    pub found: usize,
}

/// What a plugin's files hold.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PluginInventory {
    pub mcp_servers: Vec<PluginServer>,
    pub hooks: Vec<String>,
    pub commands: Vec<String>,
    pub skills: Vec<String>,
    pub subagents: Vec<String>,
    pub templates: Vec<String>,
    pub workflows: Vec<String>,
}

/// An MCP server as a plugin defines it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PluginServer {
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    /// The names of what it is given, never the values.
    pub env: Vec<String>,
    pub headers: Vec<String>,
    pub oauth: Vec<String>,
    /// The commands that its settings have an agent run.
    pub runs: Vec<String>,
}

/// Why the backend wants to hear from the user first (a 409).
#[derive(Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub(crate) enum PluginConflict {
    InventoryExceedsDeclared(Box<PluginReview>),
    UpdateNeedsReview {
        #[serde(default)]
        reasons: Vec<String>,
    },
}

#[derive(Deserialize)]
pub(crate) struct PluginSecrets {
    #[serde(default, deserialize_with = "readable")]
    pub secrets: Vec<PluginSecret>,
}
