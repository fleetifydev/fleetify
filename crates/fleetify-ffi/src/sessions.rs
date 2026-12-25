//! The session list.

use std::sync::Arc;

use fleetify_viewmodel::observe::{ListChange, Update};
use fleetify_viewmodel::sessions::list::Entry;
use fleetify_viewmodel::sessions::{self as vm, SessionListVm};

use crate::updates::Updates;

/// The list of sessions.
#[derive(uniffi::Object)]
pub struct SessionList(SessionListVm);

impl SessionList {
    pub(crate) fn new(vm: SessionListVm) -> Self {
        Self(vm)
    }
}

#[uniffi::export]
impl SessionList {
    /// Gets every update from now on, the first of them the whole list.
    pub fn subscribe(&self) -> Arc<SessionListUpdates> {
        Arc::new(SessionListUpdates(Updates::of(self.0.list())))
    }
}

/// One subscriber's updates of the session list.
#[derive(uniffi::Object)]
pub struct SessionListUpdates(Updates<vm::SessionList>);

#[uniffi::export]
impl SessionListUpdates {
    /// The next update, or nothing once the core has ended or this is closed.
    /// One caller at a time.
    pub async fn next(&self) -> Option<SessionListUpdate> {
        self.0.next().await.map(Into::into)
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.0.close();
    }
}

/// What a subscriber gets.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SessionListUpdate {
    /// All there is to show, at revision `rev`: the first update, and one after
    /// others were dropped.
    Reset { rev: u64, list: SessionListState },
    /// What turns the list of `rev - 1` into the one of `rev`, in the order to
    /// apply it. Empty when something changed that isn't told here.
    Changes {
        rev: u64,
        changes: Vec<SessionListChange>,
    },
}

/// The session list at one moment. How the user has set the list up, and where
/// a row may be dropped, come with the screen that needs them.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SessionListState {
    pub entries: Vec<Entry>,
    /// The backend has answered once. Until then an empty list says nothing.
    pub loaded: bool,
    /// Why the list may be old, if it may.
    pub trouble: Option<String>,
}

/// One change of the session list, its places as they are when it is applied.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SessionListChange {
    /// `entries` take the place of the `removed` entries from `at` on.
    Spliced {
        at: usize,
        removed: usize,
        entries: Vec<Entry>,
    },
    /// The entry at `from` goes to `to`, its place once it was taken out.
    Moved {
        from: usize,
        to: usize,
    },
    /// The entry at `at` is the same one, with something new to it.
    Updated {
        at: usize,
        entry: Entry,
    },
    /// The backend has answered for the first time.
    Loaded,
    Trouble {
        message: Option<String>,
    },
}

impl From<Update<vm::SessionList>> for SessionListUpdate {
    fn from(update: Update<vm::SessionList>) -> Self {
        match update {
            Update::Reset { rev, snapshot } => Self::Reset {
                rev,
                list: snapshot.into(),
            },
            Update::Changes { rev, changes } => Self::Changes {
                rev,
                changes: changes.into_iter().filter_map(shown_change).collect(),
            },
        }
    }
}

impl From<vm::SessionList> for SessionListState {
    fn from(list: vm::SessionList) -> Self {
        Self {
            entries: owned(&list.entries),
            loaded: list.loaded,
            trouble: list.trouble.as_deref().map(str::to_owned),
        }
    }
}

/// `change` as Swift gets it, if it is one that shows.
fn shown_change(change: vm::SessionListChange) -> Option<SessionListChange> {
    use vm::SessionListChange as Change;
    Some(match change {
        Change::Entries(ListChange::Spliced { at, removed, items }) => SessionListChange::Spliced {
            at,
            removed,
            entries: owned(&items),
        },
        Change::Entries(ListChange::Moved { from, to }) => SessionListChange::Moved { from, to },
        Change::Entries(ListChange::Updated { at, item }) => SessionListChange::Updated {
            at,
            entry: Entry::clone(&item),
        },
        Change::Loaded => SessionListChange::Loaded,
        Change::Trouble(message) => SessionListChange::Trouble {
            message: message.as_deref().map(str::to_owned),
        },
        Change::Places(_) | Change::Options(_) | Change::Fleet(_) => return None,
    })
}

fn owned(entries: &[Arc<Entry>]) -> Vec<Entry> {
    entries.iter().map(|entry| Entry::clone(entry)).collect()
}
