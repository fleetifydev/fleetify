//! Settings → Models and Agents: provider keys, accounts, agent logins and
//! the connection test.

use std::path::PathBuf;

use tauri::Manager;

use std::collections::HashMap;

use super::routers::mask_secret;
use crate::shell::desktop_host::TauriHost;
use crate::shell::{auth, config, pty};

// ── Providers (Settings → Models + Agents tile management) ─────────────
//
// Schema mirrors the routers_* block above: list/setKey/deleteKey return
// `{ ok, ... }` envelopes; secrets cross IPC only on setKey + testConnection
// (which carries a *draft* key the user just typed — the saved key is read
// from the keychain server-side). list returns spec + per-tile state so the
// renderer can render the whole Settings page from a single round-trip.

#[derive(serde::Serialize)]
pub struct ProviderTilePayload {
    pub spec: &'static fleetify_backend::providers::ProviderSpec,
    pub connected: bool,
    pub has_key: bool,
    pub enabled_models: Vec<String>,
    /// True when this tile is the current Fleet default — chat
    /// composer's `openComposer` pre-seeds `tool` and `model_name`
    /// from the matching `defaultProvider` / `defaultModel` keys in
    /// `fleet.config.json`. The renderer surfaces a "DEFAULT" badge
    /// and the per-tile "Make default" action gates off this bit.
    pub is_default: bool,
    /// Native permission + effort capability for this provider/its models.
    /// Drives the composer's capability-aware pickers.
    pub capabilities: fleetify_backend::providers::capabilities::TileCapabilities,
}

#[tauri::command]
pub async fn providers_list_catalog(app: tauri::AppHandle) -> serde_json::Value {
    let dir = match app.path().app_data_dir() {
        Ok(d) => d,
        Err(_) => {
            return serde_json::json!({ "ok": false, "error": "no app data dir", "tiles": [] })
        }
    };
    let cfg = config::load_config_from(&dir);
    let providers_cfg = config::providers_from(&cfg);
    // `defaultProvider` lives at the top level of fleet.config.json
    // (alongside `defaultModel` / `theme` / `apiKeys`) — kept there
    // so the renderer's `app-store.openComposer` can keep reading
    // it without a struct migration. The catalog tile builder just
    // includes the boolean per row.
    let default_provider_id = cfg
        .get("defaultProvider")
        .and_then(|v| v.as_str())
        .map(String::from);

    // has_key lookup is best-effort: skip it when the user isn't signed in
    // so we don't surface a confusing NO_USER on every Settings render.
    // Renderer treats has_key as a hint, not the source of truth. The
    // keychain is asked once per provider per run (`has_secret`), not on
    // every call: every message send waits on this list (the pre-send
    // model check), and so do Settings and the composer's provider check.
    let uid = auth::get_user_id().await;

    let tiles: Vec<ProviderTilePayload> = fleetify_backend::providers::CATALOG
        .iter()
        .map(|spec| {
            let has_key = uid
                .as_deref()
                .is_some_and(|u| crate::shell::providers_link::has_secret(spec.id, u));
            // `tile.connected` is the master "enabled in Fleet" bit. The
            // user can toggle it independently via providers_set_enabled
            // — that writes an explicit override into `connected[id]`.
            // When no override exists we fall back to a sensible auto
            // default per provider kind: API → only enabled when a key
            // is saved; CLI / LocalHttp → enabled by default (their
            // install/auth state is surfaced by separate scans, not by
            // this bit). Disconnect / delete-key still flips the entry
            // to `false` so existing flows are unaffected.
            let auto_default = match spec.kind {
                fleetify_backend::providers::ProviderKind::Api => has_key,
                fleetify_backend::providers::ProviderKind::Cli
                | fleetify_backend::providers::ProviderKind::LocalHttp => true,
            };
            let connected = providers_cfg
                .connected
                .get(spec.id)
                .copied()
                .unwrap_or(auto_default);
            let enabled_models = providers_cfg
                .enabled_models
                .get(spec.id)
                .cloned()
                .unwrap_or_default();
            let is_default = default_provider_id.as_deref() == Some(spec.id);
            let capabilities = fleetify_backend::providers::capabilities::tile_capabilities(spec);
            ProviderTilePayload {
                spec,
                connected,
                has_key,
                enabled_models,
                is_default,
                capabilities,
            }
        })
        .collect();

    serde_json::json!({ "ok": true, "tiles": tiles })
}

#[tauri::command]
pub async fn providers_set_key(
    app: tauri::AppHandle,
    id: String,
    key: String,
) -> serde_json::Value {
    if fleetify_backend::providers::find_provider(&id).is_none() {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
    }
    let Some(uid) = auth::get_user_id().await else {
        return serde_json::json!({ "ok": false, "code": "NO_USER", "error": "Fleetify sign-in required" });
    };
    if let Err(e) = crate::shell::providers_link::store_secret(&id, &uid, &key) {
        return serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e });
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let saved = config::update_config(&dir, |cfg| {
            let mut providers = config::providers_from(cfg);
            providers.connected.insert(id.clone(), true);
            config::providers_set(cfg, &providers);
        });
        if let Err(e) = saved {
            return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
        }
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    fleetify_backend::services::telemetry::emitters::emit_provider_connected(&id).await;
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn providers_get_key_preview(id: String) -> serde_json::Value {
    // Validate the provider id. Local providers (ollama) may now carry an
    // optional key (e.g. an authenticated remote rig), so they fall through
    // to the normal masked-preview path — which still returns null when no
    // key is stored.
    if fleetify_backend::providers::find_provider(&id).is_none() {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER" });
    }
    let Some(uid) = auth::get_user_id().await else {
        return serde_json::json!({ "ok": false, "code": "NO_USER" });
    };
    match crate::shell::providers_link::read_secret(&id, &uid) {
        Ok(Some(secret)) => serde_json::json!({ "ok": true, "preview": mask_secret(&secret) }),
        Ok(None) => serde_json::json!({ "ok": true, "preview": null }),
        Err(e) => serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e }),
    }
}

#[tauri::command]
pub async fn providers_delete_key(app: tauri::AppHandle, id: String) -> serde_json::Value {
    if let Some(uid) = auth::get_user_id().await {
        let _ = crate::shell::providers_link::delete_secret(&id, &uid);
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let _ = config::update_config(&dir, |cfg| {
            let mut providers = config::providers_from(cfg);
            providers.connected.insert(id.clone(), false);
            config::providers_set(cfg, &providers);
        });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    fleetify_backend::services::telemetry::emitters::emit_provider_disconnected(&id).await;
    serde_json::json!({ "ok": true })
}

// ── Multi-account: per-account keychain keys (HTTP) + PTY login (CLI) ──────

/// Store an API key for a specific HTTP provider *account* (keychain account
/// field = the account id, vs. the OIDC sub used for the System key). Then
/// reloads the backend so the labeled key is live on the next chat turn.
#[tauri::command]
pub async fn providers_set_account_key(
    app: tauri::AppHandle,
    id: String,
    account_id: String,
    key: String,
) -> serde_json::Value {
    if fleetify_backend::providers::find_provider(&id).is_none() {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER" });
    }
    if let Err(e) = crate::shell::providers_link::store_secret(&id, &account_id, &key) {
        return serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

/// Read a masked preview of an HTTP account's stored key (or null when none).
#[tauri::command]
pub async fn providers_get_account_key_preview(
    id: String,
    account_id: String,
) -> serde_json::Value {
    match crate::shell::providers_link::read_secret(&id, &account_id) {
        Ok(Some(secret)) => serde_json::json!({ "ok": true, "preview": mask_secret(&secret) }),
        Ok(None) => serde_json::json!({ "ok": true, "preview": null }),
        Err(e) => serde_json::json!({ "ok": false, "code": "KEYCHAIN", "error": e }),
    }
}

/// Delete an HTTP account's keychain key (called after the account row is
/// removed via the REST `DELETE /accounts` endpoint), then reload.
#[tauri::command]
pub async fn providers_delete_account_key(
    app: tauri::AppHandle,
    id: String,
    account_id: String,
) -> serde_json::Value {
    let _ = crate::shell::providers_link::delete_secret(&id, &account_id);
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

/// Agent `id`'s login spec and resolved binary (the bridge's own resolver,
/// so login, detection and spawn agree, off-PATH installs of agy, grok,
/// hermes and copilot included). Errors are IPC replies.
fn agent_login_target(
    id: &str,
) -> Result<(fleetify_backend::providers::cli_auth::LoginSpec, String), serde_json::Value> {
    use fleetify_backend::providers::cli_auth;
    let Some(spec) = fleetify_backend::providers::find_agent(id) else {
        return Err(
            serde_json::json!({ "ok": false, "code": "NOT_CLI_AGENT", "error": format!("{id} is not a CLI agent") }),
        );
    };
    let Some(login) = cli_auth::login_spec(id) else {
        return Err(serde_json::json!({
            "ok": false,
            "code": "NO_LOGIN",
            "error": format!("{} doesn't need a sign-in", spec.display_name),
        }));
    };
    let program = cli_auth::resolve_bin(spec.id, spec.bin)
        .or_else(|| login.argv.first().map(|b| b.to_string()))
        .unwrap_or_else(|| spec.bin.to_string());
    Ok((login, program))
}

/// The cwd and env for running agent `id`'s login for `account_id`: the
/// account's own dir (created if missing) and the env that points the agent
/// there, or the real HOME with the inherited env for the System account.
/// See `services::accounts::login_target`.
fn account_login_env(
    id: &str,
    account_id: Option<&str>,
) -> Result<(PathBuf, Option<HashMap<String, String>>), serde_json::Value> {
    match fleetify_backend::services::accounts::login_target(id, account_id) {
        None => Ok((fleetify_core::user_home(), None)),
        Some((home, env)) => {
            if let Err(e) = std::fs::create_dir_all(&home) {
                return Err(
                    serde_json::json!({ "ok": false, "code": "MKDIR", "error": e.to_string() }),
                );
            }
            Ok((home, Some(env.into_iter().collect())))
        }
    }
}

/// When a System-account login Fleetify runs exits cleanly, forget the
/// agent's earlier "sign in first" (`cli_auth::note_signed_in`), so the check
/// that follows trusts the new login even where it only rewrote a keychain
/// item (the Antigravity CLI). The PTY's exit watch polls
/// after a delay, so listening right after the spawn can't miss the exit.
fn forget_refusal_on_clean_exit(app: &tauri::AppHandle, provider: &str, pty_id: &str) {
    use tauri::Listener;
    let provider = provider.to_string();
    app.once(format!("pty:exit:{pty_id}"), move |event| {
        if login_exit_was_clean(event.payload()) {
            fleetify_backend::providers::cli_auth::note_signed_in(&provider);
        }
    });
}

/// A `pty:exit` payload for a process that exited with code 0.
fn login_exit_was_clean(payload: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|v| v.get("exitCode").and_then(serde_json::Value::as_i64))
        == Some(0)
}

/// Start a CLI agent's own sign-in out of sight, for the provider cards in
/// Settings and onboarding and the in-chat sign-in card. `account_id` picks
/// the account (`None` / `"system"` = the real HOME, where chat sessions
/// read the login; a saved account signs in its own dir).
///
/// Nothing is shown as a terminal: the renderer polls the output
/// (`pty_buffer`) for the sign-in URL, a device code or a prompt for a
/// pasted code, answers through [`agent_login_submit`], and stops the
/// process once the agent reports signed in. Most logins run piped (clean
/// output, no TTY needed); agy prints its prompt only to a terminal, so it
/// gets a hidden pseudo-terminal, wide enough that its long sign-in URL
/// isn't wrapped. Returns a `pty_id`; `pty:exit:<id>` fires when it ends.
#[tauri::command]
pub async fn agent_login_default(
    app: tauri::AppHandle,
    id: String,
    account_id: Option<String>,
) -> serde_json::Value {
    use fleetify_backend::providers::cli_auth::LoginKind;
    let (login, program) = match agent_login_target(&id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    if login.kind != LoginKind::Browser {
        return serde_json::json!({
            "ok": false,
            "code": "NOT_A_LOGIN_COMMAND",
            "error": "this agent signs in with a key, not a login command",
        });
    }
    let (cwd, env) = match account_login_env(&id, account_id.as_deref()) {
        Ok(t) => t,
        Err(e) => return e,
    };
    // The System account's login runs without an env override.
    let system = env.is_none();
    let args: Vec<String> = login.argv[1..].iter().map(|a| a.to_string()).collect();
    let cwd = Some(cwd.to_string_lossy().into_owned());
    let spawned = if login.tty {
        pty::spawn_argv(
            TauriHost::events(app.clone()),
            program,
            args,
            cwd,
            env,
            Some(1000),
            Some(40),
        )
    } else {
        pty::spawn_piped(TauriHost::events(app.clone()), program, args, cwd, env)
    };
    match spawned {
        Ok(pty_id) => {
            if system {
                forget_refusal_on_clean_exit(&app, &id, &pty_id);
            }
            serde_json::json!({ "ok": true, "pty_id": pty_id })
        }
        Err(e) => serde_json::json!({ "ok": false, "code": "SPAWN", "error": e }),
    }
}

/// Answer a running sign-in's prompt with a line of text (a code pasted
/// back from the browser), ended the way that process reads a line: Enter
/// (`\r`) for a pseudo-terminal, a newline for a pipe.
#[tauri::command]
pub async fn agent_login_submit(pty_id: String, text: String) -> serde_json::Value {
    match pty::submit_line(&pty_id, text.trim()) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    }
}

/// Sign Hermes in with a provider key: `hermes auth add <provider>
/// --api-key <key>` (its documented non-interactive form), for `account_id`.
/// Only the providers in `cli_auth::HERMES_KEY_PROVIDERS` are accepted. The
/// key is never logged; Hermes' own error text comes back on failure.
#[tauri::command]
pub async fn agent_add_provider_key(
    id: String,
    provider: String,
    key: String,
    account_id: Option<String>,
) -> serde_json::Value {
    use fleetify_backend::providers::cli_auth::{self, LoginKind};
    let (login, program) = match agent_login_target(&id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    if login.kind != LoginKind::ProviderKey {
        return serde_json::json!({ "ok": false, "code": "NO_PROVIDER_KEYS", "error": "this agent doesn't take provider keys" });
    }
    let Some(args) = cli_auth::hermes_key_argv(&provider, &key) else {
        return serde_json::json!({ "ok": false, "code": "BAD_PROVIDER", "error": "pick a provider and paste its key" });
    };
    let (cwd, env) = match account_login_env(&id, account_id.as_deref()) {
        Ok(t) => t,
        Err(e) => return e,
    };
    // The System account's key goes in without an env override.
    let system = env.is_none();
    let mut cmd = fleetify_core::process::tokio_command(&program);
    cmd.args(&args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(env) = env {
        cmd.envs(env);
    }
    match tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            // A key Hermes took: forget an earlier "no provider configured".
            if system {
                cli_auth::note_signed_in(&id);
            }
            serde_json::json!({ "ok": true })
        }
        Ok(Ok(out)) => {
            let text = String::from_utf8_lossy(&out.stderr);
            let text = if text.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).into_owned()
            } else {
                text.into_owned()
            };
            let last = text
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Hermes didn't accept the key.");
            serde_json::json!({ "ok": false, "code": "REJECTED", "error": last.trim() })
        }
        Ok(Err(e)) => serde_json::json!({ "ok": false, "code": "SPAWN", "error": e.to_string() }),
        Err(_) => {
            serde_json::json!({ "ok": false, "code": "TIMEOUT", "error": "Hermes didn't answer within 60 s" })
        }
    }
}

/// Flip a provider's "enabled in Fleet" bit independently of the
/// keychain entry. Writes an explicit override to
/// `ProvidersConfig.connected[id]` so the user can hide a provider
/// from the chat composer's picker without deleting the saved key
/// (or surface a CLI agent that's installed but they hadn't yet
/// opted in). Emits a connect/disconnect telemetry event so the
/// boot warm-up and Settings → Models pill cache stay in sync.
#[tauri::command]
pub async fn providers_set_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> serde_json::Value {
    if fleetify_backend::providers::find_provider(&id).is_none() {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let saved = config::update_config(&dir, |cfg| {
            let mut providers = config::providers_from(cfg);
            providers.connected.insert(id.clone(), enabled);
            config::providers_set(cfg, &providers);
        });
        if let Err(e) = saved {
            return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
        }
    } else {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": "no app data dir" });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    if enabled {
        fleetify_backend::services::telemetry::emitters::emit_provider_connected(&id).await;
    } else {
        fleetify_backend::services::telemetry::emitters::emit_provider_disconnected(&id).await;
    }
    serde_json::json!({ "ok": true })
}

/// Bulk-write provider enabled state in a single config save + one
/// backend reload. Onboarding calls this once after the user confirms
/// their selection so we don't fan out one `providers_set_enabled` per
/// provider (each of which reloads the backend). `connected` is a full
/// id→bool map applied verbatim onto `ProvidersConfig.connected`.
/// `enabled_agents`, when `Some`, REPLACES the CLI-agent shortlist
/// (Settings → Agents' "Active" section + the New Agent dialog) so the
/// Agents page agrees with the toggles. We validate every id up front
/// and reject the whole batch on the first unknown one, so a typo never
/// writes a half-applied map.
#[tauri::command]
pub async fn providers_set_connected_bulk(
    app: tauri::AppHandle,
    connected: std::collections::HashMap<String, bool>,
    enabled_agents: Option<Vec<String>>,
) -> serde_json::Value {
    for id in connected.keys() {
        if fleetify_backend::providers::find_provider(id).is_none() {
            return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
        }
    }
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": "no app data dir" });
    };
    let saved = config::update_config(&dir, |cfg| {
        let mut providers = config::providers_from(cfg);
        for (id, on) in &connected {
            providers.connected.insert(id.clone(), *on);
        }
        if let Some(agents) = enabled_agents {
            providers.enabled_agents = agents;
        }
        config::providers_set(cfg, &providers);
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

/// Pick the Fleet default provider. Writes both the top-level
/// `defaultProvider` (provider id) AND `defaultModel` (best model
/// from the catalog) into `fleet.config.json` — the renderer's
/// `app-store.openComposer` reads both when seeding a new chat, so
/// keeping the model paired with the provider here prevents the
/// classic mismatch (pick Codex, composer still uses
/// `claude-sonnet-4-6`). For CLI agents the catalog ships an empty
/// `default_models` (models live inside each binary), so we only
/// write the provider id and let the composer's CLI baseline fill
/// in the model name.
#[tauri::command]
pub async fn providers_set_default(
    app: tauri::AppHandle,
    id: String,
    model: Option<String>,
) -> serde_json::Value {
    let Some(spec) = fleetify_backend::providers::find_provider(&id) else {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
    };
    // An explicit model from the caller (onboarding's model step) wins.
    // Falling back to the catalog's first model keeps every existing
    // caller — Settings → Models / Agents "Make default" — unchanged
    // (they pass no model; CLI agents ship an empty default_models → None).
    let default_model: Option<String> = model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .or_else(|| spec.default_models.first().map(|m| m.id.to_string()));

    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": "no app data dir" });
    };
    let saved = config::update_config(&dir, |cfg| match cfg {
        serde_json::Value::Object(map) => {
            map.insert(
                "defaultProvider".into(),
                serde_json::Value::String(id.clone()),
            );
            if let Some(model) = default_model.clone() {
                map.insert("defaultModel".into(), serde_json::Value::String(model));
            }
        }
        _ => {
            *cfg = serde_json::json!({
                "defaultProvider": id.clone(),
                "defaultModel": default_model.clone(),
            });
        }
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    // No backend reload needed — `defaultProvider` is consumed
    // renderer-side only (the embedded backend dispatches by
    // `session.tool`, which is seeded from this default at session
    // create time).
    serde_json::json!({ "ok": true, "default_model": default_model })
}

/// Probe the provider's `/models` endpoint with the supplied draft key.
/// Returns `{ok, latency_ms, model_count?}` on success or
/// `{ok: false, code: "AUTH|NETWORK|TIMEOUT|NOT_FOUND", error}` on
/// failure. The draft key is consumed in-process only and never persisted
/// — the renderer is responsible for calling `providers_set_key`
/// separately when the user clicks Save.
///
/// The check is `GET <base>/models` only: providers that don't expose a
/// models endpoint (Perplexity) report NOT_FOUND, and the user can still
/// Save without testing.
#[tauri::command]
pub async fn providers_test_connection(
    app: tauri::AppHandle,
    id: String,
    key: String,
) -> serde_json::Value {
    let Some(spec) = fleetify_backend::providers::find_provider(&id) else {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
    };
    if matches!(
        spec.kind,
        fleetify_backend::providers::ProviderKind::LocalHttp
    ) {
        return serde_json::json!({ "ok": false, "code": "USE_PROBE", "error": "Use providers_ollama_probe for local providers" });
    }

    // Empty key means "use the saved keychain key" — lets the renderer
    // launch-time health scan validate every saved-key tile without
    // needing the user's plaintext key in JS memory.
    let effective_key = if key.is_empty() {
        match auth::get_user_id().await {
            Some(uid) => match crate::shell::providers_link::read_secret(&id, &uid) {
                Ok(Some(secret)) => secret,
                Ok(None) => {
                    return serde_json::json!({ "ok": false, "code": "AUTH", "error": "no saved key for this provider" })
                }
                Err(e) => return serde_json::json!({ "ok": false, "code": "AUTH", "error": e }),
            },
            None => {
                return serde_json::json!({ "ok": false, "code": "AUTH", "error": "Fleetify sign-in required" })
            }
        }
    } else {
        key
    };

    let client = match fleetify_core::tls::http_client_builder()
        .timeout(std::time::Duration::from_secs(4))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return serde_json::json!({ "ok": false, "code": "NETWORK", "error": e.to_string() })
        }
    };
    // Workers AI has no OpenAI-compat `/models` and an account-templated base
    // URL; probe the account-independent token-verify endpoint instead so the
    // Test/health path doesn't fire an authenticated request at a malformed
    // URL (mirrors providers_health::probe_one).
    let url = if id == "cloudflare-workers-ai" {
        "https://api.cloudflare.com/client/v4/user/tokens/verify".to_string()
    } else if id == "ollama-cloud" {
        // Ollama's catalog lives at `/api/tags`, not OpenAI's `/models`
        // (`https://ollama.com/models` is the HTML site, not an API).
        // NOTE: ollama.com /api/tags is unauthenticated (lists cloud models
        // without a key), so this validates reachability, not the key. A wrong
        // key may still 200. Authenticated key-check (minimal /api/chat) is
        // gated on Task 16 E2E.
        //
        // Honor the configurable `providers.ollama_cloud_base_url` override the
        // same way dispatch + discovery do. Falls back to the catalog default
        // (`spec.default_base_url` == `https://ollama.com`) when unset, so this
        // is a no-op for users who never set one.
        let base = app
            .path()
            .app_data_dir()
            .ok()
            .map(|dir| config::providers_from(&config::load_config_from(&dir)))
            .and_then(|p| p.ollama_cloud_base_url)
            .unwrap_or_else(|| spec.default_base_url.to_string());
        format!("{}/api/tags", base.trim_end_matches('/'))
    } else {
        format!("{}/models", spec.default_base_url.trim_end_matches('/'))
    };
    let started = std::time::Instant::now();
    let result = client
        .get(&url)
        .header("Authorization", format!("Bearer {effective_key}"))
        .send()
        .await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let outcome = match result {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                let model_count = resp.json::<serde_json::Value>().await.ok().and_then(|v| {
                    v.get("data")
                        .and_then(|d| d.as_array())
                        .map(|a| a.len())
                        // Ollama's /api/tags returns `{models:[...]}` (cloud catalog).
                        .or_else(|| v.get("models").and_then(|m| m.as_array()).map(|a| a.len()))
                        // Some providers (e.g. Ollama-compat shims) return the bare array.
                        .or_else(|| v.as_array().map(|a| a.len()))
                });
                serde_json::json!({ "ok": true, "latency_ms": elapsed_ms, "model_count": model_count })
            } else if status.as_u16() == 401 || status.as_u16() == 403 {
                serde_json::json!({ "ok": false, "code": "AUTH", "error": format!("HTTP {status}"), "latency_ms": elapsed_ms })
            } else if status.as_u16() == 404 {
                serde_json::json!({ "ok": false, "code": "NOT_FOUND", "error": format!("HTTP {status} at {url}"), "latency_ms": elapsed_ms })
            } else if status.as_u16() == 400 {
                // Gemini's OpenAI-compat /models rejects bad keys with
                // HTTP 400 + an API_KEY_INVALID error envelope instead
                // of 401/403. Inspect the body before falling back to
                // the generic NETWORK bucket so the onboarding pill
                // actually flags the key as rejected.
                let body = resp.text().await.unwrap_or_default();
                if fleetify_backend::services::providers_health::is_key_rejection_body(&body) {
                    serde_json::json!({ "ok": false, "code": "AUTH", "error": "API key rejected by the provider", "latency_ms": elapsed_ms })
                } else {
                    serde_json::json!({ "ok": false, "code": "NETWORK", "error": format!("HTTP {status}"), "latency_ms": elapsed_ms })
                }
            } else {
                serde_json::json!({ "ok": false, "code": "NETWORK", "error": format!("HTTP {status}"), "latency_ms": elapsed_ms })
            }
        }
        Err(e) if e.is_timeout() => {
            serde_json::json!({ "ok": false, "code": "TIMEOUT", "error": e.to_string() })
        }
        Err(e) => {
            serde_json::json!({ "ok": false, "code": "NETWORK", "error": e.to_string() })
        }
    };
    let ok = outcome.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
    let code = outcome.get("code").and_then(|c| c.as_str());
    fleetify_backend::services::telemetry::emitters::emit_provider_test_connection(
        &id,
        ok,
        code,
        Some(elapsed_ms),
    )
    .await;
    outcome
}

#[tauri::command]
pub async fn providers_set_enabled_models(
    app: tauri::AppHandle,
    id: String,
    models: Vec<String>,
) -> serde_json::Value {
    if fleetify_backend::providers::find_provider(&id).is_none() {
        return serde_json::json!({ "ok": false, "code": "UNKNOWN_PROVIDER", "error": format!("unknown provider {id}") });
    }
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    let saved = config::update_config(&dir, |cfg| {
        let mut providers = config::providers_from(cfg);
        providers.enabled_models.insert(id, models);
        config::providers_set(cfg, &providers);
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    // Picker reads renderer-side state via the Zustand store, which the
    // setEnabledModels mutator updates locally — no backend reload needed.
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn providers_set_cloudflare_account_id(
    app: tauri::AppHandle,
    account_id: String,
) -> serde_json::Value {
    let Ok(dir) = app.path().app_data_dir() else {
        return serde_json::json!({ "ok": false, "error": "no app data dir" });
    };
    let trimmed = account_id.trim().to_string();
    let account_id = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    };
    let saved = config::update_config(&dir, |cfg| {
        let mut providers = config::providers_from(cfg);
        providers.cloudflare_account_id = account_id;
        config::providers_set(cfg, &providers);
    });
    if let Err(e) = saved {
        return serde_json::json!({ "ok": false, "code": "CONFIG", "error": e.to_string() });
    }
    crate::shell::providers_setup::reload_backend(&app).await;
    serde_json::json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_zero_exit_counts_as_a_finished_login() {
        assert!(login_exit_was_clean(r#"{"id":"p1","exitCode":0}"#));
        assert!(!login_exit_was_clean(r#"{"id":"p1","exitCode":1}"#));
        // Killed (the user cancelled it): there's no exit code.
        assert!(!login_exit_was_clean(r#"{"id":"p1","exitCode":null}"#));
        assert!(!login_exit_was_clean("not json"));
    }
}
