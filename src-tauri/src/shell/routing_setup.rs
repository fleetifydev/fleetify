//! The external routers' setup ([`fleetify_host::routing_setup`]), with the
//! app's data folder from Tauri.

use fleetify_host::routing_setup;
pub use fleetify_host::routing_setup::{registered_on_backend, test_on_backend};
use tauri::Manager;

/// [`routing_setup::reload_backend`] for `app`.
pub async fn reload_backend(app: &tauri::AppHandle) {
    routing_setup::reload_backend(app.path().app_data_dir().ok().as_deref()).await;
}
