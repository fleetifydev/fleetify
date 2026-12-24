//! Persisted app config — backs `window.electronAPI.getConfig` /
//! `setConfig`: one JSON file, `fleet.config.json`, in the app's data dir.
//!
//! The file itself is `store`, the routing / providers / attribution sections
//! are `sections`, the General page's flat keys are `switches`, and the
//! telemetry choices stay here: the tests check that `cloud_sync_from` is
//! private to this module.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod sections;
mod store;
mod switches;

pub use sections::*;
pub use store::*;
pub use switches::*;

/// The two telemetry switches, at `fleet.config.json::telemetry` (parallel
/// to `routing` / `providers`).
///
/// PostHog product analytics: default `posthog_enabled` is `false` —
/// flipped only by explicit user consent in the onboarding step or in
/// Settings → Privacy. `posthog_enabled_at` records the first opt-in
/// timestamp (Unix ms) so funnels can distinguish fresh consenters from
/// users who've been enabled for ages.
///
/// Fleetify cloud sync (the fleetify.dev dashboard): `cloud_sync_enabled`
/// is the saved switch — `None` until the user answers the dashboard
/// question or flips the switch; read it through [`cloud_choice_from`],
/// which also covers the legacy flag, or [`cloud_sync_from`], which adds the
/// default (on). `cloud_sync_enabled_at` records the first opt-in (Unix
/// ms): the first time a saved opt-out is turned back on.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TelemetryConfig {
    #[serde(default)]
    pub posthog_enabled: bool,
    #[serde(default)]
    pub posthog_enabled_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_sync_enabled: Option<bool>,
    #[serde(default)]
    pub cloud_sync_enabled_at: Option<i64>,
}

/// The Fleetify cloud sync setting of a user who hasn't chosen: on. The
/// dashboard question says so (onboarding's step, or the renderer's notice
/// for an install that finished onboarding before that step existed), and
/// its "Keep it on" saves it. Sync itself starts only once a choice is
/// saved ([`startup_cloud_decision`]). Settings → Privacy turns it off. The
/// owner's decision; nothing else may hard-code it.
pub const CLOUD_SYNC_DEFAULT: bool = true;

/// The cloud sync choice saved in `cfg`, if any. In order:
/// 1. `telemetry.cloud_sync_enabled`, when it is a bool;
/// 2. `Some(false)` when the legacy top-level `telemetryEnabled` is exactly
///    `false` — an explicit opt-out from the old switch still counts (its
///    `true` does not: that switch was never read and defaulted to on);
/// 3. `None`: the user hasn't chosen.
fn cloud_choice_from(cfg: &Value) -> Option<bool> {
    if let Some(on) = cfg
        .get("telemetry")
        .and_then(|t| t.get("cloud_sync_enabled"))
        .and_then(Value::as_bool)
    {
        return Some(on);
    }
    if cfg.get("telemetryEnabled").and_then(Value::as_bool) == Some(false) {
        return Some(false);
    }
    None
}

/// Whether the Fleetify cloud sync setting is on: the saved choice
/// ([`cloud_choice_from`]), or [`CLOUD_SYNC_DEFAULT`] when there is none.
/// It doesn't open the gate: only a saved choice does. Private, as its
/// `true` for a user who never chose is no choice; the rest of the app asks
/// [`saved_cloud_choice`] or [`startup_cloud_decision`].
fn cloud_sync_from(cfg: &Value) -> bool {
    cloud_choice_from(cfg).unwrap_or(CLOUD_SYNC_DEFAULT)
}

pub fn telemetry_from(cfg: &Value) -> TelemetryConfig {
    cfg.get("telemetry")
        .and_then(|v| serde_json::from_value::<TelemetryConfig>(v.clone()).ok())
        .unwrap_or_default()
}

/// Write `telem` into the `"telemetry"` section field by field, so keys the
/// struct doesn't know, or couldn't parse, survive: a malformed sibling
/// (which sends [`telemetry_from`] to its defaults) must not cost the user
/// their saved cloud sync choice. `None` fields are skipped; they neither
/// write `null` nor remove a saved value.
pub fn telemetry_set(cfg: &mut Value, telem: &TelemetryConfig) {
    let Ok(Value::Object(fields)) = serde_json::to_value(telem) else {
        return;
    };
    if !cfg.is_object() {
        *cfg = json!({});
    }
    let section = &mut cfg["telemetry"];
    if !section.is_object() {
        *section = json!({});
    }
    if let Some(section) = section.as_object_mut() {
        for (key, value) in fields {
            if !value.is_null() {
                section.insert(key, value);
            }
        }
    }
}

/// Save the Fleetify cloud sync switch in `dir`'s `fleet.config.json`:
/// merge `telemetry.cloud_sync_enabled` into the file under the config lock
/// ([`update_config`]), stamping `cloud_sync_enabled_at` on the first opt-in
/// only (turning it off, or on again later, keeps that time). Saving `true`
/// while the saved setting is already on, as it is by default, records the
/// choice but is no opt-in, so it stamps nothing: also the dashboard
/// question's "Keep it on", though the gate opens only then. `Err` carries
/// a message fit for the user; a file that can't be read or parsed is left
/// as it is.
pub fn persist_cloud_choice(dir: &Path, enabled: bool) -> Result<(), String> {
    update_config(dir, |cfg| set_cloud_choice(cfg, enabled))
        .map_err(|e| format!("Couldn't save the cloud sync setting: {e}"))
}

/// [`persist_cloud_choice`]'s change, made to a config in memory.
fn set_cloud_choice(cfg: &mut Value, enabled: bool) {
    let was_enabled = cloud_sync_from(cfg);
    let mut telem = telemetry_from(cfg);
    telem.cloud_sync_enabled = Some(enabled);
    if enabled && !was_enabled && telem.cloud_sync_enabled_at.is_none() {
        telem.cloud_sync_enabled_at = Some(unix_ms());
    }
    telemetry_set(cfg, &telem);
}

/// Whether this launch may open the cloud sync gate, decided once at
/// startup from `dir`'s `fleet.config.json`.
///
/// Only a saved choice opens it ([`cloud_choice_from`]): sync stays off,
/// and nothing is written, until the user answers the dashboard question,
/// whose buttons save the choice and set the gate. A new install answers it
/// in onboarding. An install that finished onboarding before that step
/// existed has `onboardingComplete: true` and no choice, as does one whose
/// renderer marked onboarding finished from its old localStorage marker:
/// the renderer asks it once (`DashboardSyncNotice`), and until then sync
/// stays off here too.
///
/// A file that is there but can't be read or parsed fails closed, since an
/// earlier opt-out may be what it no longer shows: sync stays off for this
/// launch, and an explicit opt-out takes the file's place, so later launches
/// stay off too, until the user turns sync back on. The opt-out is written
/// first; only then is an unreadable file moved aside, so its bytes are
/// kept, and if the opt-out can't take its place, the file is put back.
/// Either way sync stays off for this launch.
pub fn startup_cloud_decision(dir: &Path) -> bool {
    decide_cloud_at_startup(dir, write_synced)
}

/// [`startup_cloud_decision`], with the writer of the opt-out's temp file
/// passed in so a test can make it fail.
fn decide_cloud_at_startup(
    dir: &Path,
    write_temp: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
) -> bool {
    let _guard = lock_saves();
    let (cfg, status) = load_config_with_status(dir);
    let condition = match status {
        ConfigLoad::Missing => return false,
        ConfigLoad::Ok => return cloud_choice_from(&cfg) == Some(true),
        ConfigLoad::Corrupt => "corrupt",
        ConfigLoad::Unreadable => "unreadable",
    };
    // The condition and the aside's file name only: never the file's
    // content, nor its folder (whose path usually holds the user's name).
    match replace_with_opt_out(dir, status, write_temp) {
        Ok(Some(kept)) => tracing::warn!(
            condition,
            kept = %kept,
            "{CONFIG_FILE} is {condition}; moved it aside, and cloud sync is off \
             until it is turned back on"
        ),
        Ok(None) => tracing::warn!(
            condition,
            "{CONFIG_FILE} is {condition}; cloud sync is off until it is turned back on"
        ),
        Err(error) => tracing::warn!(
            condition,
            error = %error,
            "{CONFIG_FILE} is {condition}; cloud sync stays off for this launch, \
             but turning it off couldn't be saved"
        ),
    }
    false
}

/// Puts an explicit cloud sync opt-out in the place of `dir`'s corrupt or
/// unreadable `fleet.config.json` (`status`); the caller holds
/// [`SAVE_LOCK`]. Returns the name an unreadable file was moved aside to.
///
/// `write_temp` writes the opt-out to a temp file first, so a failed write
/// leaves everything where it was. Only then is an unreadable file moved
/// aside ([`move_unreadable_aside`]): one that can't be read can't be copied
/// either, and a move keeps it whole. A corrupt file was read, and its load
/// already kept a copy, so the opt-out simply replaces it. If the opt-out
/// can't be renamed into place, a moved file is put back: with no file
/// there, the next launch would take this for a new install.
fn replace_with_opt_out(
    dir: &Path,
    status: ConfigLoad,
    write_temp: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<Option<String>> {
    let mut opt_out = json!({});
    set_cloud_choice(&mut opt_out, false);
    let body = serde_json::to_string_pretty(&opt_out).unwrap_or_default();
    let tmp = new_temp_path(dir);
    if let Err(error) = write_temp(&tmp, body.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    let aside = match status {
        ConfigLoad::Unreadable => move_unreadable_aside(dir),
        _ => None,
    };
    let live = dir.join(CONFIG_FILE);
    if let Err(error) = std::fs::rename(&tmp, &live) {
        let _ = std::fs::remove_file(&tmp);
        if let Some(kept) = &aside {
            if let Err(e) = std::fs::rename(dir.join(kept), &live) {
                tracing::warn!(
                    kept = %kept,
                    error = %e,
                    "{CONFIG_FILE} was moved aside and couldn't be put back"
                );
            }
        }
        return Err(error);
    }
    Ok(aside)
}

/// Moves `dir`'s unreadable `fleet.config.json` aside, to a name of its own
/// ([`free_aside_name`]). A rename needs only write access to the folder and
/// keeps the file whole: its bytes, owner and mode. A folder is never moved;
/// a link is moved itself, never what it points to. Returns the new name, or
/// `None` when nothing was moved.
fn move_unreadable_aside(dir: &Path) -> Option<String> {
    let live = dir.join(CONFIG_FILE);
    let movable = std::fs::symlink_metadata(&live).is_ok_and(|m| !m.is_dir());
    if !movable {
        return None;
    }
    let name = free_aside_name(dir, unix_ms());
    std::fs::rename(&live, dir.join(&name)).ok()?;
    Some(name)
}

/// `fleet.config.json.unreadable-<ms>`, or the same with `-<n>` added when
/// `dir` already has a file by that name, so no earlier copy is replaced
/// (the clock can repeat, or sit at 0 when it is set before 1970).
fn free_aside_name(dir: &Path, ms: i64) -> String {
    let base = format!("{CONFIG_FILE}.unreadable-{ms}");
    let mut name = base.clone();
    let mut n = 1u32;
    while std::fs::symlink_metadata(dir.join(&name)).is_ok() {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

/// The cloud sync choice `dir`'s `fleet.config.json` holds now, for the end
/// of the startup restore and for the renderer, which asks the dashboard
/// question while there is none: the saved choice ([`cloud_choice_from`])
/// when the file loads, `None` when it holds none or isn't there, and
/// `Some(false)` when it is there but can't be read or parsed, as startup
/// keeps sync off for such a file. Saves nothing to it.
pub fn saved_cloud_choice(dir: &Path) -> Option<bool> {
    let (cfg, status) = load_config_with_status(dir);
    match status {
        ConfigLoad::Missing | ConfigLoad::Ok => cloud_choice_from(&cfg),
        ConfigLoad::Corrupt | ConfigLoad::Unreadable => Some(false),
    }
}

/// Save the PostHog product analytics switch in `dir`'s `fleet.config.json`:
/// merge `telemetry.posthog_enabled` into the file under the config lock
/// ([`update_config`]), stamping `posthog_enabled_at` on the first opt-in
/// only (turning it off, or on again later, keeps that time). `Err` carries
/// a message fit for the user; a file that can't be read or parsed is left
/// as it is.
pub fn persist_posthog_choice(dir: &Path, enabled: bool) -> Result<(), String> {
    update_config(dir, |cfg| {
        let mut telem = telemetry_from(cfg);
        let was_enabled = telem.posthog_enabled;
        telem.posthog_enabled = enabled;
        if enabled && !was_enabled && telem.posthog_enabled_at.is_none() {
            telem.posthog_enabled_at = Some(unix_ms());
        }
        telemetry_set(cfg, &telem);
    })
    .map_err(|e| format!("Couldn't save the product analytics setting: {e}"))
}

#[cfg(test)]
mod tests;
