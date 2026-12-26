//! What is open beside a chat.

use std::sync::{Mutex, MutexGuard, PoisonError};

use fleetify_viewmodel::workspace::{self as vm, View};

/// The views that are open, for all sessions.
#[derive(Default, uniffi::Object)]
pub struct Workspace {
    own: Mutex<vm::Workspace>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkspaceLook {
    pub is_open: bool,
    /// It has the sidebar's room too.
    pub is_wide: bool,
    pub views: Vec<View>,
    /// The one that shows.
    pub front: Option<View>,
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

impl Workspace {
    fn own(&self) -> MutexGuard<'_, vm::Workspace> {
        // Whole between any two calls, whoever panicked with it.
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl Workspace {
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn look(&self) -> WorkspaceLook {
        let own = self.own();
        WorkspaceLook {
            is_open: own.is_open(),
            is_wide: own.is_wide(),
            views: own.views().to_vec(),
            front: own.front(),
        }
    }

    /// Shows it with the views that it had, or hides it.
    pub fn toggle(&self) {
        self.own().toggle();
    }

    pub fn close(&self) {
        self.own().close();
    }

    pub fn turn_wide(&self) {
        self.own().turn_wide();
    }

    /// Opens a view in front of the others.
    pub fn open(&self, view: View) {
        self.own().open(view);
    }

    /// Brings an open one to the front.
    pub fn show(&self, view: View) {
        self.own().show(view);
    }

    pub fn close_view(&self, view: View) {
        self.own().close_view(view);
    }
}

/// The views that can be opened. One that `is_started` has all of them, and
/// works in `folder`.
#[uniffi::export]
pub fn workspace_entries(is_started: bool, folder: &str) -> Vec<WorkspaceEntry> {
    let has = |view: &View| is_started || *view == View::Browser;
    let entry = |view: View| WorkspaceEntry {
        view,
        name: view.name().to_owned(),
        starts_group: view.starts_group(),
        note: vm::note(view, folder).map(str::to_owned),
    };
    View::LISTED.into_iter().filter(has).map(entry).collect()
}

#[uniffi::export]
pub fn workspace_view_name(view: View) -> String {
    view.name().to_owned()
}

/// What stands in the place of a view that the app doesn't have yet.
#[uniffi::export]
pub fn workspace_view_missing(view: View) -> String {
    view.missing()
}
