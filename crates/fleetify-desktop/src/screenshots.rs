//! Pictures of the pages in the browser beside a chat.

use std::io;
use std::path::PathBuf;

use crate::diagnostics::default_downloads_dir;

/// Saves a picture of a page where downloads go, and says where that is. Its
/// name is the time.
///
/// # Errors
///
/// When it can't be written.
pub fn save(png: &[u8]) -> io::Result<PathBuf> {
    let folder = default_downloads_dir().unwrap_or_else(fleetify_core::user_home);
    let at = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
    let path = folder.join(format!("Fleetify screenshot {at}.png"));
    std::fs::write(&path, png)?;
    Ok(path)
}
