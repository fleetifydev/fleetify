//! The session list.

use std::future::Future;
use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_host::session_removal::{self, Removal};
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::observe::{ListChange, Update};
use fleetify_viewmodel::sessions::list::{Entry, GroupBy, ListOptions, Row, SortBy};
use fleetify_viewmodel::sessions::order::Place;
use fleetify_viewmodel::sessions::{self as vm, CommandError, SessionListVm};
use tokio::runtime::Handle;

use crate::facts::{FleetActivityUpdates, SessionFacts};
use crate::updates::Updates;

/// The list of sessions, and what the user does with it and with them. A
/// command returns at once, and what it did comes with the updates; one that
/// was refused is in the log.
#[derive(uniffi::Object)]
pub struct SessionList {
    vm: SessionListVm,
    agents: AgentsVm,
    runtime: Handle,
}

impl SessionList {
    pub(crate) fn new(vm: SessionListVm, agents: AgentsVm, runtime: Handle) -> Self {
        Self {
            vm,
            agents,
            runtime,
        }
    }

    pub(crate) fn find(&self, id: &str) -> Option<Arc<Session>> {
        let sessions = self.vm.sessions().snapshot().0;
        sessions.iter().find(|session| session.id == id).cloned()
    }

    /// Waits for a command, only to note that it was refused.
    fn note(
        &self,
        what: &'static str,
        outcome: impl Future<Output = Result<(), CommandError>> + Send + 'static,
    ) {
        self.runtime.spawn(async move {
            if let Err(error) = outcome.await {
                tracing::warn!(%error, "couldn't {what} a session");
            }
        });
    }
}

#[uniffi::export]
impl SessionList {
    /// Gets every update from now on, the first of them the whole list.
    pub fn subscribe(&self) -> Arc<SessionListUpdates> {
        Arc::new(SessionListUpdates(Updates::of(self.vm.list())))
    }

    /// Gets what all the agents do together, now and whenever it changes.
    pub fn subscribe_activity(&self) -> Arc<FleetActivityUpdates> {
        let agents = self.agents.clone();
        Arc::new(FleetActivityUpdates::of(self.vm.clone(), agents))
    }

    /// What is known of a session now, listed or not.
    pub fn facts(&self, session_id: String) -> Option<SessionFacts> {
        self.find(&session_id).map(|session| (&*session).into())
    }

    /// Stops all agents that work on this computer, but for Fleet's own.
    pub fn stop_everything(&self) {
        let fleet = self.vm.list().snapshot().fleet.clone();
        for session in self.vm.sessions().snapshot().0.iter() {
            let is_live = matches!(&*session.status, "running" | "waiting" | "starting");
            if is_live && fleet.as_deref() != Some(&*session.id) {
                self.note("stop", self.vm.stop(&session.id));
            }
        }
    }

    /// The session that the shortcut with this digit opens, from 1.
    pub fn by_shortcut(&self, digit: u8) -> Option<String> {
        let list = self.vm.list().snapshot();
        list.entries.iter().find_map(|entry| match &**entry {
            Entry::Session(row) if row.shortcut == Some(digit) => Some(row.id.clone()),
            _ => None,
        })
    }

    pub fn sort_by(&self, sort_by: SortBy) {
        self.vm.sort_by(sort_by);
    }

    pub fn group_by(&self, group_by: GroupBy) {
        self.vm.group_by(group_by);
    }

    /// Folds a heading's rows away, or shows them.
    pub fn fold_group(&self, name: String, folded: bool) {
        self.vm.fold_group(&name, folded);
    }

    /// Folds away the rows of every heading there is, or shows them all.
    pub fn fold_all_groups(&self, folded: bool) {
        self.vm.fold_all_groups(folded);
    }

    /// Folds away the rows nested under a session, or shows them.
    pub fn fold_nest(&self, session_id: String, folded: bool) {
        self.vm.fold_nest(&session_id, folded);
    }

    /// Whether dropping `dragged`'s row on `target`'s does anything.
    pub fn can_drop(&self, dragged: String, target: String) -> bool {
        self.vm.list().snapshot().can_drop(&dragged, &target)
    }

    /// Carries out dropping `dragged`'s row on `target`'s.
    pub fn drop_on(&self, dragged: String, target: String) {
        self.note("move", self.vm.drop_on(&dragged, &target));
    }

    pub fn pin(&self, session_id: String, pinned: bool) {
        self.note("pin", self.vm.pin(&session_id, pinned));
    }

    pub fn rename(&self, session_id: String, title: String) {
        self.note("rename", self.vm.rename(&session_id, &title));
    }

    /// Takes a session off the list. The backend keeps it.
    pub fn archive(&self, session_id: String) {
        self.note("archive", self.vm.archive(&session_id));
    }

    /// Ends a session's turn and its agent's process.
    pub fn stop(&self, session_id: String) {
        self.note("stop", self.vm.stop(&session_id));
    }

    /// Ends a session's agent, for a new one with the next message.
    pub fn restart(&self, session_id: String) {
        self.note("restart", self.vm.restart(&session_id));
    }

    /// As `restart`, and the agent starts a new conversation. The app asks the
    /// user first.
    pub fn reset(&self, session_id: String) {
        self.note("reset", self.vm.reset(&session_id));
    }

    /// Makes a copy of a session, and gives its ID. Nothing if that didn't
    /// work.
    pub async fn fork(&self, session_id: String) -> Option<String> {
        let copy = self.runtime.spawn(self.vm.fork(&session_id));
        match copy.await {
            Ok(Ok(copy)) => {
                let id = copy.id.clone();
                // It can be opened before the backend tells of it.
                self.vm.add(copy);
                Some(id)
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "couldn't fork a session");
                None
            }
            Err(error) => {
                tracing::error!(%error, "a fork ended");
                None
            }
        }
    }

    /// Removes a session for good, what its worktree holds uncommitted saved
    /// first. The app asks the user before. Nothing if the session is gone
    /// already.
    pub async fn delete(&self, session_id: String) -> Option<SessionRemoval> {
        let session = self.find(&session_id)?;
        let vm = self.vm.clone();
        let removed = self
            .runtime
            .spawn(async move { session_removal::delete(&vm, &session).await });
        removed.await.ok().map(Into::into)
    }

    /// Removes these sessions for good, and saves nothing of what is
    /// uncommitted in their worktrees. The app asks the user first.
    pub fn delete_all(&self, session_ids: Vec<String>) {
        for id in session_ids {
            self.note("delete", self.vm.delete(&id));
        }
    }
}

/// What the agent of a row is at, or what it said last, without the words that
/// stand in for it.
#[uniffi::export]
pub fn detail_of(row: Row) -> Option<String> {
    row.detail().map(str::to_owned)
}

/// What came of deleting a session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SessionRemoval {
    /// It is gone.
    Removed,
    /// It is gone, and what its worktree held uncommitted is in this stash.
    Stashed { stash: String, message: String },
    /// It is as it was: what is uncommitted couldn't be kept, and why.
    Kept { why: String },
}

impl From<Removal> for SessionRemoval {
    fn from(removal: Removal) -> Self {
        match removal {
            Removal::Removed => Self::Removed,
            Removal::Stashed { stash, message } => Self::Stashed { stash, message },
            Removal::Kept { why } => Self::Kept { why },
        }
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

/// The session list at one moment.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SessionListState {
    pub entries: Vec<Entry>,
    /// The sessions in the list, folded away or not, in its order.
    pub listed: Vec<String>,
    pub options: SessionListOptions,
    /// The backend has answered once. Until then an empty list says nothing.
    pub loaded: bool,
    /// Why the list may be old, if it may.
    pub trouble: Option<String>,
}

/// How the user has set the list up.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionListOptions {
    pub sort_by: SortBy,
    pub group_by: GroupBy,
    /// Some heading is folded shut.
    pub has_folded_groups: bool,
}

impl From<&ListOptions> for SessionListOptions {
    fn from(options: &ListOptions) -> Self {
        Self {
            sort_by: options.sort_by,
            group_by: options.group_by,
            has_folded_groups: !options.folded_groups.is_empty(),
        }
    }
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
    /// The sessions in the list are these now.
    Listed {
        listed: Vec<String>,
    },
    Options {
        options: SessionListOptions,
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
            listed: ids(&list.places),
            options: (&*list.options).into(),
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
        Change::Places(places) => SessionListChange::Listed {
            listed: ids(&places),
        },
        Change::Options(options) => SessionListChange::Options {
            options: (&*options).into(),
        },
        Change::Fleet(_) => return None,
    })
}

fn ids(places: &[Place]) -> Vec<String> {
    places.iter().map(|place| place.id.clone()).collect()
}

fn owned(entries: &[Arc<Entry>]) -> Vec<Entry> {
    entries.iter().map(|entry| Entry::clone(entry)).collect()
}
