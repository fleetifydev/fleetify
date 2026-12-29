//! The core as the SwiftUI app links it: `fleetify-ffi`, booted without any of
//! Fleet's own features.

use std::sync::Arc;

use fleetify_backend::intelligence::{BasicIntelligence, Features, FleetIntelligence};
use fleetify_ffi::{CoreError, Launch};
use fleetify_host::backend::AppParts;
use fleetify_host::updates::UpdatesFrom;

uniffi::setup_scaffolding!();
fleetify_ffi::export_to_swift!();

/// Fleet's surfaces with nothing behind them, to work on how they look: this
/// repository's build offers none of what they show.
struct FleetPreview;

impl FleetIntelligence for FleetPreview {
    fn features(&self) -> Features {
        Features {
            fleet: true,
            missions: true,
            ..Features::default()
        }
    }
}

/// The preview, for a debug build that runs with `FLEETIFY_FLEET_PREVIEW=1`. A
/// release build never reads the variable.
fn intelligence() -> Arc<dyn FleetIntelligence> {
    if cfg!(debug_assertions) && std::env::var("FLEETIFY_FLEET_PREVIEW").as_deref() == Ok("1") {
        Arc::new(FleetPreview)
    } else {
        Arc::new(BasicIntelligence)
    }
}

/// Boots the core. `locale` (`tr-TR`) is the one names are sorted for. It
/// returns without waiting for the backend, which `Core.ready` does.
///
/// # Errors
///
/// When `FLEETIFY_HOME` isn't set, or the core can't boot: another app runs on
/// that home, or the home can't be used.
#[uniffi::export]
pub fn boot(locale: String) -> Result<Arc<Launch>, CoreError> {
    let parts = AppParts {
        intelligence: intelligence(),
        session_backends: Vec::new(),
    };
    // A build from this repository has no updates.
    fleetify_ffi::boot(parts, UpdatesFrom::Nowhere, &locale)
}
