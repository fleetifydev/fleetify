//! What is open beside a chat.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::workspace::{self as vm, View, Workspaces};

use crate::Core;

/// The views that are open: beside the chats, for all sessions, and beside each
/// agent that the user was inside of on Fleet's map.
#[derive(uniffi::Object)]
pub struct Workspace {
    own: Mutex<Workspaces>,
    remembered: UiStateStore,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkspaceLook {
    pub is_open: bool,
    /// It has the sidebar's room too.
    pub is_wide: bool,
    pub views: Vec<View>,
    /// The one that shows.
    pub front: Option<View>,
    /// The session of the agent that the user is inside of. It is beside its
    /// page then, and can't have more room.
    pub inside: Option<String>,
    /// The browser is open somewhere.
    pub has_browser: bool,
}

/// A view as a list names it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkspaceEntry {
    pub view: View,
    pub name: String,
    /// In a list, a line is over it.
    pub starts_group: bool,
    /// What is said beside it.
    pub note: Option<String>,
}

#[uniffi::export]
impl Core {
    pub fn workspace(&self) -> Arc<Workspace> {
        let is_shut = self.remembered.get().is_shut_inside;
        Arc::new(Workspace {
            own: Mutex::new(Workspaces::new(is_shut)),
            remembered: self.remembered.clone(),
        })
    }
}

impl Workspace {
    fn own(&self) -> MutexGuard<'_, Workspaces> {
        // Whole between any two calls, whoever panicked with it.
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut vm::Workspace)) {
        let mut own = self.own();
        let was_shut = own.is_shut_inside();
        own.change(change);
        let is_shut = own.is_shut_inside();
        drop(own);
        if is_shut != was_shut {
            self.remembered
                .update(|state| state.is_shut_inside = is_shut);
        }
    }
}

#[uniffi::export]
impl Core {
    /// Whether the details of a session show beside its chat.
    pub fn shows_details(&self) -> bool {
        self.remembered.get().shows_details
    }

    pub fn show_details(&self, shows: bool) {
        self.remembered.update(|state| state.shows_details = shows);
    }
}

#[uniffi::export]
impl Workspace {
    pub fn look(&self) -> WorkspaceLook {
        let own = self.own();
        let now = own.now();
        WorkspaceLook {
            is_open: own.is_open(),
            is_wide: now.is_wide(),
            views: now.views().to_vec(),
            front: now.front(),
            inside: own.inside().map(str::to_owned),
            has_browser: own.has(View::Browser),
        }
    }

    /// The user is inside of the agent that works in this session, or inside of
    /// none. Its page `is_there` once the way in is over, and until the way out
    /// begins.
    pub fn follow(&self, session_id: Option<String>, is_there: bool) {
        self.own().follow(session_id.as_deref(), is_there);
    }

    /// Whether the terminals of a session go on.
    pub fn keeps_terminals(&self, session_id: &str) -> bool {
        self.own().keeps(View::Terminal, session_id)
    }

    /// Shows it with the views that it had, or hides it.
    pub fn toggle(&self) {
        self.change(vm::Workspace::toggle);
    }

    pub fn close(&self) {
        self.change(vm::Workspace::close);
    }

    pub fn turn_wide(&self) {
        self.change(vm::Workspace::turn_wide);
    }

    /// Opens a view in front of the others.
    pub fn open(&self, view: View) {
        self.change(|now| now.open(view));
    }

    /// Brings an open one to the front.
    pub fn show(&self, view: View) {
        self.change(|now| now.show(view));
    }

    pub fn close_view(&self, view: View) {
        self.change(|now| now.close_view(view));
    }
}

/// The views that can be opened. One that `is_started` has all of them, and
/// works in `folder`, with a dev server at `server` if it has one. One that
/// `has_agent` also has what the agents do that it started.
#[uniffi::export]
pub fn workspace_entries(
    is_started: bool,
    folder: &str,
    server: Option<String>,
    has_agent: bool,
) -> Vec<WorkspaceEntry> {
    let has = |view: &View| is_started || *view == View::Browser;
    let entry = |view: View| WorkspaceEntry {
        view,
        name: view.name().to_owned(),
        starts_group: view.starts_group(),
        note: vm::note(view, folder, server.as_deref()),
    };
    let listed = View::LISTED.into_iter().filter(has);
    let agent = has_agent.then_some(View::Agent);
    listed.chain(agent).map(entry).collect()
}

#[uniffi::export]
pub fn workspace_view_name(view: View) -> String {
    view.name().to_owned()
}
