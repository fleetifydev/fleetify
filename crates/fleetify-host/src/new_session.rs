//! What a session that isn't started yet asks of this computer and of the
//! backend: what it starts with, the branches and conversations to pick from,
//! and its start.

use std::path::Path;

use fleetify_client::protocol::Session;
use fleetify_client::{Client, ClientError};
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{config, git, github_link};
use fleetify_viewmodel::account::Account;
use fleetify_viewmodel::draft::branches::Branches;
use fleetify_viewmodel::draft::history::{self, Conversation};
use fleetify_viewmodel::draft::repository::Repos;
use fleetify_viewmodel::draft::{self, Defaults, Draft};

/// What the user wants new sessions to start with.
pub fn defaults(services: &dyn DesktopHost) -> Defaults {
    let config = services.data_dir();
    let config = config.map(|dir| config::load_config_from(&dir));
    let config = config.unwrap_or_default();
    let default = config::session_default_from(&config);
    Defaults {
        folder: config::default_folder_from(&config).map(str::to_owned),
        model: default.model,
        effort: default.effort,
        first_model: config::first_model_from(&config),
    }
}

/// Clones what is to be cloned, and creates the session of `draft`.
///
/// # Errors
///
/// When either doesn't work, with the reason for the user.
pub async fn start(client: &Client, draft: &Draft) -> Result<Session, String> {
    let folder = match draft.to_clone() {
        Some(draft::Clone { url, branch }) => {
            let cloned = client.clone_repository(&url, branch.as_deref()).await;
            cloned.map_err(said)?.path
        }
        None => draft.folder().unwrap_or_default().to_owned(),
    };
    let session = client.create_session(&draft.body(&folder)).await;
    let session = session.map_err(said)?;
    // A session in a container takes none yet.
    let takes_servers = matches!(&*draft.session().exec_mode, "host" | "ssh");
    if takes_servers && !draft.attached().is_empty() {
        let attached = client.attach_servers(&session.id, draft.attached());
        if let Err(error) = attached.await {
            tracing::warn!(%error, "couldn't attach a new session's servers");
        }
    }
    if let Some(change) = draft.after() {
        let changed = client.update_session(&session.id, &change).await;
        if let Err(error) = &changed {
            tracing::warn!(%error, "couldn't set a new session's sandbox and tools");
        }
        return Ok(changed.unwrap_or(session));
    }
    Ok(session)
}

/// Has the session `id` work where `draft` says, once what is to be cloned is,
/// and gives it as it is then.
///
/// # Errors
///
/// When either doesn't work, with the reason for the user.
pub async fn move_to(client: &Client, id: &str, draft: &Draft) -> Result<Session, String> {
    let cloned = match draft.to_clone() {
        Some(draft::Clone { url, .. }) => {
            let cloned = client.clone_repository(&url, None).await;
            Some(cloned.map_err(said)?.path)
        }
        None => None,
    };
    let place = draft.new_place(cloned.as_deref());
    let place = place.ok_or("Pick a folder for the session.")?;
    client.move_session(id, &place).await.map_err(said)
}

/// What went wrong, in the backend's own words if it has any.
pub fn said(error: ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if !message.is_empty() => message,
        error => error.to_string(),
    }
}

/// Whether this computer has git.
pub async fn has_git() -> bool {
    git::has_git().await["ok"] == true
}

/// Makes `folder` a repository of `account`'s, if it isn't one.
pub async fn make_repository(folder: &Path, account: &Account) {
    let (name, email) = (account.own_name.as_deref(), account.email.as_deref());
    let ready = git::ensure_repo(folder, name, email).await;
    if let Some(error) = ready["error"].as_str() {
        tracing::warn!(%error, "couldn't make a folder a repository");
    }
}

/// The branches of `folder`.
pub async fn branches(folder: &Path) -> Branches {
    Branches::read(&git::list_branches(folder).await)
}

/// Checks `branch` out in `folder`.
///
/// # Errors
///
/// When git refuses, with what it says.
pub async fn check_out(folder: &Path, branch: &str) -> Result<(), String> {
    let said = git::checkout(folder, branch, false).await;
    if said["ok"] == true {
        return Ok(());
    }
    let why = said["error"].as_str();
    Err(why.unwrap_or("Git didn't answer.").to_owned())
}

/// The user's repositories on GitHub.
pub async fn repositories(services: &dyn DesktopHost) -> Repos {
    Repos::read(&github_link::list_repos(services).await)
}

/// The conversations that a session can go on with: those about `folder`, or
/// all there are.
pub async fn conversations(client: &Client, folder: Option<&str>) -> Vec<Conversation> {
    match client.kept_conversations(folder).await {
        Ok(kept) => history::read(kept),
        Err(error) => {
            tracing::warn!(%error, "couldn't list the kept conversations");
            Vec::new()
        }
    }
}
