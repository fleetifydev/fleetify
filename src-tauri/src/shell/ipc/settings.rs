//! The renderer's settings (`fleet.config.json`), what it picked for the native
//! app that takes this one's place, and the telemetry switches.

use std::collections::BTreeMap;
use std::path::PathBuf;

use fleetify_host::old_settings;
use tauri::Manager;

use crate::shell::{config, telemetry};

// ── window.electronAPI.{getConfig,setConfig} ──────────────────────
// Persisted as JSON under Tauri's per-app data dir.

#[tauri::command]
pub async fn config_get(app: tauri::AppHandle) -> serde_json::Value {
    match app.path().app_data_dir() {
        Ok(dir) => config::load_config_from(&dir),
        Err(_) => serde_json::json!({}),
    }
}

/// Replaces `fleet.config.json` with `config`, except the `telemetry`
/// section: that keeps what the file holds, since only the privacy switches
/// save it (`config::replace_config_keeping_telemetry`). A failed save
/// answers `{ ok: false, error }`.
#[tauri::command]
pub async fn config_set(app: tauri::AppHandle, config: serde_json::Value) -> serde_json::Value {
    let saved = match app.path().app_data_dir() {
        Ok(dir) => config::replace_config_keeping_telemetry(&dir, config)
            .map_err(|e| format!("Couldn't save Fleetify's settings: {e}")),
        Err(e) => Err(format!("Couldn't find Fleetify's settings folder: {e}")),
    };
    match saved {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(error) => {
            tracing::warn!(error = %error, "settings not saved");
            serde_json::json!({ "ok": false, "error": error })
        }
    }
}

// ── What the native app takes over ────────────────────────────────
// The rest of what the user picks is in the page's storage, which no other
// app can read. A script in the page writes it down (src/hand-over.js).

/// The script, with the names of what it writes down.
pub fn hand_over_script() -> String {
    let names = serde_json::json!(old_settings::NAMES);
    format!(
        "{}({names});",
        include_str!("../../hand-over.js").trim_end()
    )
}

/// Where the native app looks. A debug build's page has other values than the
/// installed app's, so they only go beside a home of its own.
fn hand_over_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return app.path().app_data_dir().ok();
    }
    std::env::var_os("FLEETIFY_HOME")
        .filter(|home| !home.is_empty())
        .map(|_| fleetify_core::fleetify_home().join("app-data"))
}

/// Writes down what the page's storage holds (`old_settings::hand_over`).
/// Nothing hangs on it here, so a failure is only logged.
#[tauri::command]
pub async fn settings_hand_over(app: tauri::AppHandle, values: BTreeMap<String, String>) {
    let Some(dir) = hand_over_dir(&app) else {
        return;
    };
    let written =
        tauri::async_runtime::spawn_blocking(move || old_settings::hand_over(&dir, values)).await;
    if let Ok(Err(error)) = written {
        tracing::warn!(%error, "couldn't write down the settings for the native app");
    }
}

// ── Telemetry config (PostHog + Fleetify cloud sync) ──────────────
// Renderer fetches `{ distinct_id, posthog_enabled, cloud_enabled,
// cloud_choice }` at boot; `distinct_id` initialises posthog-js with the
// same device_id the Rust backend uses, so frontend + backend events flow
// to one PostHog person. Each setter both persists its flag AND flips the
// matching backend runtime gate live, so the PostHog worker / the cloud WS
// loop stops or starts without a restart.

#[tauri::command]
pub async fn telemetry_get_config(app: tauri::AppHandle) -> serde_json::Value {
    let device = fleetify_backend::services::telemetry::device_id::get_or_create();
    let config_dir = app.path().app_data_dir().ok();
    telemetry::telemetry_config_now(device.device_id, config_dir.as_deref())
}

/// Settings → Privacy's Fleetify-cloud sync switch, and the dashboard
/// question's buttons. Saves the choice (`config::persist_cloud_choice`),
/// then sets the backend gate: turning it off purges anything still queued
/// and drops the dashboard socket.
///
/// The gate follows the switch for this session even when the save fails,
/// but the saved choice then still decides the next launch, so the failure
/// is reported: `{ ok: false, error }`.
#[tauri::command]
pub async fn telemetry_set_cloud_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> serde_json::Value {
    let saved = match app.path().app_data_dir() {
        Ok(dir) => config::persist_cloud_choice(&dir, enabled),
        Err(e) => Err(format!("Couldn't find Fleetify's settings folder: {e}")),
    };
    if let Err(error) = &saved {
        tracing::warn!(
            error = %error,
            enabled,
            "cloud sync setting not saved; it applies until Fleetify restarts"
        );
    }
    telemetry::set_cloud_sync_by_user(enabled).await;
    match saved {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(error) => serde_json::json!({
            "ok": false,
            "error": format!("{error}. The change applies until Fleetify restarts."),
        }),
    }
}

/// Settings → Privacy's product analytics (PostHog) switch. Saves the
/// choice (`config::persist_posthog_choice`), then flips the backend's
/// PostHog gate live.
///
/// The gate follows the switch for this session even when the save fails,
/// but the saved choice then still decides the next launch, so the failure
/// is reported: `{ ok: false, error }`.
#[tauri::command]
pub async fn telemetry_set_posthog_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> serde_json::Value {
    let saved = match app.path().app_data_dir() {
        Ok(dir) => config::persist_posthog_choice(&dir, enabled),
        Err(e) => Err(format!("Couldn't find Fleetify's settings folder: {e}")),
    };
    if let Err(error) = &saved {
        tracing::warn!(
            error = %error,
            enabled,
            "product analytics setting not saved; it applies until Fleetify restarts"
        );
    }
    fleetify_backend::services::telemetry::posthog::set_enabled(enabled);
    match saved {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(error) => serde_json::json!({
            "ok": false,
            "error": format!("{error}. The change applies until Fleetify restarts."),
        }),
    }
}
