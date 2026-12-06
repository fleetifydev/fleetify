//! Plugin installer — git-clone + manifest-parse + canonical
//! placement under `<FLEETIFY_HOME>/plugins/<name>/`. Phase-4 minimum
//! viable subset of `services/plugins/installer.py`.
//!
//! What this covers:
//! - `install_from_git(repo_url, plugin_path, secrets)`: clones the repo
//!   to a temp dir, locates the plugin at `plugin_path` (empty = repo
//!   root), parses `.fleetify-plugin/plugin.json`, validates name +
//!   semver + provider whitelist, rejects legacy root dirs, computes the
//!   canonical install path, places the plugin's subtree, materializes
//!   per-provider components + MCP servers (resolving `${secret:KEY}`).
//!   Refuses overwrites — caller must uninstall first. The marketplace
//!   router resolves `source_id` → `repo_url` before calling this.
//! - `uninstall(install_id)`: rm -rf the install dir + unmaterialize.
//!   Idempotent.
//!
//! What gets installed must be what the user was shown (`Approval`): the
//! clone must hold the version the marketplace listed, its real inventory
//! (`super::inventory`) may exceed the declared component counts only once
//! the user has confirmed that exact inventory, and an unattended update
//! that adds or changes an MCP server, a hook or a command waits for the
//! user.
//!
//! Deferred to follow-up commits:
//! - DB rows in plugin_installs / plugin_enablements (scope currently
//!   lives in `plugin_state.json` via `super::state`).
//! - Version pinning by tag / SHA (currently always tracks the
//!   default branch HEAD).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{Declares, PluginManifest};
use super::{inventory, manifest, materializers, mcp_materialize};
use crate::services::fs::copy_dir_recursive;

mod approval;
mod backups;
mod git;
mod state_ops;
mod takeout;
mod tree;
mod update;

pub use approval::*;
pub use backups::*;
use git::*;
pub use state_ops::*;
use takeout::*;
use tree::*;
pub use update::*;

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("clone failed: {0}")]
    Clone(String),
    #[error("manifest parse failed: {0}")]
    Manifest(String),
    #[error("plugin '{0}' already installed; uninstall first")]
    AlreadyInstalled(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("install path '{0}' resolves outside the plugins dir")]
    PathEscape(String),
    #[error("the plugin ships a symbolic link ({0}); plugins with symlinks aren't installed")]
    Symlink(String),
    #[error("plugin '{0}' is not installed")]
    NotInstalled(String),
    #[error("the plugin state can't be read ({0}); fix or remove it, then try again")]
    StateUnreadable(String),
    #[error(
        "the plugin's repository holds version {found}, not the {expected} the marketplace listed; refresh the marketplace and try again"
    )]
    VersionMismatch { expected: String, found: String },
    #[error("the plugin ships more than its listing shows: {}", describe_excess(&.0.excess))]
    NeedsConfirmation(Box<InventoryReview>),
    #[error("the update {}, so it waits for you to apply it", .0.join(", "))]
    NeedsReview(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallResult {
    pub install_id: String,
    pub install_path: String,
    pub manifest: Value,
    /// The backup folder the user's changes to the plugin's files moved to,
    /// if any did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

fn plugins_dir() -> PathBuf {
    fleetify_core::fleetify_home().join("plugins")
}

/// Clone `repo_url`, locate the plugin at `plugin_path` within the clone
/// (empty = the repo root, for a single-plugin repo), and place it at
/// `<FLEETIFY_HOME>/plugins/<manifest.name>/`. `install_id` matches the
/// on-disk dir name so subsequent endpoints can address the install by
/// name. `secrets` are forwarded to MCP materialization to resolve any
/// `${secret:KEY}` placeholders in the plugin's `mcp.json`.
pub async fn install_from_git(
    repo_url: &str,
    plugin_path: &str,
    secrets: &std::collections::BTreeMap<String, String>,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    install_from_git_pinned(repo_url, plugin_path, None, secrets, approval).await
}

/// [`install_from_git`], with the clone moved to commit `pin` when given (a
/// catalog's pin for a plugin kept in another repository).
pub async fn install_from_git_pinned(
    repo_url: &str,
    plugin_path: &str,
    pin: Option<&str>,
    secrets: &std::collections::BTreeMap<String, String>,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    // 1. Clone to a temp dir under the plugins parent.
    let plugins = plugins_dir();
    std::fs::create_dir_all(&plugins)?;
    let tmp = plugins.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    let clone_res = clone_shallow(repo_url, &tmp).await;
    if !clone_res.ok {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Clone(format!(
            "git clone {repo_url} failed: {}",
            clone_res.stderr.trim()
        )));
    }
    if let Some(sha) = pin {
        let pinned = git::pin_commit(&tmp, sha).await;
        if !pinned.ok {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Clone(format!(
                "couldn't check out {sha} of {repo_url}: {}",
                pinned.stderr.trim()
            )));
        }
    }

    // 2. Resolve the plugin root within the clone. A marketplace plugin
    //    lives in a subdir (`plugin_path`); a single-plugin repo carries
    //    its manifest at the clone root (`plugin_path` empty).
    let plugin_root = match plugin_subdir(&tmp, plugin_path)
        .and_then(|p| ensure_plain_tree(&tmp, &p).map(|()| p))
    {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };

    // 3. A Claude Code plugin is rewritten into Fleetify's layout first.
    if super::claude_format::is_claude_plugin(&plugin_root) {
        if let Err(e) = super::claude_format::convert(&plugin_root) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Manifest(format!("Claude plugin: {e}")));
        }
    }
    // Parse the manifest from the plugin root.
    let m = manifest::parse_plugin(&plugin_root).map_err(|e| {
        let _ = std::fs::remove_dir_all(&tmp);
        InstallError::Manifest(e.to_string())
    })?;
    // A plugin may use what only a newer Fleetify understands (a built-in
    // provider's sign-in, …); this build would pass it to the agents as is.
    if let Some(min) = manifest::needs_newer_fleetify(&m) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Manifest(format!(
            "{} needs Fleetify {min} or newer. Update Fleetify, then install it.",
            m.name
        )));
    }

    // 4. Compute the install path. `name` is kebab-validated in
    //    parse_plugin (`^[a-z0-9][a-z0-9-]*$` — no `/`, `\`, `.`, `:`), so
    //    the join is always a direct child of `plugins`. Defense-in-depth:
    //    confirm that, but WITHOUT fs::canonicalize — on Windows canonicalize
    //    returns a `\\?\` verbatim-prefixed path the plain joined path lacks,
    //    so a `starts_with` against it rejected EVERY valid install.
    let install_path = plugins.join(&m.name);
    if !name_stays_in_dir(&plugins, &m.name) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::PathEscape(
            install_path.to_string_lossy().into_owned(),
        ));
    }
    if install_path.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::AlreadyInstalled(m.name.clone()));
    }
    // What the files would install must be what the user was shown.
    if let Err(e) = check_approval(&m, &plugin_root, approval) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }

    // 5. Place the plugin dir. A root install renames the whole clone
    //    (fast path). A subdir install copies just the plugin's subtree
    //    so the clone's `.git` and sibling plugins stay out of the
    //    install dir, then drops the clone.
    if plugin_path.is_empty() {
        // Atomic-ish move: rename tmp → install_path. fs::rename across
        // filesystems can fail on Linux; fall back to a recursive copy.
        if let Err(e) = std::fs::rename(&tmp, &install_path) {
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(18 /* EXDEV */)
            {
                // Cross-device rename — fall back to recursive copy + cleanup.
                copy_dir_recursive(&tmp, &install_path)?;
                let _ = std::fs::remove_dir_all(&tmp);
            } else {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(e.into());
            }
        }
    } else {
        let copy_res = copy_dir_recursive(&plugin_root, &install_path);
        let _ = std::fs::remove_dir_all(&tmp);
        copy_res?;
    }

    // Nothing of this name is installed, so any state under it is left over
    // (older builds kept it at uninstall): take out what an earlier
    // uninstall couldn't, so the new copy is written, then start afresh.
    let stale = take_out_all(
        &m.name,
        super::state::get(&m.name).materialized.unwrap_or_default(),
    );
    if let Err(e) = super::state::remove(&m.name) {
        tracing::warn!(target: "plugins.installer", "clearing {}'s old state failed: {e}", m.name);
    }

    // Materialize per-provider components into ~/.claude/, ~/.gemini/,
    // ~/.codex/ for every provider the manifest declares. Best-effort —
    // a single provider's materialization failure (missing home dir,
    // permission error) logs + continues so the install still completes.
    let (materialization, written) = materialize_providers(&m.name, &install_path, &m.providers);
    record_materialized(&m.name, written, stale.left);

    // Materialize MCP servers into the shared registry — the per-bridge
    // emitters fan them out to every agent at spawn, so this one write
    // covers all MCP-capable providers. Install-time `secrets` resolve
    // `${secret:KEY}` placeholders in the plugin's mcp.json; a key the
    // user didn't supply stays literal (never blanked).
    let mcp_res = mcp_materialize::materialize_mcp(&install_path, secrets);
    record_mcp(&m.name, mcp_res.added.clone());

    // Persist the entered secrets so they can be viewed/edited later and
    // preserved across updates (the install-time map is otherwise lost
    // once it's been inlined into the registry).
    if let Err(e) =
        super::plugin_secrets::set_all(&fleetify_core::fleetify_home(), &m.name, secrets)
    {
        tracing::warn!(target: "plugins.installer", "secret persist failed for {}: {e}", m.name);
    }

    let mut manifest_value = serde_json::to_value(&m).unwrap_or(Value::Null);
    if let Some(obj) = manifest_value.as_object_mut() {
        obj.insert("materialization".into(), Value::Object(materialization));
        obj.insert(
            "mcp".into(),
            serde_json::to_value(&mcp_res).unwrap_or(Value::Null),
        );
    }
    Ok(InstallResult {
        install_id: m.name.clone(),
        install_path: install_path.to_string_lossy().into_owned(),
        manifest: manifest_value,
        backup: stale.backup.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Materialize every provider component the manifest declares. Best-effort:
/// a single provider failure logs + continues. Returns the per-provider map
/// for the install/update response, and every path written.
fn materialize_providers(
    plugin_name: &str,
    install_path: &std::path::Path,
    providers: &[String],
) -> (serde_json::Map<String, Value>, Vec<String>) {
    let mut materialization: serde_json::Map<String, Value> = serde_json::Map::new();
    let mut written = Vec::new();
    for provider in providers {
        match materializers::materialize(plugin_name, install_path, provider) {
            Ok(r) => {
                written.extend(r.paths.iter().cloned());
                materialization.insert(
                    provider.clone(),
                    serde_json::to_value(r).unwrap_or(Value::Null),
                );
            }
            Err(e) => {
                tracing::warn!(target: "plugins.installer", "materialize.{provider} failed for {plugin_name}: {e}");
            }
        }
    }
    (materialization, written)
}

#[cfg(test)]
mod tests;
