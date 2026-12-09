//! Secrets, enabling, MCP ownership and uninstalling.

use super::*;

/// The MCP servers this install owns: those it recorded adding. For an
/// install made before that was recorded, they're worked out once from the
/// registry (the entries still as the plugin wrote them) and recorded.
pub fn owned_mcp(install_id: &str, install_path: &std::path::Path) -> Vec<String> {
    if let Some(names) = super::super::state::get(install_id).mcp_servers {
        return names;
    }
    let secrets = super::super::plugin_secrets::get(&fleetify_core::fleetify_home(), install_id);
    let names = mcp_materialize::infer_owned(install_path, &secrets);
    record_mcp(install_id, names.clone());
    names
}

pub(super) fn record_mcp(install_id: &str, names: Vec<String>) {
    if let Err(e) = super::super::state::set_mcp_servers(install_id, names) {
        tracing::warn!(target: "plugins.installer", "recording {install_id}'s MCP servers failed: {e}");
    }
}

/// Store edited secrets and re-apply them to this install's own MCP
/// servers, never to another entry that shares a name.
pub fn set_secrets(
    install_id: &str,
    patch: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let dir = plugins_dir().join(install_id);
    // Ownership is worked out against the secrets the entries hold now.
    let owned = owned_mcp(install_id, &dir);
    let home = fleetify_core::fleetify_home();
    super::super::plugin_secrets::merge(&home, install_id, patch)?;
    mcp_materialize::rematerialize_owned(
        &dir,
        &super::super::plugin_secrets::get(&home, install_id),
        &owned,
    );
    Ok(())
}

/// Turn a plugin on or off. Off removes the files it wrote into the agents'
/// homes (skills, commands, sub-agents, hooks); its MCP servers stay in the
/// registry but no session mounts them and no probe starts them; and its
/// templates, workflows and Fleetify commands are hidden. On writes the
/// files back. Setting the state it already has changes nothing. Returns
/// the backup folder the user's changes moved to, if turning it off moved
/// any.
pub fn set_enabled(install_id: &str, enabled: bool) -> Result<Option<PathBuf>, InstallError> {
    let dir = existing_install(install_id)?;
    // Its servers must be on record before the spawn-time filter reads them.
    let owned = owned_mcp(install_id, &dir);
    let was = super::super::state::get(install_id).master_enabled;
    let mut backup = None;
    super::super::state::set_master_enabled(install_id, enabled)?;
    if was == enabled && !enabled {
        // Turned off again: retry what is still on the record.
        let left = super::super::state::get(install_id)
            .materialized
            .unwrap_or_default();
        if !left.is_empty() {
            backup = retry_leftovers(install_id, left);
        }
    }
    if was != enabled {
        if enabled {
            let m = manifest::parse_installed(&dir)
                .map_err(|e| InstallError::Manifest(e.to_string()))?;
            let (_, written) = materialize_providers(&m.name, &dir, &m.providers);
            let left = super::super::state::get(install_id)
                .materialized
                .unwrap_or_default();
            record_materialized(install_id, written, left);
        } else {
            let out = remove_materialized(install_id, &dir);
            record_materialized(install_id, Vec::new(), out.left);
            backup = out.backup;
        }
    }
    for name in &owned {
        crate::services::mcp::status::forget(name);
    }
    Ok(backup)
}

/// Once per install made before its files and MCP servers were recorded:
/// record them. One that was turned off then has its files removed now,
/// as turning a plugin off does today. Run at startup.
pub fn record_legacy_installs() {
    let Ok(rd) = std::fs::read_dir(plugins_dir()) else {
        return;
    };
    for ent in rd.flatten() {
        let id = ent.file_name().to_string_lossy().into_owned();
        let dir = ent.path();
        if id.starts_with('.') || !dir.is_dir() {
            continue;
        }
        let Ok(m) = manifest::parse_installed(&dir) else {
            continue;
        };
        owned_mcp(&id, &dir);
        let st = super::super::state::get(&id);
        if st.materialized.is_some() {
            continue;
        }
        if st.master_enabled {
            let present = m
                .providers
                .iter()
                .filter_map(|p| materializers::planned_paths(&m.name, &dir, p).ok())
                .flat_map(|r| r.paths)
                .filter(|p| std::fs::symlink_metadata(p).is_ok())
                .collect();
            record_materialized(&id, present, Vec::new());
        } else {
            let out = remove_materialized(&id, &dir);
            record_materialized(&id, Vec::new(), out.left);
        }
    }
}

/// A plugin's OpenCode sub-agents written before OpenCode 2 have no `mode`,
/// so OpenCode 2 takes them for primary agents. Mark each one a sub-agent,
/// as installing does now, and record the new digest; a file changed since
/// the install wrote it is the user's and is left alone. If the new digests
/// can't be recorded, the files get their old text back, so the record
/// still matches them and the next start tries again. Run at startup.
pub fn mark_opencode_subagents() {
    let Ok(rd) = std::fs::read_dir(plugins_dir()) else {
        return;
    };
    for ent in rd.flatten() {
        let id = ent.file_name().to_string_lossy().into_owned();
        let dir = ent.path();
        if id.starts_with('.') || !dir.is_dir() {
            continue;
        }
        let st = super::super::state::get(&id);
        let Some(mut written) = st.materialized.filter(|_| st.master_enabled) else {
            continue;
        };
        let Ok(m) = manifest::parse_installed(&dir) else {
            continue;
        };
        if !m.providers.iter().any(|p| p == "opencode") {
            continue;
        }
        let mut rewritten: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for path in materializers::opencode_subagent_paths(&m.name, &dir) {
            let key = path.to_string_lossy();
            let Some(w) = written.iter_mut().find(|w| w.path == key) else {
                continue;
            };
            let untouched = w
                .digest
                .as_ref()
                .is_some_and(|d| inventory::file_digest(&path).ok().as_ref() == Some(d));
            if !untouched {
                continue;
            }
            let Ok(before) = std::fs::read(&path) else {
                continue;
            };
            if materializers::ensure_opencode_subagent(&path).unwrap_or(false) {
                w.digest = inventory::file_digest(&path).ok();
                rewritten.push((path, before));
            }
        }
        if rewritten.is_empty() {
            continue;
        }
        if let Err(e) = super::super::state::set_materialized(&id, written) {
            tracing::warn!(target: "plugins.installer", "recording {id}'s files failed: {e}");
            for (path, before) in rewritten {
                let _ = crate::services::fs::atomic_file::write(
                    &path,
                    &before,
                    crate::services::fs::atomic_file::Access::Inherit,
                );
            }
        }
    }
}

/// The install dir of `install_id`, refusing an id that could leave the
/// plugins dir or names nothing installed.
fn existing_install(install_id: &str) -> Result<PathBuf, InstallError> {
    if install_id.is_empty()
        || install_id.contains('/')
        || install_id.contains('\\')
        || install_id.contains("..")
    {
        return Err(InstallError::PathEscape(install_id.into()));
    }
    let dir = plugins_dir().join(install_id);
    if !dir.is_dir() {
        return Err(InstallError::NotInstalled(install_id.into()));
    }
    Ok(dir)
}

pub fn uninstall(install_id: &str) -> Result<Option<PathBuf>, InstallError> {
    // Refuse anything with a slash or `..` — `install_id` is the
    // plugin name which is kebab-validated, but the caller might send
    // garbage. Defense in depth.
    if install_id.is_empty()
        || install_id.contains('/')
        || install_id.contains('\\')
        || install_id.contains("..")
    {
        return Err(InstallError::PathEscape(install_id.into()));
    }
    // Without a readable record of what it wrote, refuse rather than guess.
    if let super::super::state::Toggles::Unreadable = super::super::state::toggles() {
        return Err(InstallError::StateUnreadable(
            fleetify_core::fleetify_home()
                .join("plugin_state.json")
                .to_string_lossy()
                .into_owned(),
        ));
    }
    let dir = plugins_dir().join(install_id);
    if !dir.exists() {
        // Idempotent; but retry what an earlier uninstall couldn't take out.
        let left = super::super::state::get(install_id)
            .materialized
            .unwrap_or_default();
        if left.is_empty() {
            return Ok(None);
        }
        return Ok(retry_leftovers(install_id, left));
    }
    // Remove what the install wrote into the agents' homes BEFORE the
    // install dir goes (a legacy install's paths are read from its files).
    let taken = remove_materialized(install_id, &dir);
    // Drop the MCP servers this install added, and their stored sign-ins;
    // a same-named entry of the user's was never this plugin's and stays.
    let owned = owned_mcp(install_id, &dir);
    mcp_materialize::remove_servers(&owned);
    for name in &owned {
        crate::services::mcp::secrets::delete(name);
    }
    // A provider's sign-in for a service none of the servers left uses
    // (Gmail's, once the Gmail plugin goes) goes too.
    if !owned.is_empty() {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(crate::services::mcp::providers::release_unused());
        }
    }
    super::super::plugin_secrets::delete(&fleetify_core::fleetify_home(), install_id);
    std::fs::remove_dir_all(&dir)?;
    if let Err(e) = super::super::state::remove(install_id) {
        tracing::warn!(target: "plugins.installer", "forgetting {install_id}'s state failed: {e}");
    }
    // Keep what couldn't be taken out on the record, for a later retry.
    if !taken.left.is_empty() {
        if let Err(e) = super::super::state::set_materialized(install_id, taken.left) {
            tracing::warn!(target: "plugins.installer", "recording {install_id}'s leftovers failed: {e}");
        }
    }
    Ok(taken.backup)
}
