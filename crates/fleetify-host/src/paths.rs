//! The app's folders, where the Tauri app has them, so a user who changes
//! between the two keeps their settings.

use std::path::PathBuf;

use fleetify_desktop::updater::package::is_installed;

/// The bundle identifier, which names the folders.
const IDENTIFIER: &str = "com.fleetify.app";

/// The data folder: `fleet.config.json` and this install's device id. `None`
/// when the system names no home.
pub fn data_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(IDENTIFIER))
}

/// Where an app keeps its settings and its log.
pub struct Folders {
    pub data: PathBuf,
    /// `None` for the system's own place.
    pub log: Option<PathBuf>,
}

/// The folders of this app: those in `FLEETIFY_HOME` if it is set, or else the
/// system's, which an installed app shares with the Tauri one.
///
/// # Errors
///
/// Why there are none, for people. A build of one's own doesn't open the
/// installed app's folders unless it is told to.
pub fn folders() -> Result<Folders, &'static str> {
    if std::env::var_os("FLEETIFY_HOME").is_some_and(|home| !home.is_empty()) {
        let home = fleetify_core::fleetify_home();
        return Ok(Folders {
            data: home.join("app-data"),
            log: Some(home.join("logs")),
        });
    }
    if !is_installed() {
        return Err("set FLEETIFY_HOME to a folder of its own");
    }
    let data = data_dir().ok_or("the system names no folder for the app's settings")?;
    Ok(Folders { data, log: None })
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
