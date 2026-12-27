//! What the window says of the sessions beyond their rows.

use std::future::poll_fn;
use std::sync::{Mutex, PoisonError};
use std::task::Poll;

use fleetify_client::protocol::Session;
use fleetify_host::session_removal::{is_terminal_linked, worktree_to_stash};
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::fleet::on_map;
use fleetify_viewmodel::fleet::panel::is_running;
use fleetify_viewmodel::fleet::text::offered_name;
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
    /// This app runs a turn on it.
    pub is_running: bool,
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
            is_running: is_running(session),
            folder: is_here.then_some(folder),
            project_path: session.project_path.clone(),
            project: folder_tail(&session.project_path),
            branch: filled(&session.worktree_branch),
            model: filled(&session.model_name).map(|model| offered_name(&model)),
            deletion,
        }
    }
}

/// What the sidebar says of all the agents together.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetActivity {
    /// How many there are, whatever the list is searched for.
    pub agents: usize,
    /// One of them works.
    pub is_working: bool,
    /// The sessions that wait for the user's word, listed or not.
    pub waiting: Vec<String>,
    /// Fleet's map has something to show.
    pub is_on_map: bool,
    /// This build has Fleet, as far as is known.
    pub has_fleet: bool,
}

fn activity(sessions: &SessionListVm, agents: &AgentsVm) -> FleetActivity {
    let list = sessions.list().snapshot();
    let all = sessions.sessions().snapshot().0;
    let is_agent = |session: &Session| {
        !is_studio_tool(&session.tool)
            && !list.options.hidden.contains(&session.id)
            && list.fleet.as_deref() != Some(&*session.id)
    };
    let is_on_map = on_map(&all, &list).next().is_some();
    FleetActivity {
        agents: all.iter().filter(|session| is_agent(session)).count(),
        is_working: all
            .iter()
            .any(|session| matches!(&*session.status, "running" | "starting")),
        waiting: {
            let waits = all.iter().filter(|session| session.status == "waiting");
            waits.map(|session| session.id.clone()).collect()
        },
        is_on_map,
        has_fleet: agents.lineup().snapshot().features.fleet,
    }
}

/// One subscriber's updates of what the agents do. Each comes whole.
#[derive(uniffi::Object)]
pub struct FleetActivityUpdates {
    vm: SessionListVm,
    agents: AgentsVm,
    lineup: Updates<Lineup>,
    list: Updates<SessionList>,
    sessions: Updates<Sessions>,
    told: Mutex<Option<FleetActivity>>,
}

impl FleetActivityUpdates {
    pub(crate) fn of(vm: SessionListVm, agents: AgentsVm) -> Self {
        Self {
            lineup: Updates::of(agents.lineup()),
            agents,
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
            let has_changed = poll_fn(|cx| {
                let drained = [
                    self.list.drain(cx),
                    self.sessions.drain(cx),
                    self.lineup.drain(cx),
                ];
                if drained.contains(&None) {
                    Poll::Ready(false)
                } else if drained.contains(&Some(true)) {
                    Poll::Ready(true)
                } else {
                    Poll::Pending
                }
            });
            if !has_changed.await {
                return None;
            }
            let now = activity(&self.vm, &self.agents);
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.list.close();
        self.sessions.close();
        self.lineup.close();
    }
}
