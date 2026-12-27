//! The branches a session works on.

use std::path::{Path, PathBuf};

use fleetify_client::protocol::Session;
use fleetify_desktop::git;
use fleetify_viewmodel::chat::branches::Git;

/// The folder whose branches are those of `session`: its worktree's, if it has
/// one.
pub fn folder_of(session: &Session) -> Option<PathBuf> {
    let worktree = session.worktree_path.as_deref();
    let folder = worktree.filter(|folder| !folder.is_empty());
    let folder = folder.unwrap_or(&session.project_path);
    (!folder.is_empty()).then(|| folder.into())
}

/// Asks git what `folder` is on. Runs on the host's runtime.
pub async fn of(folder: &Path) -> Git {
    let answer = git::get_context(folder).await;
    let text = |key: &str| answer[key].as_str().map(str::to_owned);
    Git {
        branch: text("branch"),
        base: text("baseBranch"),
    }
}
