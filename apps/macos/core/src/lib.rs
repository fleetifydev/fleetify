//! The core as the SwiftUI app links it: `fleetify-ffi`, booted without any of
//! Fleet's own features.

use std::sync::Arc;

use fleetify_backend::intelligence::BasicIntelligence;
use fleetify_ffi::{Core, CoreError};
use fleetify_host::backend::AppParts;

uniffi::setup_scaffolding!();
fleetify_ffi::export_to_swift!();

/// Boots the core. `locale` (`tr-TR`) is the one names are sorted for. It
/// returns without waiting for the backend, which `Core.ready` does.
///
/// # Errors
///
/// When `FLEETIFY_HOME` isn't set, or the core can't boot: another app runs on
/// that home, or the home can't be used.
#[uniffi::export]
pub fn boot(locale: String) -> Result<Arc<Core>, CoreError> {
    let parts = AppParts {
        intelligence: Arc::new(BasicIntelligence),
        session_backends: Vec::new(),
    };
    fleetify_ffi::boot(parts, &locale)
}
