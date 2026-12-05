//! Settings → Routers.

use tauri::Manager;

use crate::shell::{auth, config};

// ── Routers (Settings → Routers tile management) ───────────────────

#[derive(serde::Serialize)]
pub struct RouterTileMetadata {
    pub id: String,
    pub display_name: String,
    pub capabilities: Vec<&'static str>,
    /// Connection modes the router accepts. Empty = no credentials needed
    /// (`builtin`, `none-proxy`). `"managed"` = there's a default hosted
    /// endpoint and the user just provides an API key. `"self_hosted"` =
    /// the user must provide their own base URL alongside the key.
    pub modes: Vec<&'static str>,
    pub connected: bool,
    pub active_for_decision: bool,
    pub active_for_proxy: bool,
    /// User-supplied non-secret metadata (currently just `base_url` for
    /// self-hosted routers). Lets the renderer pre-populate the Edit form
    /// without round-tripping the IPC layer for each field.
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[tauri::command]
pub async fn routers_list_routers(app: tauri::AppHandle) -> serde_json::Value {
    let dir = match app.path().app_data_dir() {
        Ok(d) => d,
        Err(_) => {
            return serde_json::json!({ "ok": false, "error": "no app data dir", "tiles": [], "enabled": false })
        }
    };
    let cfg = config::load_config_from(&dir);
    let routing = config::routing_from(&cfg);

    // TODO(v1.1): replace this hardcoded list with a query against the
    // live `RoutingOrchestrator`'s `DecisionRouterRegistry::list()` and
    // `ProxyGatewayRegistry::list()`. The orchestrator owns the source
    // of truth for which routers are actually registered, but it lives
    // inside the embedded backend process and isn't directly reachable
    // from this Tauri IPC layer — fixing this requires a backend HTTP
    // endpoint (e.g. `GET /api/routing/registered`) and an internal
    // fetch from here. Day-1 simplification: keep the list in sync with
    // the four known routers + the direct gateway. See
    // `docs/superpowers/test-plans/2026-05-22-provider-router-e2e.md`
    // "Known Day-1 limitations" for the user-facing caveat.
    // (id, display_name, capabilities, modes)
    //   - capabilities: which dropdowns the router shows up in
    //   - modes: which credential flavors the router accepts. Drives the
    //     UI's "Managed / Self-hosted" radio in the Routers settings.
    type RouterCatalogEntry = (
        &'static str,
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    );
    let known: &[RouterCatalogEntry] = &[
        ("builtin", "Built-in (Fleetify)", &["decision"], &[]),
        ("notdiamond", "Not Diamond", &["decision"], &["managed"]),
        // Routers that route and run a call decide through a probe, and
        // take HTTP providers' calls as gateways.
        (
            "openrouter",
            "OpenRouter",
            &["decision", "proxy"],
            &["managed"],
        ),
        ("requesty", "Requesty", &["decision", "proxy"], &["managed"]),
        (
            "weave",
            "Weave Router",
            &["decision", "proxy"],
            &["managed", "self_hosted"],
        ),
        (
            "litellm",
            "LiteLLM",
            &["decision", "proxy"],
            &["self_hosted"],
        ),
        ("portkey", "Portkey", &["proxy"], &["managed"]),
        ("vercel", "Vercel AI Gateway", &["proxy"], &["managed"]),
        // Its gateway URL (account and gateway) is the base URL.
        (
            "cloudflare",
            "Cloudflare AI Gateway",
            &["proxy"],
            &["self_hosted"],
        ),
        ("none-proxy", "None / Direct", &["proxy"], &[]),
    ];

    let tiles: Vec<RouterTileMetadata> = known
        .iter()
        .map(|(id, name, caps, modes)| {
            let always_present = *id == "builtin" || *id == "none-proxy";
            let connected = always_present
                || routing
                    .connected_routers
                    .get(*id)
                    .map(|r| r.connected)
                    .unwrap_or(false);
            let metadata = routing
                .connected_routers
                .get(*id)
                .map(|r| r.metadata.clone())
                .unwrap_or(serde_json::Value::Null);
            RouterTileMetadata {
                id: (*id).to_string(),
                display_name: (*name).to_string(),
                capabilities: caps.to_vec(),
                modes: modes.to_vec(),
                connected,
                active_for_decision: routing.active_decision_router == *id,
                active_for_proxy: routing.active_proxy_gateway == *id,
                metadata,
            }
        })
        .collect();

    serde_json::json!({ "ok": true, "tiles": tiles, "enabled": routing.enabled })
}

#[tauri::command]
pub async fn routers_connect(
    app: tauri::AppHandle,
    id: String,
    secret: String,
    metadata: serde_json::Value,
) -> serde_json::Value {
    let Some(uid) = auth::get_user_id().await else {
        return serde_json::json!({ "ok": false, "code": "NO_USER", "error": "Fleetify sign-in required" });
    };
    if let Err(e) = crate::shell::routers_link::store_secret(&id, &uid, &secret) {
        return serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e });
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let saved = config::update_config(&dir, |cfg| {
            let mut routing = config::routing_from(cfg);
            routing.connected_routers.insert(
                id.clone(),
                config::ConnectedRouter {
                    connected: true,
                    metadata,
                },
            );
            config::routing_set(cfg, &routing);
        });
        if let Err(e) = saved {
            return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
        }
    }
    // Hot-reload the orchestrator so the new credentials are usable on the
    // very next chat / dispatch turn (vs. waiting until next app boot).
    crate::shell::routing_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn routers_disconnect(app: tauri::AppHandle, id: String) -> serde_json::Value {
    if let Some(uid) = auth::get_user_id().await {
        let _ = crate::shell::routers_link::delete_secret(&id, &uid);
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let _ = config::update_config(&dir, |cfg| {
            let mut routing = config::routing_from(cfg);
            routing.connected_routers.remove(&id);
            if routing.active_decision_router == id {
                routing.active_decision_router = "builtin".into();
            }
            if routing.active_proxy_gateway == id {
                routing.active_proxy_gateway = "none-proxy".into();
            }
            config::routing_set(cfg, &routing);
        });
    }
    crate::shell::routing_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn routers_set_active(
    app: tauri::AppHandle,
    category: String,
    id: String,
) -> serde_json::Value {
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    // Checked before anything is saved.
    let decision = match category.as_str() {
        "decision" => true,
        "proxy" => false,
        _ => return serde_json::json!({ "ok": false, "error": "invalid category" }),
    };
    let _ = config::update_config(&dir, |cfg| {
        let mut routing = config::routing_from(cfg);
        if decision {
            routing.active_decision_router = id;
        } else {
            routing.active_proxy_gateway = id;
        }
        config::routing_set(cfg, &routing);
    });
    crate::shell::routing_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn routers_set_master_toggle(app: tauri::AppHandle, enabled: bool) -> serde_json::Value {
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    let _ = config::update_config(&dir, |cfg| {
        let mut routing = config::routing_from(cfg);
        routing.enabled = enabled;
        config::routing_set(cfg, &routing);
    });
    crate::shell::routing_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

/// Returns a masked preview of the stored API key for a connected router
/// (e.g. `sk-…1234`). The full secret never crosses the IPC boundary —
/// only the first 3 and last 4 visible characters do. Lets the renderer
/// show the user "yes, you have a key on file" + an Edit link, without
/// surfacing the actual credential in renderer memory.
pub(super) fn mask_secret(s: &str) -> String {
    let total = s.chars().count();
    if total <= 8 {
        return "•".repeat(total.max(4));
    }
    let prefix: String = s.chars().take(3).collect();
    let suffix: String = {
        let v: Vec<char> = s.chars().collect();
        v.iter().rev().take(4).rev().collect::<String>()
    };
    format!("{prefix}•••{suffix}")
}

#[tauri::command]
pub async fn routers_get_key_preview(id: String) -> serde_json::Value {
    if id == "builtin" || id == "none-proxy" {
        return serde_json::json!({ "ok": true, "preview": null });
    }
    let Some(uid) = auth::get_user_id().await else {
        return serde_json::json!({ "ok": false, "code": "NO_USER" });
    };
    match crate::shell::routers_link::read_secret(&id, &uid) {
        Ok(Some(secret)) => {
            serde_json::json!({ "ok": true, "preview": mask_secret(&secret) })
        }
        Ok(None) => serde_json::json!({ "ok": true, "preview": null }),
        Err(e) => serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e }),
    }
}

#[tauri::command]
pub async fn routers_test_router(id: String) -> serde_json::Value {
    if id == "builtin" || id == "none-proxy" {
        return serde_json::json!({ "ok": true, "always_available": true });
    }
    let Some(uid) = auth::get_user_id().await else {
        return serde_json::json!({ "ok": false, "code": "NO_USER" });
    };
    match crate::shell::routers_link::read_secret(&id, &uid) {
        Ok(Some(_)) => {}
        Ok(None) => return serde_json::json!({ "ok": false, "code": "NO_SECRET" }),
        Err(e) => return serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e }),
    }
    // A stored key isn't a working one: the backend calls the router with
    // it (its health check), as connecting it set it up.
    match crate::shell::routing_setup::test_on_backend(&id).await {
        Ok(()) => serde_json::json!({ "ok": true, "has_secret": true }),
        Err(e) => serde_json::json!({ "ok": false, "code": "REFUSED", "error": e }),
    }
}
