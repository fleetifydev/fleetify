//! Simple JSON-backed plugin state store for MVP enable/scope tracking.
//! Lives at `~/.fleetify/plugin_state.json` — separate from the
//! `plugin_installs` / `plugin_enablements` DB tables which are
//! reserved for the full marketplace-integration foundation. The
//! renderer's Library tab toggles flip rows in this file; the
//! installer's per-provider materialization is a follow-up.
//!
//! File shape:
//! ```json
//! {
//!   "<install_id>": {
//!     "master_enabled": true,
//!     "scopes": [
//!       { "scope_type": "user", "scope_id": null, "enabled": true },
//!       { "scope_type": "session", "scope_id": "<uuid>", "enabled": true }
//!     ]
//!   }
//! }
//! ```
//! All writes go through atomic rename so a crash mid-write doesn't
//! corrupt the index.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

const FILE: &str = "plugin_state.json";

fn fleetify_dir() -> PathBuf {
    fleetify_core::fleetify_home()
}

fn state_path() -> PathBuf {
    fleetify_dir().join(FILE)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScopeEntry {
    pub scope_type: String,
    #[serde(default)]
    pub scope_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginState {
    #[serde(default = "default_true")]
    pub master_enabled: bool,
    /// Whether this plugin participates in the automatic update sweep.
    /// Defaults on — every plugin auto-updates unless the user opts out.
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default)]
    pub scopes: Vec<ScopeEntry>,
    /// Marketplace provenance recorded at install time so the Installed
    /// tab can route back to the plugin's detail page (and a future
    /// update can re-fetch from the right source). `None` for installs
    /// made before provenance tracking — the renderer falls back to a
    /// local-only detail view in that case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_path: Option<String>,
    /// The paths this install wrote into the agents' homes, so uninstall,
    /// update and disable remove exactly those. `None` for an install made
    /// before they were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materialized: Option<Vec<WrittenPath>>,
    /// The registry names of the MCP servers this install added, the only
    /// entries its update, secret edit, disable and uninstall may touch.
    /// `None` for an install made before they were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<String>>,
}

/// A path an install wrote into an agent's home, with a digest of each file
/// it wrote there, so removing it can tell its files from ones changed or
/// added since.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WrittenPath {
    pub path: String,
    /// For a file: the digest of what was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// For a folder: each file written in it, by relative path, with its
    /// digest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

// Manual Default so master_enabled mirrors the serde `default_true` —
// a freshly-installed plugin shows up as enabled in the renderer
// without an explicit toggle round-trip.
impl Default for PluginState {
    fn default() -> Self {
        Self {
            master_enabled: true,
            auto_update: true,
            scopes: Vec::new(),
            source_id: None,
            plugin_path: None,
            materialized: None,
            mcp_servers: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateDoc {
    #[serde(flatten)]
    pub plugins: BTreeMap<String, PluginState>,
}

impl StateDoc {
    /// Whether the install is turned on. One with no entry is.
    pub fn is_enabled(&self, install_id: &str) -> bool {
        self.plugins
            .get(install_id)
            .is_none_or(|st| st.master_enabled)
    }
}

/// The plugins' on/off states, for code that decides what runs. Fails
/// closed: when the state file exists but can't be read or parsed, every
/// plugin counts as off (an empty state would count every one as on).
pub enum Toggles {
    Known(StateDoc),
    Unreadable,
}

impl Toggles {
    pub fn is_enabled(&self, install_id: &str) -> bool {
        match self {
            Toggles::Known(doc) => doc.is_enabled(install_id),
            Toggles::Unreadable => false,
        }
    }
}

pub fn toggles() -> Toggles {
    match load_for_update() {
        Ok(doc) => Toggles::Known(doc),
        Err(e) => {
            tracing::warn!(target: "plugins.state", "plugin state unreadable, treating every plugin as off: {e}");
            Toggles::Unreadable
        }
    }
}

/// The MCP server names in every installed plugin's `mcp.json`: the names
/// a plugin may own, when the record of which it does can't be read.
fn names_in_installed_plugins() -> std::collections::BTreeSet<String> {
    let Ok(rd) = std::fs::read_dir(fleetify_dir().join("plugins")) else {
        return Default::default();
    };
    rd.flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| super::mcp_materialize::read_plugin_mcp(&e.path()))
        .flatten()
        .map(|(name, _)| name)
        .collect()
}

/// Whether a plugin owns the MCP server `name`. When the state file can't
/// be read, any name an installed plugin ships counts as the plugin's.
pub fn is_plugin_owned(name: &str) -> bool {
    match toggles() {
        Toggles::Known(_) => mcp_owner(name).is_some(),
        Toggles::Unreadable => names_in_installed_plugins().contains(name),
    }
}

pub fn load() -> StateDoc {
    load_for_update().unwrap_or_default()
}

/// The doc, for a read-modify-write: an error (not an empty doc) when the
/// file exists but can't be read or parsed, so one malformed entry can't get
/// every plugin's scopes and provenance wiped by the next save.
fn load_for_update() -> std::io::Result<StateDoc> {
    match crate::services::fs::atomic_file::read_existing(&state_path())? {
        Some(s) if !s.trim().is_empty() => serde_json::from_str(&s)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        _ => Ok(StateDoc::default()),
    }
}

/// One read-modify-write at a time: concurrent updates would each start
/// from the same file and the last save would drop the other's change.
fn update(change: impl FnOnce(&mut StateDoc)) -> std::io::Result<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut doc = load_for_update()?;
    change(&mut doc);
    save(&doc)
}

pub fn save(doc: &StateDoc) -> std::io::Result<()> {
    let _ = std::fs::create_dir_all(fleetify_dir());
    let body = serde_json::to_string_pretty(doc).map_err(std::io::Error::other)?;
    crate::services::fs::atomic_file::write(
        &state_path(),
        body.as_bytes(),
        crate::services::fs::atomic_file::Access::Inherit,
    )
}

pub fn get(install_id: &str) -> PluginState {
    load().plugins.remove(install_id).unwrap_or_default()
}

pub fn set_master_enabled(install_id: &str, enabled: bool) -> std::io::Result<()> {
    update(|doc| {
        doc.plugins
            .entry(install_id.to_string())
            .or_default()
            .master_enabled = enabled;
    })
}

/// Opt a plugin in/out of the automatic update sweep.
pub fn set_auto_update(install_id: &str, auto_update: bool) -> std::io::Result<()> {
    update(|doc| {
        doc.plugins
            .entry(install_id.to_string())
            .or_default()
            .auto_update = auto_update;
    })
}

/// Record the marketplace source + subpath an install came from. An empty
/// `plugin_path` (single-plugin repo / root manifest) is stored as `None`.
pub fn set_origin(install_id: &str, source_id: &str, plugin_path: &str) -> std::io::Result<()> {
    update(|doc| {
        let entry = doc.plugins.entry(install_id.to_string()).or_default();
        entry.source_id = Some(source_id.to_string());
        entry.plugin_path = if plugin_path.is_empty() {
            None
        } else {
            Some(plugin_path.to_string())
        };
    })
}

/// Record the paths an install wrote into the agents' homes.
pub fn set_materialized(install_id: &str, paths: Vec<WrittenPath>) -> std::io::Result<()> {
    update(|doc| {
        doc.plugins
            .entry(install_id.to_string())
            .or_default()
            .materialized = Some(paths);
    })
}

/// Record the MCP servers an install added.
pub fn set_mcp_servers(install_id: &str, names: Vec<String>) -> std::io::Result<()> {
    update(|doc| {
        doc.plugins
            .entry(install_id.to_string())
            .or_default()
            .mcp_servers = Some(names);
    })
}

/// A server the user adds under a name a plugin once owned is the user's:
/// the name leaves every install's record, so no plugin update, disable
/// or uninstall touches it.
pub fn disown_mcp(name: &str) -> std::io::Result<()> {
    update(|doc| {
        for st in doc.plugins.values_mut() {
            if let Some(names) = st.mcp_servers.as_mut() {
                names.retain(|n| n != name);
            }
        }
    })
}

/// The install that recorded the MCP server `name` as its own, if any.
pub fn mcp_owner(name: &str) -> Option<String> {
    load().plugins.into_iter().find_map(|(id, st)| {
        st.mcp_servers
            .is_some_and(|names| names.iter().any(|n| n == name))
            .then_some(id)
    })
}

/// The MCP servers of plugins that are turned off: no session mounts them
/// and no probe starts them. Fails closed with the state file (`toggles`).
pub fn disabled_mcp_names() -> std::collections::BTreeSet<String> {
    match toggles() {
        Toggles::Known(doc) => doc
            .plugins
            .into_values()
            .filter(|st| !st.master_enabled)
            .flat_map(|st| st.mcp_servers.unwrap_or_default())
            .collect(),
        // Every plugin counts as off, and any name one ships as its own.
        Toggles::Unreadable => names_in_installed_plugins(),
    }
}

/// Forget an install entirely (on uninstall). A reinstall starts afresh.
pub fn remove(install_id: &str) -> std::io::Result<()> {
    update(|doc| {
        doc.plugins.remove(install_id);
    })
}

/// Add or update a `(scope_type, scope_id)` row for a plugin. Replaces
/// any prior entry with the same scope key — the renderer toggles a
/// single scope on/off, not a list of duplicates.
pub fn upsert_scope(
    install_id: &str,
    scope_type: &str,
    scope_id: Option<&str>,
    enabled: bool,
) -> std::io::Result<()> {
    update(|doc| {
        let entry = doc.plugins.entry(install_id.to_string()).or_default();
        let scope_id_owned = scope_id.map(String::from);
        let pos = entry
            .scopes
            .iter()
            .position(|s| s.scope_type == scope_type && s.scope_id == scope_id_owned);
        let new = ScopeEntry {
            scope_type: scope_type.to_string(),
            scope_id: scope_id_owned,
            enabled,
        };
        match pos {
            Some(i) => entry.scopes[i] = new,
            None => entry.scopes.push(new),
        }
    })
}

/// Remove a scope row entirely (renderer's "unscope" action).
pub fn remove_scope(
    install_id: &str,
    scope_type: &str,
    scope_id: Option<&str>,
) -> std::io::Result<()> {
    update(|doc| {
        // Nothing to remove → silent success.
        if let Some(entry) = doc.plugins.get_mut(install_id) {
            let scope_id_owned = scope_id.map(String::from);
            entry
                .scopes
                .retain(|s| !(s.scope_type == scope_type && s.scope_id == scope_id_owned));
        }
    })
}

#[cfg(test)]
mod tests;
