//! What the desktop services (`fleetify_desktop`) need from the app, given by
//! Tauri: its event bus, its async runtime, its data folder, the embedded backend
//! and the main window's colour.

use std::path::PathBuf;
use std::sync::Arc;

use fleetify_backend::services::routing::orchestrator::RegisteredRouting;
use fleetify_desktop::auth::AuthHost;
use fleetify_desktop::events::EventSink;
use fleetify_desktop::host::{DesktopHost, HostFuture};
use tauri::{AppHandle, Emitter, Manager};

/// The app as the desktop services see it: an event goes out on
/// Tauri's event bus.
pub struct TauriHost(AppHandle);

impl TauriHost {
    pub fn new(app: AppHandle) -> Self {
        Self(app)
    }

    /// `app`'s event bus, for a service that keeps it.
    pub fn events(app: AppHandle) -> Arc<dyn EventSink> {
        Arc::new(Self(app))
    }
}

impl EventSink for TauriHost {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.emit(event, payload);
    }
}

impl AuthHost for TauriHost {
    fn tint(&self) -> Option<String> {
        super::wallpaper::current_tint()
    }

    fn identity_changed(&self) -> HostFuture<'_, ()> {
        Box::pin(super::ipc::auth::identity_changed(&self.0))
    }
}

impl DesktopHost for TauriHost {
    fn data_dir(&self) -> Option<PathBuf> {
        self.0.path().app_data_dir().ok()
    }

    fn reload_providers(&self) -> HostFuture<'_, ()> {
        Box::pin(super::providers_setup::reload_backend(&self.0))
    }

    fn reload_routing(&self) -> HostFuture<'_, ()> {
        Box::pin(super::routing_setup::reload_backend(&self.0))
    }

    fn registered_routing(&self) -> HostFuture<'_, Option<RegisteredRouting>> {
        Box::pin(super::routing_setup::registered_on_backend())
    }

    fn test_router<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<(), String>> {
        Box::pin(super::routing_setup::test_on_backend(id))
    }
}

/// Connects the desktop services to `app`. Call it in setup, before anything
/// signs in or reports this install.
pub fn install(app: &AppHandle) {
    fleetify_desktop::runtime::set_handle(tauri::async_runtime::handle().inner().clone());
    fleetify_desktop::auth::set_host(Arc::new(TauriHost::new(app.clone())));
}
