//! What the desktop services (`fleetify_desktop`) need from the app, given by
//! Tauri: its event bus, its async runtime and the main window's colour.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use fleetify_desktop::auth::AuthHost;
use fleetify_desktop::events::EventSink;
use tauri::{AppHandle, Emitter};

struct TauriHost(AppHandle);

impl EventSink for TauriHost {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.emit(event, payload);
    }
}

impl AuthHost for TauriHost {
    fn tint(&self) -> Option<String> {
        super::wallpaper::current_tint()
    }

    fn identity_changed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(super::ipc::auth::identity_changed(&self.0))
    }
}

/// Connects the desktop services to `app`. Call it in setup, before anything
/// signs in or reports this install.
pub fn install(app: &AppHandle) {
    fleetify_desktop::runtime::set_handle(tauri::async_runtime::handle().inner().clone());
    fleetify_desktop::auth::set_host(Arc::new(TauriHost(app.clone())));
}
