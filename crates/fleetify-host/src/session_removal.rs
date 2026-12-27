//! Deleting a session, with what its worktree holds kept first.

use std::path::Path;

use fleetify_client::protocol::Session;
use fleetify_desktop::git;
use fleetify_viewmodel::sessions::SessionListVm;

/// What came of deleting a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    /// It is gone.
    Removed,
    /// It is gone, and what its worktree held uncommitted is in this stash.
    Stashed { stash: String, message: String },
    /// It is as it was: what is uncommitted couldn't be kept, and why.
    Kept { why: String },
}

/// Whether a terminal may be using the session's worktree: it was found
/// running outside the app, or has been open there.
pub fn is_terminal_linked(session: &Session) -> bool {
    matches!(session.origin.as_deref(), Some("cli" | "claude-bg"))
        || session.external_seen_at.is_some()
}

/// The worktree that goes with `session` when it is deleted, whose uncommitted
/// changes are kept in a git stash first.
pub fn worktree_to_stash(session: &Session) -> Option<&str> {
    let worktree = session.worktree_path.as_deref();
    worktree.filter(|path| !path.is_empty() && !is_terminal_linked(session))
}

/// Deletes `session` once what its worktree holds uncommitted is in a git
/// stash. The app asks the user first. Runs on the host's runtime.
pub async fn delete(sessions: &SessionListVm, session: &Session) -> Removal {
    let message = format!("Fleetify: snapshot before delete ({})", session.title);
    let mut kept = Removal::Removed;
    if let Some(worktree) = worktree_to_stash(session) {
        let saved = git::snapshot(Path::new(worktree), &message).await;
        if saved["ok"] != true {
            let why = saved["error"].as_str().filter(|why| !why.is_empty());
            return Removal::Kept {
                why: why.unwrap_or("the stash failed").to_owned(),
            };
        }
        if let Some(stash) = saved["stash"].as_str() {
            kept = Removal::Stashed {
                stash: stash.to_owned(),
                message,
            };
        }
    }
    // It is off the list at once. If the backend refuses, the next answer
    // lists it again.
    if let Err(error) = sessions.delete(&session.id).await {
        tracing::warn!(%error, "couldn't delete a session");
    }
    kept
}
