//! The app's folders, where the Tauri app has them, so a user who changes
//! between the two keeps their settings.

use std::path::PathBuf;

use fleetify_desktop::updater::package::is_installed;

/// The bundle identifier, which names the folders.
pub(crate) const IDENTIFIER: &str = "com.fleetify.app";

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

/// The folders of this app. An installed one has the system's, as the Tauri app
/// does: `FLEETIFY_HOME` moves neither the settings nor the log of that, so the
/// user finds theirs. Any other build has them in `FLEETIFY_HOME`, and doesn't
/// open the installed app's.
///
/// # Errors
///
/// Why there are none, for people.
pub fn folders() -> Result<Folders, &'static str> {
    if is_installed() {
        let data = data_dir().ok_or("the system names no folder for the app's settings")?;
        return Ok(Folders { data, log: None });
    }
    if std::env::var_os("FLEETIFY_HOME").is_none_or(|home| home.is_empty()) {
        return Err("set FLEETIFY_HOME to a folder of its own");
    }
    let home = fleetify_core::fleetify_home();
    Ok(Folders {
        data: home.join("app-data"),
        log: Some(home.join("logs")),
    })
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
