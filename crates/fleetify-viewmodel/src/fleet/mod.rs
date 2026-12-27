//! The Fleet map: every project's sessions around one hub.

pub mod access;
pub mod answer;
pub mod ask;
pub mod bar;
pub mod camera;
pub mod cockpit;
pub mod control;
pub mod dive;
pub mod edges;
pub mod face;
pub mod feed;
pub mod flight;
pub mod island;
pub mod keys;
pub mod layout;
pub mod lines;
pub mod map;
pub mod motion;
pub mod nav;
pub mod opened;
pub mod pace;
pub mod panel;
pub mod passing;
pub mod plan;
pub mod selection;
pub mod stage;
pub mod talk;
pub mod text;
pub mod turn;
pub mod unfold;
pub mod wires;
pub mod work;

use std::sync::Arc;

use fleetify_client::protocol::Session;

use crate::sessions::SessionList;

pub use map::FleetMapVm;

/// The branch of a session that has a worktree of its own.
pub fn branch(session: &Session) -> Option<&str> {
    let branch = session.worktree_branch.as_deref();
    branch.filter(|branch| !branch.is_empty())
}

/// The folder that a session works in.
pub fn folder(session: &Session) -> Option<&str> {
    let folder = session.worktree_path.as_ref();
    let folder = folder.unwrap_or(&session.project_path);
    Some(folder.as_str()).filter(|folder| !folder.is_empty())
}

/// Those of `sessions` that Fleet has to do with: none that is archived or
/// wasn't given a task yet.
pub fn in_fleet<'a>(
    sessions: &'a [Arc<Session>],
    list: &'a SessionList,
) -> impl Iterator<Item = &'a Arc<Session>> {
    sessions.iter().filter(|session| {
        session.archived_at.is_none()
            && session.title.trim() != "New chat"
            && !list.options.hidden.contains(&session.id)
    })
}

/// Those that are on the map: the same without Fleet's own.
pub fn on_map<'a>(
    sessions: &'a [Arc<Session>],
    list: &'a SessionList,
) -> impl Iterator<Item = &'a Arc<Session>> {
    let fleet = list.fleet.as_deref();
    in_fleet(sessions, list).filter(move |session| fleet != Some(&*session.id))
}
