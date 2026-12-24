//! The shell-only routes: the HTTP accounts list, the provider and routing
//! reloads, the router test, the registered routers and the provider health
//! warm-up.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{check_internal_secret, json_body};
use crate::routers::{ApiError, AppState};

/// Query for `GET /api/internal/accounts/http`: the signed-in user's OIDC
/// `sub`, which the shell knows.
#[derive(Deserialize)]
pub(super) struct HttpAccountsQuery {
    #[serde(default)]
    sub: String,
}

/// Loopback-only: list the signed-in user's HTTP provider accounts (the ones
/// whose API key lives in the OS keychain), and the unclaimed ones every user
/// sees (`accounts::list`). The Tauri shell calls this during
/// `reload_backend` to learn which `(provider_id, account_id)` keychain
/// entries to read and push back as labeled keys. Returns metadata only — no
/// secrets (the shell already holds the keychain). No `sub`, or one no user
/// here has, lists nothing: another user's accounts never go into the key
/// cache.
pub(super) async fn http_accounts(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HttpAccountsQuery>,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    let sub = q.sub.trim();
    let user_id: Option<String> = if sub.is_empty() {
        None
    } else {
        sqlx::query_scalar("SELECT id FROM users WHERE external_sub = ?")
            .bind(sub)
            .fetch_optional(&st.auth.pool)
            .await?
    };
    let Some(user_id) = user_id else {
        return Ok(Json(json!({ "accounts": [] })));
    };
    let rows = sqlx::query_as::<_, crate::models::account::Account>(
        "SELECT * FROM accounts WHERE kind = 'http' AND (user_id = ? OR user_id IS NULL)",
    )
    .bind(&user_id)
    .fetch_all(&st.auth.pool)
    .await?;
    // The default ("main") account lives in the per-provider override table, not
    // the account row's is_default column — read it so labeled-key resolution
    // honours the user's main pick.
    let mut accounts: Vec<Value> = Vec::with_capacity(rows.len());
    for a in rows {
        let default_id: Option<String> = sqlx::query_scalar(
            "SELECT account_id FROM provider_default_account \
             WHERE provider_id = ? AND user_id = ? LIMIT 1",
        )
        .bind(&a.provider_id)
        .bind(&user_id)
        .fetch_optional(&st.auth.pool)
        .await
        .ok()
        .flatten();
        accounts.push(json!({
            "provider_id": a.provider_id,
            "account_id": a.id,
            "is_default": default_id.as_deref() == Some(a.id.as_str()),
        }));
    }
    Ok(Json(json!({ "accounts": accounts })))
}

/// Hot-reload hook for provider state. The Tauri shell walks the OS
/// keychain after every `providers_*` mutation, builds a `{provider_id:
/// api_key}` map, and POSTs it here so the in-process bridge dispatch
/// can read fresh credentials on the very next chat turn. Empty body
/// (or no `keys` field) is accepted as a no-op ping — keeps the wire
/// format flexible for future fields.
pub(super) async fn providers_reload(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    // An empty body is a ping.
    let body: Option<Value> = if body.is_empty() {
        None
    } else {
        Some(json_body(&body)?)
    };
    if let Some(v) = body {
        if let Some(obj) = v.get("keys").and_then(|k| k.as_object()) {
            let map: std::collections::HashMap<String, String> = obj
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect();
            let count = map.len();
            crate::providers::keys::set_keys(map);
            tracing::info!(
                target: "fleet-backend",
                count = count,
                "providers reload: cache hydrated"
            );
        }
        // Multi-account labeled keys (one entry per (provider_id, account_id)).
        // Present-but-empty array ⇒ clear the account-key cache. Absent field
        // leaves it untouched, so legacy single-key reloads keep working.
        if let Some(arr) = v.get("account_keys") {
            let labeled: Vec<crate::providers::keys::LabeledKey> =
                serde_json::from_value(arr.clone()).unwrap_or_default();
            let count = labeled.len();
            crate::providers::keys::set_account_keys(labeled);
            tracing::info!(
                target: "fleet-backend",
                count = count,
                "providers reload: account-key cache hydrated"
            );
        }
        // Cloudflare Workers AI account id (non-secret) rides the same reload
        // as the keys. Present-but-null ⇒ clear (disconnected); an absent
        // field leaves the cached value untouched.
        if let Some(cf) = v.get("cloudflare_account_id") {
            crate::providers::keys::set_cloudflare_account_id(cf.as_str().map(String::from));
        }
        // The saved Ollama addresses (non-secret), under the same rule.
        if let Some(url) = v.get("ollama_base_url") {
            crate::providers::keys::set_ollama_base_url(url.as_str().map(String::from));
        }
        if let Some(url) = v.get("ollama_cloud_base_url") {
            crate::providers::keys::set_ollama_cloud_base_url(url.as_str().map(String::from));
        }
    }
    Ok(Json(
        json!({ "ok": true, "cached_keys": crate::providers::keys::len() }),
    ))
}

/// Live reload of the routing orchestrator from a fresh `RoutingSetup`
/// composed by the Tauri IPC layer (after the user connects / disconnects
/// / activates a router). Without this endpoint, the orchestrator would
/// only see new routers after a backend restart — the user's selection
/// in Settings → Routers would be a no-op until they relaunched the app.
pub(super) async fn routing_reload(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    let setup: crate::services::routing::setup::RoutingSetup = json_body(&body)?;

    st.routing.reload_from_setup(setup);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RoutingTestBody {
    id: String,
}

/// Whether the connected router `id` answers with the key it was set up
/// with: its own health check, which Settings → Routers runs once a router
/// is connected. Shell-only, as the reload is.
pub(super) async fn routing_test(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.shell_secret)?;
    let b: RoutingTestBody = json_body(&body)?;
    Ok(Json(match st.routing.test_router(&b.id).await {
        Ok(_) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }))
}

/// The decision routers and proxy gateways the orchestrator has registered,
/// with the active one of each, for Settings → Routers to list what the
/// running backend can route with rather than a list of its own. Shell-only,
/// as the reload is.
pub(super) async fn routing_registered(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::services::routing::orchestrator::RegisteredRouting>, ApiError> {
    check_internal_secret(&headers, &st.shell_secret)?;
    Ok(Json(st.routing.registered()))
}

pub(super) async fn providers_warm_health(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    crate::services::providers_health::warm_all(&st.http_health_cache).await;
    let cached = st.http_health_cache.get().await.unwrap_or_default();
    Ok(Json(json!({ "ok": true, "warmed": cached.len() })))
}
