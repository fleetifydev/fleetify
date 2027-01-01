//! `/api/plugins/*` — install / update / uninstall use the installer;
//! state lives in a JSON-backed file (`~/.fleetify/plugin_state.json`).
//! The master enable toggle is enforced (`installer::set_enabled`): off
//! removes the plugin's files from the agents' homes, keeps its MCP servers
//! out of sessions and probes, and hides its templates, workflows and
//! commands. Per-scope rows are recorded but not yet enforced: an enabled
//! plugin applies everywhere.

use axum::extract::{Path, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::{ApiError, AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/plugins", get(list_installed).post(install_unsupported))
        .route("/plugins/install", post(install))
        .route("/plugins/backups", get(list_backups))
        .route("/plugins/{install_id}/uninstall", post(uninstall))
        .route("/plugins/{install_id}/update", post(update))
        .route("/plugins/{install_id}", patch(patch_install))
        .route("/plugins/{install_id}/enabled", post(set_enabled))
        .route("/plugins/{install_id}/scope", post(set_scope))
        .route(
            "/plugins/{install_id}/secrets",
            get(secrets_get).put(secrets_put),
        )
}

fn deferred(name: &str) -> Value {
    json!({
        "ok": false,
        "error": format!("plugin foundation not implemented yet (Phase 4 follow-up: {name})")
    })
}

#[derive(Deserialize)]
struct ScopeReq {
    scope_type: String,
    #[serde(default)]
    scope_id: Option<String>,
}

/// Marketplace install request from the renderer's InstallDialog. The
/// plugin is addressed by `(source_id, plugin_path)` — the source row
/// holds the clone URL, the path locates the plugin within it — NOT a raw
/// repo URL. `scope` is the first enablement to apply; `secrets` resolve
/// `${secret:KEY}` placeholders in the plugin's mcp.json.
#[derive(Deserialize)]
struct InstallBody {
    source_id: String,
    #[serde(default)]
    plugin_path: String,
    scope: ScopeReq,
    #[serde(default)]
    secrets: std::collections::BTreeMap<String, String>,
    /// The version the dialog showed (the catalog's).
    #[serde(default)]
    expected_version: Option<String>,
    /// The component counts the dialog showed (the catalog's).
    #[serde(default)]
    expected_declares: Option<crate::services::extensions::plugins::types::Declares>,
    /// The fingerprint of a real inventory the user confirmed.
    #[serde(default)]
    confirm_inventory: Option<String>,
}

impl InstallBody {
    fn approval(&self) -> crate::services::extensions::plugins::installer::Approval {
        crate::services::extensions::plugins::installer::Approval {
            expected_version: self.expected_version.clone(),
            expected_declares: self.expected_declares.clone(),
            confirm_inventory: self.confirm_inventory.clone(),
            attended: true,
        }
    }
}

/// An install or update the user still has to look at becomes a 409 whose
/// body says why (`code`), with what to show them.
fn install_error(e: crate::services::extensions::plugins::installer::InstallError) -> ApiError {
    use crate::services::extensions::plugins::installer::InstallError;
    let msg = e.to_string();
    match e {
        InstallError::AlreadyInstalled(name) => ApiError::Conflict(json!({
            "error": format!("{name} is already installed"),
            "plugin": name,
        })),
        InstallError::VersionMismatch { expected, found } => ApiError::Conflict(json!({
            "code": "version_mismatch",
            "detail": msg,
            "error": msg,
            "expected": expected,
            "found": found,
        })),
        InstallError::NeedsConfirmation(review) => ApiError::Conflict(json!({
            "code": "inventory_exceeds_declared",
            "detail": msg,
            "error": msg,
            "inventory": review.inventory,
            "excess": review.excess,
            "fingerprint": review.fingerprint,
        })),
        InstallError::NeedsReview(reasons) => ApiError::Conflict(json!({
            "code": "update_needs_review",
            "detail": msg,
            "error": msg,
            "reasons": reasons,
        })),
        other => ApiError::Internal(other.to_string()),
    }
}

/// An update request's body: what the user was shown, and whether they
/// asked for it themselves (`attended`). An empty body counts as an update
/// nobody is watching.
fn update_approval(
    body: &[u8],
) -> Result<crate::services::extensions::plugins::installer::Approval, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Default::default());
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("invalid update body: {e}")))
}

async fn list_installed() -> Json<Value> {
    // Scan ~/.fleetify/plugins/ for installed plugins and parse each
    // .fleetify-plugin/plugin.json. Best-effort: anything that fails
    // to parse logs + is omitted from the list so a single bad plugin
    // doesn't make the whole Library tab go 500. The enabled flag +
    // scopes come from the plugin_state.json store (toggle persistence).
    //
    // Response shape matches the Python `list_installs` contract — the
    // manifest is NESTED under `manifest`, not flattened, because the
    // renderer's `PluginInstall` TS type reads `inst.manifest.declares.*`.
    // Flattening crashed the Library page on every entry.
    use crate::services::extensions::plugins::{manifest, state};
    // Resolve the plugins dir via the same FLEETIFY_HOME-aware helper the
    // installer writes through — a hardcoded ~/.fleetify here would hide
    // every install made by an `npm run dev` / FLEETIFY_HOME instance.
    let plugins_dir = fleetify_core::fleetify_home().join("plugins");
    let Ok(rd) = std::fs::read_dir(&plugins_dir) else {
        return Json(Value::Array(Vec::new()));
    };
    // Parse first, then inline every icon in one concurrent pass — the
    // WebView cannot load the remote icon URLs itself (see `icons`).
    let mut parsed: Vec<_> = rd
        .flatten()
        // Dot-dirs are the installer's own (`.staging-<uuid>` clones in
        // flight or left by an interrupted install), never a plugin.
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
            let result = manifest::parse_installed(&entry.path());
            (entry, result)
        })
        .collect();
    let mut manifests: Vec<_> = parsed
        .iter_mut()
        .filter_map(|(_, result)| result.as_mut().ok())
        .collect();
    crate::services::extensions::plugins::icons::inline_all(&mut manifests).await;

    let mut out: Vec<Value> = Vec::new();
    for (entry, result) in parsed {
        let path = entry.path();
        match result {
            Ok(m) => {
                let install_id = entry.file_name().to_string_lossy().to_string();
                let ps = state::get(&install_id);

                // Filesystem timestamps stand in for the DB-tracked
                // installed_at / last_updated_at the Python build used.
                let (installed_at, last_updated_at) = std::fs::metadata(&path)
                    .ok()
                    .map(|meta| {
                        let created = meta
                            .created()
                            .ok()
                            .map(chrono::DateTime::<chrono::Utc>::from);
                        let modified = meta
                            .modified()
                            .ok()
                            .map(chrono::DateTime::<chrono::Utc>::from);
                        (created, modified)
                    })
                    .unwrap_or((None, None));

                let plugin_name = m.name.clone();
                let version = m.version.clone();
                let manifest_v = serde_json::to_value(&m).unwrap_or(Value::Null);
                let enablements: Vec<Value> = ps
                    .scopes
                    .iter()
                    .map(|s| {
                        json!({
                            "scope_type": s.scope_type,
                            "scope_id": s.scope_id,
                            "enabled": s.enabled,
                        })
                    })
                    .collect();
                // Back-compat single-scope summary for callers that read
                // `scope` instead of iterating `enablements`.
                let scope_summary = ps
                    .scopes
                    .iter()
                    .find(|s| s.enabled)
                    .map(|s| s.scope_type.clone())
                    .unwrap_or_else(|| "user".to_string());

                out.push(json!({
                    "id": install_id,
                    "plugin_name": plugin_name,
                    "version": version,
                    "scope": scope_summary,
                    "master_enabled": ps.master_enabled,
                    "auto_update": ps.auto_update,
                    "commit_sha": "",
                    "install_path": path.to_string_lossy(),
                    "installed_at": installed_at.as_ref().map(|t| t.to_rfc3339()),
                    "last_updated_at": last_updated_at.as_ref().map(|t| t.to_rfc3339()),
                    "manifest": manifest_v,
                    "enablements": enablements,
                    // Marketplace provenance (None for pre-provenance installs)
                    // so the Installed tab can route to the plugin's detail.
                    "source_id": ps.source_id,
                    "plugin_path": ps.plugin_path,
                    // The registry names of its MCP servers, so its page
                    // can show their connections (Connect).
                    "mcp_servers": ps.mcp_servers.unwrap_or_else(|| {
                        crate::services::extensions::plugins::mcp_materialize::read_plugin_mcp(&path)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(name, _)| name)
                            .collect()
                    }),
                }));
            }
            Err(e) => {
                tracing::debug!(
                    target: "plugins",
                    "skipping {}: {e}",
                    path.display()
                );
            }
        }
    }
    Json(Value::Array(out))
}
/// Every plugin backup folder (where removals moved the user's changes),
/// newest first.
async fn list_backups() -> Json<Value> {
    Json(json!(
        crate::services::extensions::plugins::installer::list_backups()
    ))
}

async fn install_unsupported() -> Json<Value> {
    Json(deferred("install"))
}
async fn install(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(b): Json<InstallBody>,
) -> Result<Json<Value>, ApiError> {
    use crate::services::extensions::plugins::{installer, state};

    // Resolve the source's clone URL, scoped to the caller — the same
    // lookup the marketplace detail endpoint uses.
    let row: Option<(String,)> =
        sqlx::query_as("SELECT repo_url FROM marketplace_sources WHERE id = ? AND user_id = ?")
            .bind(&b.source_id)
            .bind(&user.id)
            .fetch_optional(&st.auth.pool)
            .await?;
    let Some((repo_url,)) = row else {
        return Err(ApiError::NotFound(format!(
            "source {} not found",
            b.source_id
        )));
    };

    // Clone + place + materialize the specific plugin. Errors surface as
    // real HTTP codes so the renderer's install dialog shows them — the
    // old handler returned 200-with-`ok:false`, which the client read as a
    // silent success and closed the modal without installing anything.
    // A plugin the catalog keeps in another repository installs from there,
    // at the commit the catalog pins.
    let remote = crate::services::extensions::plugins::marketplace_fetch::remote_for(
        &b.source_id,
        &repo_url,
        b.plugin_path.trim(),
    )
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let (clone_url, clone_path, pin) = match &remote {
        Some(r) => (r.repo.as_str(), r.path.as_str(), r.sha.as_deref()),
        None => (repo_url.as_str(), b.plugin_path.trim(), None),
    };
    let result =
        installer::install_from_git_pinned(clone_url, clone_path, pin, &b.secrets, &b.approval())
            .await
            .map_err(install_error)?;

    // Record the chosen scope so the plugin lands enabled for it right
    // away (master_enabled defaults true). A persist hiccup is non-fatal —
    // the plugin is already on disk — so we log and still report success.
    let scope_id = b.scope.scope_id.as_deref().filter(|s| !s.is_empty());
    if let Err(e) = state::upsert_scope(&result.install_id, &b.scope.scope_type, scope_id, true) {
        tracing::warn!(
            target: "plugins",
            "install scope persist failed for {}: {e}",
            result.install_id
        );
    }
    // Record where it came from so the Installed tab can route back to the
    // plugin's marketplace detail (and a future update can re-fetch it).
    if let Err(e) = state::set_origin(&result.install_id, &b.source_id, b.plugin_path.trim()) {
        tracing::warn!(
            target: "plugins",
            "install origin persist failed for {}: {e}",
            result.install_id
        );
    }

    let version = result
        .manifest
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(Json(json!({
        "install_id": result.install_id,
        "plugin_name": result.install_id,
        "version": version,
        "install_path": result.install_path,
        "backup": result.backup,
    })))
}
async fn uninstall(Path(id): Path<String>) -> Json<Value> {
    match crate::services::extensions::plugins::installer::uninstall(&id) {
        Ok(backup) => Json(json!({ "ok": true, "backup": backup })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}
/// Resolve the recorded marketplace source for an installed plugin.
/// Errors if the install dir is missing/escaping or the plugin has no
/// recorded provenance (e.g. a pre-provenance install) — there's no
/// `source_id` to look up a clone URL for, so an update is impossible.
fn update_source_for(id: &str) -> Result<(String, String), ApiError> {
    let _dir = install_dir(id)?; // path-escape + existence guard
    let ps = crate::services::extensions::plugins::state::get(id);
    let source_id = ps.source_id.ok_or_else(|| {
        ApiError::BadRequest(format!(
            "{id}: no plugin source recorded — reinstall to enable updates"
        ))
    })?;
    Ok((source_id, ps.plugin_path.unwrap_or_default()))
}

async fn update(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let approval = update_approval(&body)?;
    // Resolve the install's recorded provenance, then re-resolve the source
    // row to its clone URL — scoped to the caller, the same lookup `install`
    // uses. update_from_git then re-clones + re-materializes in place.
    let (source_id, plugin_path) = update_source_for(&id)?;
    let row: Option<(String,)> =
        sqlx::query_as("SELECT repo_url FROM marketplace_sources WHERE id = ? AND user_id = ?")
            .bind(&source_id)
            .bind(&user.id)
            .fetch_optional(&st.auth.pool)
            .await?;
    let Some((repo_url,)) = row else {
        return Err(ApiError::NotFound(format!("source {source_id} not found")));
    };
    let remote = crate::services::extensions::plugins::marketplace_fetch::remote_for(
        &source_id,
        &repo_url,
        &plugin_path,
    )
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let (clone_url, clone_path, pin) = match &remote {
        Some(r) => (r.repo.as_str(), r.path.as_str(), r.sha.as_deref()),
        None => (repo_url.as_str(), plugin_path.as_str(), None),
    };
    let result = crate::services::extensions::plugins::installer::update_from_git_pinned(
        &id, clone_url, clone_path, pin, &approval,
    )
    .await
    .map_err(install_error)?;
    let version = result
        .manifest
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(Json(json!({
        "ok": true,
        "plugin_name": result.install_id,
        "version": version,
        "backup": result.backup,
    })))
}
#[derive(Deserialize)]
struct PatchInstallBody {
    auto_update: Option<bool>,
}

async fn patch_install(Path(id): Path<String>, Json(b): Json<PatchInstallBody>) -> Json<Value> {
    if let Some(v) = b.auto_update {
        if let Err(e) = crate::services::extensions::plugins::state::set_auto_update(&id, v) {
            return Json(json!({ "ok": false, "error": e.to_string() }));
        }
    }
    Json(json!({ "ok": true }))
}
#[derive(Deserialize)]
struct EnabledBody {
    enabled: bool,
}

async fn set_enabled(Path(install_id): Path<String>, Json(b): Json<EnabledBody>) -> Json<Value> {
    match crate::services::extensions::plugins::installer::set_enabled(&install_id, b.enabled) {
        Ok(backup) => Json(json!({ "ok": true, "enabled": b.enabled, "backup": backup })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct ScopeBody {
    scope_type: String,
    #[serde(default)]
    scope_id: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
}
fn default_true() -> bool {
    true
}

async fn set_scope(Path(install_id): Path<String>, Json(b): Json<ScopeBody>) -> Json<Value> {
    let res = if b.enabled {
        crate::services::extensions::plugins::state::upsert_scope(
            &install_id,
            &b.scope_type,
            b.scope_id.as_deref(),
            true,
        )
    } else {
        crate::services::extensions::plugins::state::remove_scope(
            &install_id,
            &b.scope_type,
            b.scope_id.as_deref(),
        )
    };
    match res {
        Ok(_) => Json(json!({
            "ok": true,
            "scope_type": b.scope_type,
            "scope_id": b.scope_id,
            "enabled": b.enabled,
        })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct SecretsBody {
    #[serde(default)]
    secrets: std::collections::BTreeMap<String, String>,
}

/// Resolve an install dir from an id, rejecting path-escape attempts and
/// missing installs. Returns the plugin dir under `<home>/plugins/<id>`.
fn install_dir(id: &str) -> Result<std::path::PathBuf, ApiError> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(ApiError::BadRequest(format!("invalid plugin id {id:?}")));
    }
    let dir = fleetify_core::fleetify_home().join("plugins").join(id);
    if !dir.is_dir() {
        return Err(ApiError::NotFound(format!("plugin {id} not installed")));
    }
    Ok(dir)
}

/// Declared secrets enriched with set-status (NO values). Source of truth
/// for the editor.
fn secret_status_list(id: &str) -> Result<Value, ApiError> {
    use crate::services::extensions::plugins::{manifest, plugin_secrets};
    let dir = install_dir(id)?;
    let m = manifest::parse_installed(&dir).map_err(|e| ApiError::Internal(e.to_string()))?;
    let keys: Vec<String> = m.requires_secrets.iter().map(|s| s.key.clone()).collect();
    let home = fleetify_core::fleetify_home();
    let set: std::collections::BTreeMap<String, bool> = plugin_secrets::status(&home, id, &keys)
        .into_iter()
        .collect();
    let items: Vec<Value> = m
        .requires_secrets
        .iter()
        .map(|s| {
            json!({
                "key": s.key,
                "label": s.label,
                "url": s.url,
                "set": set.get(&s.key).copied().unwrap_or(false),
            })
        })
        .collect();
    Ok(json!({ "secrets": items }))
}

async fn secrets_get(Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    Ok(Json(secret_status_list(&id)?))
}

async fn secrets_put(
    Path(id): Path<String>,
    Json(b): Json<SecretsBody>,
) -> Result<Json<Value>, ApiError> {
    install_dir(&id)?;
    // Store the secrets and re-apply them to the plugin's own MCP servers so
    // they pick up the new values on next spawn.
    crate::services::extensions::plugins::installer::set_secrets(&id, &b.secrets)
        .map_err(ApiError::Internal)?;
    Ok(Json(secret_status_list(&id)?))
}

#[cfg(test)]
mod tests;
