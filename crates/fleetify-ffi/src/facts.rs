//! What the window says of the sessions beyond their rows.

use std::future::poll_fn;
use std::sync::{Mutex, PoisonError};
use std::task::Poll;

use fleetify_client::protocol::Session;
use fleetify_host::session_removal::{is_terminal_linked, worktree_to_stash};
use fleetify_viewmodel::sessions::list::{folder_tail, is_studio_tool};
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};

use crate::updates::Updates;

/// What a session's card, its menu and the questions about it need to know.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionFacts {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    /// It has a turn to stop, or starts.
    pub is_active: bool,
    /// The folder it works in, if that is on this machine.
    pub folder: Option<String>,
    pub project_path: String,
    /// The last two parts of its project's path.
    pub project: String,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub deletion: SessionDeletion,
}

/// What deleting a session takes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionDeletion {
    /// The session and its messages.
    Session,
    /// Its worktree too. What isn't committed there goes to a git stash first.
    Worktree,
    /// Its worktree stays: a terminal may be using it.
    KeepsWorktree,
}

impl From<&Session> for SessionFacts {
    fn from(session: &Session) -> Self {
        let filled = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
        let worktree = filled(&session.worktree_path);
        let deletion = if worktree_to_stash(session).is_some() {
            SessionDeletion::Worktree
        } else if worktree.is_some() && is_terminal_linked(session) {
            SessionDeletion::KeepsWorktree
        } else {
            SessionDeletion::Session
        };
        let folder = worktree.unwrap_or_else(|| session.project_path.clone());
        let is_here = session.exec_mode != "ssh" && !folder.is_empty();
        Self {
            id: session.id.clone(),
            title: session.title.clone(),
            pinned: session.pinned,
            is_active: matches!(&*session.status, "running" | "waiting" | "starting"),
            folder: is_here.then_some(folder),
            project_path: session.project_path.clone(),
            project: folder_tail(&session.project_path),
            branch: filled(&session.worktree_branch),
            model: filled(&session.model_name),
            deletion,
        }
    }
}

/// What the sidebar says of all the agents together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FleetActivity {
    /// How many there are, whatever the list is searched for.
    pub agents: usize,
    /// One of them works.
    pub is_working: bool,
}

fn activity(sessions: &SessionListVm) -> FleetActivity {
    let list = sessions.list().snapshot();
    let all = sessions.sessions().snapshot().0;
    let is_agent = |session: &Session| {
        !is_studio_tool(&session.tool)
            && !list.options.hidden.contains(&session.id)
            && list.fleet.as_deref() != Some(&*session.id)
    };
    FleetActivity {
        agents: all.iter().filter(|session| is_agent(session)).count(),
        is_working: all
            .iter()
            .any(|session| matches!(&*session.status, "running" | "starting")),
    }
}

/// One subscriber's updates of what the agents do. Each comes whole.
#[derive(uniffi::Object)]
pub struct FleetActivityUpdates {
    vm: SessionListVm,
    list: Updates<SessionList>,
    sessions: Updates<Sessions>,
    told: Mutex<Option<FleetActivity>>,
}

impl FleetActivityUpdates {
    pub(crate) fn of(vm: SessionListVm) -> Self {
        Self {
            list: Updates::of(vm.list()),
            sessions: Updates::of(vm.sessions()),
            vm,
            told: Mutex::new(None),
        }
    }
}

#[uniffi::export]
impl FleetActivityUpdates {
    /// What the agents do once that is new, at first at once. Nothing once the
    /// core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> Option<FleetActivity> {
        loop {
            // The one says which session is Fleet's own, and may come after
            // the other.
            let has_changed =
                poll_fn(
                    |cx| match (self.list.poll_next(cx), self.sessions.poll_next(cx)) {
                        (Poll::Ready(None), _) | (_, Poll::Ready(None)) => Poll::Ready(false),
                        (Poll::Pending, Poll::Pending) => Poll::Pending,
                        _ => Poll::Ready(true),
                    },
                );
            if !has_changed.await {
                return None;
            }
            let now = activity(&self.vm);
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            if told.replace(now) != Some(now) {
                return Some(now);
            }
        }
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.list.close();
        self.sessions.close();
    }
}
