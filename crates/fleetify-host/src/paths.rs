//! The app's folders, where the Tauri app has them, so a user who changes
//! between the two keeps their settings.

use std::path::PathBuf;

/// The bundle identifier, which names the folders.
const IDENTIFIER: &str = "com.fleetify.app";

/// The data folder: `fleet.config.json` and this install's device id. `None`
/// when the system names no home.
pub fn data_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(IDENTIFIER))
}

/// The log folder for a system whose own one can't be found
/// (`fleetify_desktop::logging::init`).
pub(crate) fn fallback_log_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(dirs::home_dir()?.join("Library/Logs").join(IDENTIFIER))
    } else {
        Some(dirs::data_local_dir()?.join(IDENTIFIER).join("logs"))
    }
}
