//! The provider key pushes ([`fleetify_host::providers_setup`]), with the
//! app's data folder and this run's API token from Tauri.

use fleetify_host::providers_setup;
use tauri::Manager;

/// [`providers_setup::reload_backend`] for `app`.
pub async fn reload_backend(app: &tauri::AppHandle) {
    providers_setup::reload_backend(app.path().app_data_dir().ok().as_deref()).await;
}

/// [`providers_setup::ensure_backend_user`] for `app`.
pub async fn ensure_backend_user(app: &tauri::AppHandle) {
    let Some(api_token) = app.try_state::<fleetify_backend::access::ApiToken>() else {
        return;
    };
    providers_setup::ensure_backend_user(&api_token).await;
}

/// [`providers_setup::warm_providers_at_boot`] for `app`.
pub async fn warm_providers_at_boot(app: &tauri::AppHandle) {
    providers_setup::warm_providers_at_boot(app.path().app_data_dir().ok().as_deref()).await;
}
