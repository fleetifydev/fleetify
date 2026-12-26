//! Saves a session's conversation where the user says.

use std::path::{Path, PathBuf};

use fleetify_client::protocol::Session;
use fleetify_client::Client;
use fleetify_desktop::diagnostics::default_downloads_dir;
pub use fleetify_viewmodel::chat::export::Format;
use fleetify_viewmodel::chat::export::{export, file_name};

/// Where the file goes unless the user picks another place: a folder, and a
/// name.
pub fn suggested(session: &Session, format: Format) -> (PathBuf, String) {
    let folder = default_downloads_dir().unwrap_or_else(fleetify_core::user_home);
    (folder, file_name(&session.title, format))
}

/// All that was said in `session`, as Markdown.
///
/// # Errors
///
/// In words for the user, when it can't be read.
pub async fn markdown(client: &Client, session: &Session) -> Result<String, String> {
    let copy = export(client, session, Format::Markdown).await;
    copy.map_err(|error| error.to_string())
}

/// Saves all that was said in `session` to `path`.
///
/// # Errors
///
/// In words for the user, when it can't be read or written.
pub async fn save(
    client: &Client,
    session: &Session,
    format: Format,
    path: &Path,
) -> Result<(), String> {
    let copy = export(client, session, format).await;
    let copy = copy.map_err(|error| error.to_string())?;
    let written = tokio::fs::write(path, copy).await;
    written.map_err(|error| error.to_string())
}
