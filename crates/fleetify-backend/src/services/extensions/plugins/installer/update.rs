//! Updating an installed plugin from its git source.

use super::*;

/// Update an installed plugin in place: re-clone the source at HEAD,
/// unmaterialize the OLD components/MCP, swap the install dir, then
/// re-materialize and re-apply the PRESERVED secrets. Does NOT touch the
/// secret store or plugin_state (scopes/auto_update survive). Unlike
/// `uninstall`, secrets are kept; unlike `install_from_git`, an existing
/// install dir is expected (overwritten).
pub async fn update_from_git(
    install_id: &str,
    repo_url: &str,
    plugin_path: &str,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    update_from_git_pinned(install_id, repo_url, plugin_path, None, approval).await
}

/// [`update_from_git`], with the clone moved to commit `pin` when given.
pub async fn update_from_git_pinned(
    install_id: &str,
    repo_url: &str,
    plugin_path: &str,
    pin: Option<&str>,
    approval: &Approval,
) -> Result<InstallResult, InstallError> {
    let plugins = plugins_dir();
    let install_path = plugins.join(install_id);
    let secrets = super::super::plugin_secrets::get(&fleetify_core::fleetify_home(), install_id);

    // 1. Clone to staging FIRST — only touch the installed dir after success.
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
        let pinned = super::git::pin_commit(&tmp, sha).await;
        if !pinned.ok {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Clone(format!(
                "couldn't check out {sha} of {repo_url}: {}",
                pinned.stderr.trim()
            )));
        }
    }
    let plugin_root = match plugin_subdir(&tmp, plugin_path)
        .and_then(|p| ensure_plain_tree(&tmp, &p).map(|()| p))
    {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };
    if super::super::claude_format::is_claude_plugin(&plugin_root) {
        if let Err(e) = super::super::claude_format::convert(&plugin_root) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Manifest(format!("Claude plugin: {e}")));
        }
    }
    let m = match manifest::parse_plugin(&plugin_root) {
        Ok(m) => m,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(InstallError::Manifest(e.to_string()));
        }
    };
    if m.name != install_id {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Manifest(format!(
            "plugin renamed ({install_id} -> {}); reinstall to apply",
            m.name
        )));
    }
    if let Some(min) = manifest::needs_newer_fleetify(&m) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(InstallError::Manifest(format!(
            "this update of {} needs Fleetify {min} or newer. Update Fleetify, then update the plugin.",
            m.name
        )));
    }
    // The update must be what the user was shown, and one nobody is
    // watching applies only when it adds or changes no piece that runs code.
    let new_inventory = match check_approval(&m, &plugin_root, approval) {
        Ok(inv) => inv,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };
    if !approval.attended {
        let reasons = inventory::read(&install_path)
            .map(|old| inventory::changes_needing_review(&old, &new_inventory));
        let held = match reasons {
            Ok(r) if r.is_empty() => None,
            Ok(r) => Some(InstallError::NeedsReview(r)),
            Err(e) => Some(e.into()),
        };
        if let Some(e) = held {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    }

    // 2. Unmaterialize the OLD install (components + its own MCP servers),
    //    preserving secrets. The servers' entries are kept aside so one that
    //    keeps its URL keeps its sign-in settings.
    let taken = remove_materialized(install_id, &install_path);
    let owned_before = owned_mcp(install_id, &install_path);
    let previous: std::collections::BTreeMap<String, Value> = owned_before
        .iter()
        .filter_map(|n| crate::services::mcp::registry::get(n).map(|c| (n.clone(), c)))
        .collect();
    mcp_materialize::remove_servers(&owned_before);

    // 3. Swap the dir: drop old, place new subtree.
    let _ = std::fs::remove_dir_all(&install_path);
    if plugin_path.trim_matches('/').is_empty() {
        if std::fs::rename(&tmp, &install_path).is_err() {
            copy_dir_recursive(&tmp, &install_path)?;
            let _ = std::fs::remove_dir_all(&tmp);
        }
    } else {
        let copy_res = copy_dir_recursive(&plugin_root, &install_path);
        let _ = std::fs::remove_dir_all(&tmp);
        copy_res?;
    }

    // 4. Re-materialize the NEW install + re-apply preserved secrets. Step 2
    //    dropped this install's own servers, so they're added afresh; a name
    //    that is someone else's entry is skipped, never overwritten. A server
    //    the new version no longer ships loses its stored sign-in.
    //    A plugin that is turned off stays off: its files aren't written.
    let (materialization, written) = if super::super::state::toggles().is_enabled(install_id) {
        materialize_providers(&m.name, &install_path, &m.providers)
    } else {
        (serde_json::Map::new(), Vec::new())
    };
    record_materialized(&m.name, written, taken.left);
    let mcp_res = mcp_materialize::materialize_mcp_keeping(&install_path, &secrets, &previous);
    for gone in owned_before.iter().filter(|n| !mcp_res.added.contains(n)) {
        crate::services::mcp::secrets::delete(gone);
    }
    record_mcp(&m.name, mcp_res.added.clone());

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
        backup: taken.backup.map(|p| p.to_string_lossy().into_owned()),
    })
}
