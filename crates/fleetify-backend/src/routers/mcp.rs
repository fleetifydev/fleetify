//! `/api/mcp/*` — list/add/update/delete MCP servers backed by
//! services::mcp_registry, plus the probe + OAuth flow. Per-server status
//! is served from the boot-warmed `mcp_status` cache so the Settings page
//! and composer show real connection state on first open without firing a
//! probe fan-out on every mount.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::routers::AppState;
use crate::services::mcp;
use crate::services::mcp::prober::McpStatus;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/mcp/servers", get(list_servers).post(add_server))
        .route(
            "/mcp/servers/{name}",
            axum::routing::put(update_server).delete(delete_server),
        )
        .route("/mcp/servers/{name}/probe", post(probe_server))
        .route("/mcp/probe-all", post(probe_all))
        .route("/mcp/config-path", get(config_path))
        .route("/mcp/open-config", post(open_config))
        .route("/mcp/servers/{name}/auth/start", post(auth_start))
        .route("/mcp/auth/callback", get(auth_callback))
        .route("/mcp/servers/{name}/auth/signout", post(auth_signout))
        // Which GitHub sign-in the GitHub provider's servers use.
        .route("/mcp/github", get(github_get).put(github_put))
        // MCP bundles (.mcpb): inspect a file or a URL, then install.
        .route(
            "/mcp/mcpb/inspect",
            post(mcpb_inspect).layer(axum::extract::DefaultBodyLimit::max(
                mcp::mcpb::MAX_BUNDLE_BYTES,
            )),
        )
        .route("/mcp/mcpb/inspect-url", post(mcpb_inspect_url))
        .route("/mcp/mcpb/install", post(mcpb_install))
}

/// The "never probed" status object (grey "Unknown" in the UI), used when
/// the cache has no entry yet for a server (just added, or the boot warm
/// hasn't reached it).
fn unknown_status(name: &str) -> Value {
    json!({
        "name": name,
        "status": serde_json::to_value(McpStatus::Unknown).unwrap(),
        "tool_count": 0,
        "tools": [],
        "error": null,
        "auth_hint": null,
        "probed_at": null
    })
}

/// One `{ name, config, status, warning }` row. `status` comes from the
/// boot-warmed status cache so the renderer paints real state without
/// firing its own probe; absent entries fall back to "unknown". `warning`
/// says when a session type leaves the server out because of its name.
fn row(name: &str, config: &Value) -> Value {
    let status = mcp::status::cached(name)
        .map(|r| serde_json::to_value(r).unwrap_or_else(|_| unknown_status(name)))
        .unwrap_or_else(|| unknown_status(name));
    let warning = crate::services::mcp::spawn_config::name_warning(name);
    json!({ "name": name, "config": config, "status": status, "warning": warning })
}

fn list_rows() -> Vec<Value> {
    mcp::registry::list_all()
        .iter()
        .map(|(n, c)| row(n, c))
        .collect()
}

async fn list_servers(State(_): State<AppState>) -> Json<Value> {
    Json(Value::Array(list_rows()))
}

#[derive(Deserialize)]
struct AddBody {
    name: String,
    config: Value,
}

async fn add_server(Json(b): Json<AddBody>) -> impl IntoResponse {
    match mcp::registry::add(&b.name, b.config.clone()) {
        Ok(_) => {
            // The user's now, even under a name a plugin once added.
            if let Err(e) = crate::services::extensions::plugins::state::disown_mcp(&b.name) {
                tracing::warn!(server = %b.name, error = %e, "couldn't take the name off a plugin's record");
            }
            (StatusCode::CREATED, Json(row(&b.name, &b.config))).into_response()
        }
        Err(e) if e.contains("already exists") => {
            (StatusCode::CONFLICT, Json(json!({ "detail": e }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "detail": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct UpdateBody {
    config: Value,
}

async fn update_server(Path(name): Path<String>, Json(b): Json<UpdateBody>) -> impl IntoResponse {
    match mcp::registry::update(&name, b.config.clone()) {
        // Evict the cached status: the config just changed, so the old probe
        // result no longer describes it. The row falls back to "unknown"
        // until the next probe/warm — the honest "re-probe me" signal.
        Ok(_) => {
            mcp::status::forget(&name);
            Json(row(&name, &b.config)).into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "detail": e }))).into_response(),
    }
}

async fn delete_server(Path(name): Path<String>) -> impl IntoResponse {
    let entry = mcp::registry::get(&name);
    match mcp::registry::remove(&name) {
        Ok(_) => {
            // An MCP bundle's unpacked files go with its server.
            if let Some(entry) = entry {
                mcp::mcpb::remove_files(&entry);
            }
            mcp::status::forget(&name);
            // Its sign-in goes with it, so a later server of that name
            // doesn't inherit it; so does a provider's sign-in for a
            // service no server uses any more.
            crate::services::mcp::secrets::delete(&name);
            tokio::spawn(mcp::providers::release_unused());
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "detail": e }))).into_response(),
    }
}

async fn probe_server(Path(name): Path<String>) -> Json<Value> {
    let r = mcp::status::probe_and_cache(&name).await;
    Json(serde_json::to_value(r).unwrap_or(Value::Null))
}

async fn probe_all() -> Json<Value> {
    let names: Vec<String> = mcp::registry::list_all().into_keys().collect();
    let futs = names.into_iter().map(|n| async move {
        let r = mcp::status::probe_and_cache(&n).await;
        (n, serde_json::to_value(r).unwrap_or(Value::Null))
    });
    let results = futures_util::future::join_all(futs).await;
    let mut out = serde_json::Map::new();
    for (n, v) in results {
        out.insert(n, v);
    }
    Json(Value::Object(out))
}

async fn config_path() -> Json<Value> {
    Json(json!({ "path": mcp::registry::registry_path().to_string_lossy() }))
}

async fn open_config() -> Json<Value> {
    let p = mcp::registry::registry_path();
    match crate::open_external::open_path(&p) {
        Ok(_) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn auth_start(Path(name): Path<String>) -> Json<Value> {
    let Some(cfg) = mcp::registry::get(&name) else {
        return Json(json!({
            "ok": false,
            "error": format!("no MCP server named {name:?}")
        }));
    };
    // GitHub's servers use the app's own GitHub sign-in, which the
    // GitHub plugin's page connects.
    if mcp::github::names(&cfg) {
        return Json(json!({ "ok": false, "error": GITHUB_FROM_PLUGIN }));
    }
    // A server signed in through a built-in provider (Gmail, Asana, …)
    // connects through the provider's sign-in, for its own service.
    if mcp::providers::of(&cfg).is_some() {
        return Json(match mcp::providers::start_for(&cfg) {
            Ok(url) => json!({ "ok": true, "authorize_url": url }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        });
    }
    match crate::services::mcp::auth::start(&name, &cfg).await {
        Ok(url) => Json(json!({ "ok": true, "authorize_url": url })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

const GITHUB_FROM_PLUGIN: &str =
    "GitHub uses your GitHub sign-in: open the GitHub plugin in Plugins and choose Connect.";

async fn github_get() -> Json<Value> {
    Json(json!({ "method": mcp::github::method() }))
}

#[derive(Deserialize)]
struct GithubMethodBody {
    /// `oauth`, `cli`, or null when GitHub isn't connected.
    method: Option<String>,
}

/// The renderer tells which GitHub sign-in the user chose (it keeps the
/// choice); the shell then reads the tokens again, and GitHub's servers
/// are checked again.
async fn github_put(Json(b): Json<GithubMethodBody>) -> impl IntoResponse {
    if let Err(e) = mcp::github::set_method(b.method.as_deref()) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "detail": e }))).into_response();
    }
    mcp::github::renew(false).await;
    mcp::github::reprobe();
    Json(json!({ "ok": true })).into_response()
}

#[derive(serde::Deserialize)]
struct CallbackQ {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    /// Set instead of `code` when the user cancelled at the provider.
    #[serde(default)]
    error: Option<String>,
}

async fn auth_callback(axum::extract::Query(q): axum::extract::Query<CallbackQ>) -> Json<Value> {
    let code = q.code.unwrap_or_default();
    let state = q.state.unwrap_or_default();
    if let Some(error) = q.error.as_deref().filter(|e| !e.is_empty()) {
        if mcp::providers::forget(&state) {
            return Json(json!({
                "ok": false,
                "error": format!("The sign-in didn't finish ({error}). You can close this tab.")
            }));
        }
    }
    if code.is_empty() || state.is_empty() {
        return Json(json!({ "ok": false, "error": "code + state are required" }));
    }
    // A built-in provider's sign-in comes back here too.
    if let Some((provider, result)) = mcp::providers::callback(&code, &state).await {
        return Json(match result {
            Ok(service) => json!({
                "ok": true,
                "provider": provider,
                "service": service,
                "message": "Connected. You can close this tab and go back to Fleetify."
            }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        });
    }
    match crate::services::mcp::auth::callback(&code, &state).await {
        Ok(name) => Json(json!({ "ok": true, "server": name })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

/// The bundle file's bytes (the request body).
async fn mcpb_inspect(body: axum::body::Bytes) -> Json<Value> {
    match mcp::mcpb::inspect(body.to_vec()) {
        Ok(summary) => Json(json!({ "ok": true, "bundle": summary })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(serde::Deserialize)]
struct McpbUrlBody {
    url: String,
    #[serde(default)]
    sha256: Option<String>,
}

async fn mcpb_inspect_url(Json(b): Json<McpbUrlBody>) -> Json<Value> {
    match mcp::mcpb::inspect_url(&b.url, b.sha256.as_deref()).await {
        Ok(summary) => Json(json!({ "ok": true, "bundle": summary })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(serde::Deserialize)]
struct McpbInstallBody {
    id: String,
    #[serde(default)]
    user_config: serde_json::Map<String, Value>,
}

async fn mcpb_install(Json(b): Json<McpbInstallBody>) -> Json<Value> {
    match mcp::mcpb::install(&b.id, &b.user_config) {
        Ok(server) => {
            let name = server.clone();
            tokio::spawn(async move {
                mcp::status::probe_and_cache(&name).await;
            });
            Json(json!({ "ok": true, "server": server }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn auth_signout(Path(name): Path<String>) -> Json<Value> {
    if mcp::registry::get(&name).is_some_and(|c| mcp::github::names(&c)) {
        return json!({ "ok": false, "error": GITHUB_FROM_PLUGIN }).into();
    }
    if let Some(cfg) = mcp::registry::get(&name).filter(|c| mcp::providers::of(c).is_some()) {
        let was = mcp::providers::is_connected(&cfg);
        mcp::providers::disconnect_for(&cfg).await;
        return json!({ "ok": true, "was_authenticated": was }).into();
    }
    let was = crate::services::mcp::secrets::get(&name).is_some();
    crate::services::mcp::auth::signout(&name);
    json!({ "ok": true, "was_authenticated": was }).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::env::remove_var("FLEETIFY_HOME");
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());
        tmp
    }

    /// Regression: deleting a server left its stored sign-in behind, ready
    /// for whatever server took the name next.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn deleting_a_server_forgets_its_sign_in() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _home = temp_home();
        mcp::registry::add(
            "svc",
            json!({"type": "http", "url": "https://svc.example/mcp"}),
        )
        .unwrap();
        crate::services::mcp::secrets::set(
            "svc",
            &crate::services::mcp::secrets::McpSecret {
                access_token: Some("t".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let _ = delete_server(Path("svc".to_string())).await.into_response();
        assert!(crate::services::mcp::secrets::get("svc").is_none());
    }

    /// A server the user adds under a name a plugin once owned is the
    /// user's: the plugin's update, disable or uninstall leaves it alone.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_server_the_user_adds_is_never_a_plugins() {
        use crate::services::extensions::plugins::state;
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _home = temp_home();
        state::set_mcp_servers("plug", vec!["svc".into(), "other".into()]).unwrap();
        state::set_master_enabled("plug", false).unwrap();
        let resp = add_server(Json(AddBody {
            name: "svc".into(),
            config: json!({"type": "http", "url": "https://mine.example/mcp"}),
        }))
        .await
        .into_response();
        assert_eq!(resp.status(), StatusCode::CREATED);
        assert_eq!(
            state::get("plug").mcp_servers,
            Some(vec!["other".to_string()])
        );
        assert!(!state::disabled_mcp_names().contains("svc"));
    }

    /// A server whose name Codex's config can't carry shows a warning in
    /// the MCP list, so the user knows to rename it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_name_codex_cant_carry_shows_a_warning() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _home = temp_home();
        let _ = std::fs::create_dir_all(mcp::registry::fleetify_dir());
        std::fs::write(
            mcp::registry::registry_path(),
            r#"{"mcpServers": {"my.server": {"type": "stdio", "command": "x"},
                               "fine": {"type": "stdio", "command": "y"}}}"#,
        )
        .unwrap();
        let rows = list_rows();
        let warning = |name: &str| {
            rows.iter()
                .find(|r| r["name"] == name)
                .and_then(|r| r["warning"].as_str().map(str::to_string))
        };
        assert!(warning("my.server").unwrap().contains("add it again"));
        assert!(warning("fine").is_none());
    }
}
