//! The telemetry gates as the shell drives them: what the renderer's
//! Settings card reads (`telemetry_get_config` in ipc), the user's cloud sync
//! choice this session, and the end of the startup restore (setup() in
//! lib.rs), which must not undo that choice.

use std::path::Path;

use fleetify_desktop::config;

/// The two `_enabled` flags are the backend's live gates, not the saved
/// choices. They differ after a failed save (the gate still follows the
/// switch for this session), and the Settings card has to show what is
/// actually on. The shell sets both gates from the saved choices as soon as
/// it starts (lib.rs), before the warm-up, so the renderer's launch read
/// sees them.
///
/// `cloud_choice` is the dashboard sync choice saved in `config_dir`
/// (`config::saved_cloud_choice`): `true` or `false`, or `null` when there
/// is none. The renderer asks the dashboard question once while it is
/// `null` (`DashboardSyncNotice`), and the gate stays closed until then. A
/// settings folder that can't be found counts as a settings file that
/// can't be read: off.
pub fn telemetry_config_now(distinct_id: String, config_dir: Option<&Path>) -> serde_json::Value {
    let cloud_choice = config_dir.map_or(Some(false), config::saved_cloud_choice);
    serde_json::json!({
        "distinct_id": distinct_id,
        "posthog_enabled": fleetify_backend::services::telemetry::posthog::is_enabled(),
        "cloud_enabled": fleetify_backend::services::telemetry::cloud_enabled(),
        "cloud_choice": cloud_choice,
    })
}

/// Whether the user has set cloud sync since launch, in Settings or by
/// answering the dashboard question (`telemetry_set_cloud_enabled`). The
/// startup restore (lib.rs) runs at the end of the boot warm-up task: after
/// the backend has reported its start, a wait with no time limit, and once
/// it has bound, after the health wait (up to 14 s) and the provider
/// warm-up. The clone-token push runs in a task of its own and isn't waited
/// for. The restore can end long after launch, and must not undo a choice
/// the user made meanwhile, including one whose save failed. The setter and
/// the restore both hold this lock while they touch the gate, so whichever
/// runs second sees the other.
static CLOUD_SYNC_SET_SINCE_LAUNCH: tokio::sync::Mutex<bool> = tokio::sync::Mutex::const_new(false);

/// The user's change to the cloud gate: records that the user chose, then
/// applies it.
pub async fn set_cloud_sync(set_since_launch: &tokio::sync::Mutex<bool>, enabled: bool) {
    let mut set = set_since_launch.lock().await;
    *set = true;
    fleetify_backend::services::telemetry::set_cloud_enabled(enabled).await;
}

/// The end of the startup restore. It can only close the gate: when no
/// saved choice says on (closing also purges what is still queued), and
/// only if the user hasn't set it since launch. It never opens the gate;
/// the early restore already opened it when the saved choice is on.
pub async fn finish_cloud_sync_restore_with(
    set_since_launch: &tokio::sync::Mutex<bool>,
    saved_on: bool,
) {
    let set = set_since_launch.lock().await;
    if !*set && !saved_on {
        fleetify_backend::services::telemetry::set_cloud_enabled(false).await;
    }
}

/// The user's change to the cloud gate this session, from Settings or the
/// dashboard question (`telemetry_set_cloud_enabled`).
pub async fn set_cloud_sync_by_user(enabled: bool) {
    set_cloud_sync(&CLOUD_SYNC_SET_SINCE_LAUNCH, enabled).await;
}

pub async fn finish_cloud_sync_restore(saved_on: bool) {
    finish_cloud_sync_restore_with(&CLOUD_SYNC_SET_SINCE_LAUNCH, saved_on).await;
}

/// Turns the dashboard sync on or off for the user, and saves that in
/// `config_dir`. It holds for this session even when the save fails; `Err`
/// then says so, for the user.
pub async fn choose_cloud_sync(config_dir: &Path, on: bool) -> Result<(), String> {
    let saved = config::persist_cloud_choice(config_dir, on);
    set_cloud_sync_by_user(on).await;
    saved.map_err(|error| until_restart(&error, "dashboard sync"))
}

/// As [`choose_cloud_sync`], for the product analytics.
pub fn choose_analytics(config_dir: &Path, on: bool) -> Result<(), String> {
    let saved = config::persist_posthog_choice(config_dir, on);
    fleetify_backend::services::telemetry::posthog::set_enabled(on);
    saved.map_err(|error| until_restart(&error, "product analytics"))
}

fn until_restart(error: &str, what: &str) -> String {
    tracing::warn!(error, what, "a privacy setting wasn't saved");
    format!("{error}. The change applies until Fleetify restarts.")
}

/// What is sent now: the dashboard sync, and the product analytics.
pub fn is_sending() -> (bool, bool) {
    use fleetify_backend::services::telemetry::{cloud_enabled, posthog};
    (cloud_enabled(), posthog::is_enabled())
}
