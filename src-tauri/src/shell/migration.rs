//! One-shot startup migrations for the Tauri shell. Today: lift plaintext
//! API keys out of `fleet.config.json#apiKeys` into the OS keychain so a
//! lost laptop or a leaked sync folder doesn't ship the user's keys with
//! it.
//!
//! Idempotent by construction:
//!   - Re-running with `apiKeys` already empty is a no-op.
//!   - A key whose keychain write fails (e.g. Linux without secret-service)
//!     stays in `apiKeys`, so the next boot retries it. Each key that landed
//!     leaves the file, and the block goes once no key is left in it.
//!   - When the config can't be saved after the keychain writes, the keys
//!     stay in `apiKeys` and are written again on the next boot —
//!     `set_password` overwrites, so the second write is harmless.
//!
//! The keychain writes come first, with no config lock held; only then is
//! the config changed, under the lock and on the file as it is at that
//! point ([`config::update_config`]). A setting saved while the migration
//! waits, a telemetry opt-out included, is never written over.
//!
//! All branches are best-effort: a broken config file, missing
//! `app_data_dir`, or unavailable keychain backend should NEVER crash the
//! app or block the rest of `setup()`. Failures land in `tracing` instead.

use std::future::Future;
use std::path::Path;

use serde_json::Value;
use tauri::Manager;

use crate::shell::{auth, config, providers_link};

/// Outcome from a single migration pass. Pure data — the public
/// wrapper turns this into tracing log lines, the unit test asserts on
/// the fields directly.
#[derive(Debug, Default)]
pub struct MigrationOutcome {
    /// Number of keys successfully written to the keychain this pass.
    pub migrated: usize,
    /// Provider ids whose keychain write failed (will be retried next
    /// boot because their `apiKeys` entries are kept).
    pub failed: Vec<String>,
    /// `true` when no key was left in `apiKeys` and the block was removed
    /// from the file.
    pub stripped_apikeys: bool,
}

/// The keychain writes of one pass: each provider whose key landed, with
/// the key written, and the providers whose write failed. It holds keys,
/// so it has no `Debug` and is never logged.
#[derive(Default)]
struct KeychainWrites {
    migrated: Vec<(String, String)>,
    failed: Vec<String>,
}

impl KeychainWrites {
    /// The pass's outcome, given whether the config change removed the
    /// `apiKeys` block.
    fn outcome(&self, stripped_apikeys: bool) -> MigrationOutcome {
        MigrationOutcome {
            migrated: self.migrated.len(),
            failed: self.failed.clone(),
            stripped_apikeys,
        }
    }
}

/// Write each plaintext key in `cfg.apiKeys = { provider_id: "raw-key" }`
/// to the keychain through `store_fn` (provider id, account, key). Entries
/// that aren't a non-empty string are skipped. Touches no config file: the
/// caller supplies `store_fn`, so tests can swap in a fake.
fn store_api_keys(
    cfg: &Value,
    uid: &str,
    mut store_fn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> KeychainWrites {
    let mut out = KeychainWrites::default();
    let Some(api_keys) = cfg.get("apiKeys").and_then(Value::as_object) else {
        return out;
    };
    for (provider_id, value) in api_keys {
        let Some(secret) = value.as_str().filter(|secret| !secret.is_empty()) else {
            continue;
        };
        match store_fn(provider_id, uid, secret) {
            Ok(()) => out.migrated.push((provider_id.clone(), secret.to_string())),
            Err(_) => out.failed.push(provider_id.clone()),
        }
    }
    out
}

/// The migration's change to the config as it is now, made under the
/// config lock: each provider whose key landed is marked connected, and its
/// `apiKeys` entry is removed if it still holds the key that was written
/// (one changed since stays, for the next boot to migrate). Once no key is
/// left in `apiKeys`, the block goes. With no key landed, nothing changes.
/// Returns whether the block was removed.
fn apply_migrated_keys(cfg: &mut Value, writes: &KeychainWrites) -> bool {
    if writes.migrated.is_empty() {
        return false;
    }
    let mut providers = config::providers_from(cfg);
    for (id, _) in &writes.migrated {
        providers.connected.insert(id.clone(), true);
    }
    config::providers_set(cfg, &providers);
    let Some(api_keys) = cfg.get_mut("apiKeys").and_then(Value::as_object_mut) else {
        return false;
    };
    for (id, secret) in &writes.migrated {
        if api_keys.get(id).and_then(Value::as_str) == Some(secret.as_str()) {
            api_keys.remove(id);
        }
    }
    let keys_left = api_keys
        .values()
        .any(|value| value.as_str().is_some_and(|secret| !secret.is_empty()));
    if keys_left {
        return false;
    }
    if let Some(obj) = cfg.as_object_mut() {
        obj.remove("apiKeys");
    }
    true
}

/// Walk `cfg.apiKeys = { provider_id: "raw-key" }`, write each entry to
/// the keychain under `Fleetify-Provider-<id>`, mark
/// `cfg.providers.connected[id] = true`, and remove each entry that landed.
pub async fn migrate_api_keys_to_keychain(app: &tauri::AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        tracing::warn!(
            target: "fleetify::migration",
            "api_keys migration: app_data_dir unavailable; skipping"
        );
        return;
    };
    let ran = migrate_api_keys_in(&dir, auth::get_user_id(), |id, account, secret| {
        providers_link::store_secret(id, account, secret)
    })
    .await;
    if ran.is_some() {
        // Hydrate the backend key cache so the freshly-migrated keys are
        // usable on the very next chat turn, not after the next restart.
        // Race-tolerant: providers_setup::reload_backend sends nothing until
        // the app's backend has reported its bind. When this runs first, the
        // boot warm-up after the bind reads the keychain, migrated keys
        // included; the next reload trigger catches anything later.
        crate::shell::providers_setup::reload_backend(app).await;
    }
}

/// One pass against `dir`: `user_id` resolves the signed-in user, and
/// `store_fn` writes one key to the keychain. The keys come from the config
/// as it is now; the user is awaited and the keychain written with no config
/// lock held, and only then does [`config::update_config`] apply
/// [`apply_migrated_keys`] to the file as it is at that point. The snapshot
/// read first is never written back. `None` when there was nothing to
/// migrate, or no user to migrate it for.
async fn migrate_api_keys_in(
    dir: &Path,
    user_id: impl Future<Output = Option<String>>,
    store_fn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Option<MigrationOutcome> {
    let snapshot = config::load_config_from(dir);

    let api_key_count = snapshot
        .get("apiKeys")
        .and_then(|v| v.as_object())
        .map(|m| m.len())
        .unwrap_or(0);
    if api_key_count == 0 {
        return None;
    }

    let Some(uid) = user_id.await else {
        tracing::warn!(
            target: "fleetify::migration",
            count = api_key_count,
            "api_keys migration: no signed-in user; deferring (will retry next boot)"
        );
        return None;
    };

    let writes = store_api_keys(&snapshot, &uid, store_fn);
    let stripped = if writes.migrated.is_empty() {
        // No key landed: nothing in the file changes.
        false
    } else {
        match config::update_config(dir, |cfg| apply_migrated_keys(cfg, &writes)) {
            Ok(stripped) => stripped,
            Err(e) => {
                tracing::warn!(
                    target: "fleetify::migration",
                    error = %e,
                    "api_keys migration: failed to save updated config"
                );
                false
            }
        }
    };
    let outcome = writes.outcome(stripped);

    if outcome.stripped_apikeys {
        tracing::info!(
            target: "fleetify::migration",
            count = outcome.migrated,
            "api_keys migration: complete — keychain populated, JSON block removed"
        );
    } else if !outcome.failed.is_empty() {
        tracing::warn!(
            target: "fleetify::migration",
            migrated = outcome.migrated,
            failed = outcome.failed.len(),
            failed_ids = ?outcome.failed,
            "api_keys migration: partial — failed keys kept in apiKeys for retry"
        );
    }
    Some(outcome)
}

#[cfg(test)]
mod tests;
