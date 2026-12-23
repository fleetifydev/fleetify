//! What the desktop services (`fleetify_desktop`) need from the app, given by
//! Tauri: its event bus, its async runtime and the main window's colour.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use fleetify_desktop::auth::AuthHost;
use fleetify_desktop::events::EventSink;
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

    /// The app's data folder; the working directory when the system names none.
    pub fn data_dir(&self) -> PathBuf {
        let dir = self.0.path().app_data_dir();
        dir.unwrap_or_else(|_| PathBuf::from("."))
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

    fn identity_changed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(super::ipc::auth::identity_changed(&self.0))
    }
}

/// Connects the desktop services to `app`. Call it in setup, before anything
/// signs in or reports this install.
pub fn install(app: &AppHandle) {
    fleetify_desktop::runtime::set_handle(tauri::async_runtime::handle().inner().clone());
    fleetify_desktop::auth::set_host(Arc::new(TauriHost::new(app.clone())));
}
