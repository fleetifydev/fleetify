//! What the services behind the app's settings need from the app around them.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use fleetify_backend::services::routing::orchestrator::RegisteredRouting;

use crate::events::EventSink;

/// A future a host hands back.
pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The app around a service: its events, its data folder and the backend it
/// runs. The host pushes the keys itself, since only it knows whether that
/// backend is up and may have them.
pub trait DesktopHost: EventSink {
    /// The app's data folder, which holds `fleet.config.json`; `None` when the
    /// system names none.
    fn data_dir(&self) -> Option<PathBuf>;
    /// Hands the backend the provider keys as the config and the keychain now
    /// hold them.
    fn reload_providers(&self) -> HostFuture<'_, ()>;
    /// Hands the backend the routers and their keys, the same way.
    fn reload_routing(&self) -> HostFuture<'_, ()>;
    /// The routers the running backend holds; `None` when it can't be reached.
    fn registered_routing(&self) -> HostFuture<'_, Option<RegisteredRouting>>;
    /// Has the backend call router `id` with its key. `Err` says what went
    /// wrong, for the user.
    fn test_router<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<(), String>>;
}
