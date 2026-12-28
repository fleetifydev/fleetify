//! The workspace beside a chat: which of its views are open, and which is in
//! front (`stores/app-store.ts`, `workspace/panes/tabs.tsx`,
//! `workspace/panel-views.tsx`). One for all sessions, for as long as the app
//! runs.

pub mod browser;
pub mod changes;
pub mod files;
pub mod memories;
pub mod shells;
pub mod side_chat;
pub mod tasks;

use std::collections::HashMap;
use std::sync::Arc;

use crate::chat::{Subagent, SubagentStatus};

/// How many are open at most.
const MOST: usize = 6;

/// A view of the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "WorkspaceView")
)]
pub enum View {
    Changes,
    Browser,
    Files,
    Terminal,
    Tasks,
    Memories,
    SideChat,
    /// What an agent does that the chat's own started.
    Agent,
}

impl View {
    /// Those that can be opened from a list, in its order.
    pub const LISTED: [Self; 7] = [
        Self::Changes,
        Self::Browser,
        Self::Files,
        Self::Terminal,
        Self::Tasks,
        Self::Memories,
        Self::SideChat,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Changes => "Changes",
            Self::Browser => "Browser",
            Self::Files => "Files",
            Self::Terminal => "Terminal",
            Self::Tasks => "Tasks",
            Self::Memories => "Memories",
            Self::SideChat => "Side chat",
            Self::Agent => "Agent",
        }
    }

    /// In a list, a line is over it.
    pub fn starts_group(self) -> bool {
        matches!(self, Self::Files | Self::Tasks)
    }
}

/// What is said beside a view in a list: beside that of the files the name of
/// the folder, by its path, and beside the browser where its dev server is.
pub fn note(view: View, folder: &str, server: Option<&str>) -> Option<String> {
    match view {
        View::Files => {
            let folder = folder.trim_end_matches(['/', '\\']);
            let name = folder.rsplit(['/', '\\']).next()?;
            (!name.is_empty()).then(|| name.to_owned())
        }
        View::Browser => server.map(browser::host_of),
        _ => None,
    }
}

/// The views that are open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workspace {
    is_open: bool,
    views: Vec<View>,
    front: Option<View>,
    /// It has the sidebar's room too.
    is_wide: bool,
}

impl Workspace {
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn views(&self) -> &[View] {
        &self.views
    }

    /// The one that shows.
    pub fn front(&self) -> Option<View> {
        self.front.or(self.views.last().copied())
    }

    pub fn is_wide(&self) -> bool {
        self.is_open && self.is_wide
    }

    /// Shows it with the views that it had, or hides it. They go on meanwhile.
    pub fn toggle(&mut self) {
        self.is_open = !self.is_open;
        // It comes back beside the chat.
        self.is_wide = false;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.is_wide = false;
    }

    pub fn turn_wide(&mut self) {
        self.is_wide = !self.is_wide;
    }

    /// Opens a view in front of the others. One too many takes the last's place.
    pub fn open(&mut self, view: View) {
        if !self.views.contains(&view) {
            if self.views.len() >= MOST {
                self.views.pop();
            }
            self.views.push(view);
        }
        self.front = Some(view);
        self.is_open = true;
    }

    /// Brings an open one to the front.
    pub fn show(&mut self, view: View) {
        if self.views.contains(&view) {
            self.front = Some(view);
        }
    }

    /// Closes a view. The next one comes to the front, else the one before, and
    /// without any the workspace closes.
    pub fn close_view(&mut self, view: View) {
        let Some(at) = self.views.iter().position(|open| *open == view) else {
            return;
        };
        let was_front = self.front() == Some(view);
        self.views.remove(at);
        if was_front {
            let next = self.views.get(at).or(self.views.last());
            self.front = next.copied();
        }
        if self.views.is_empty() {
            self.close();
        }
    }
}

/// What is open beside the chats, and beside the agents that the user is inside
/// of on Fleet's map: each of those has views of its own (`useDetailsPanel` in
/// `fleet/cockpit.tsx`). So has each of several chats side by side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workspaces {
    chats: Workspace,
    agents: HashMap<String, Workspace>,
    inside: Option<Inside>,
    /// Those of the chats that are side by side, by their sessions.
    panes: HashMap<String, Workspace>,
    /// The one of them that the user is in.
    pane: Option<String>,
    /// The user wants none beside agents.
    is_shut_inside: bool,
}

/// The agent that the user is inside of.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Inside {
    session: String,
    /// Its page is there. On the way in it isn't yet, and on the way out no more.
    is_there: bool,
}

impl Workspaces {
    /// `is_shut_inside`: as the user left it, the last time inside of an agent.
    pub fn new(is_shut_inside: bool) -> Self {
        Self {
            is_shut_inside,
            ..Self::default()
        }
    }

    pub fn is_shut_inside(&self) -> bool {
        self.is_shut_inside
    }

    /// The session of the agent that the user is inside of, also on the way in and
    /// out.
    pub fn inside(&self) -> Option<&str> {
        self.inside.as_ref().map(|inside| &*inside.session)
    }

    /// What is beside the page that shows.
    pub fn now(&self) -> &Workspace {
        let agent = self.inside().and_then(|session| self.agents.get(session));
        let pane = self.pane.as_ref().filter(|_| self.inside.is_none());
        let pane = pane.and_then(|session| self.panes.get(session));
        agent.or(pane).unwrap_or(&self.chats)
    }

    /// What is beside the chat of `session`, or beside its agent.
    pub fn beside(&self, session: &str) -> &Workspace {
        let pane = self.panes.get(session).filter(|_| self.inside.is_none());
        pane.unwrap_or_else(|| self.now())
    }

    pub fn is_open_beside(&self, session: &str) -> bool {
        match self.panes.get(session) {
            Some(pane) if self.inside.is_none() => pane.is_open(),
            _ => self.is_open(),
        }
    }

    /// Whether several chats are side by side.
    pub fn is_split(&self) -> bool {
        self.pane.is_some()
    }

    /// The chats of these sessions are side by side, and the user is in that of
    /// `pane`. Nothing is open beside a new one.
    pub fn split(&mut self, sessions: &[String], pane: Option<&str>) {
        self.panes.retain(|session, _| sessions.contains(session));
        for session in sessions {
            self.panes.entry(session.clone()).or_default();
        }
        self.pane = pane.map(str::to_owned);
    }

    pub fn is_open(&self) -> bool {
        let is_there = self.inside.as_ref().is_none_or(|inside| inside.is_there);
        self.now().is_open() && is_there
    }

    /// Changes it. Whether something is another then.
    pub fn change(&mut self, change: impl FnOnce(&mut Workspace)) -> bool {
        let inside = self.inside.as_ref();
        let agent = inside.and_then(|inside| self.agents.get_mut(&inside.session));
        let pane = self.pane.as_ref().filter(|_| inside.is_none());
        let pane = pane.and_then(|session| self.panes.get_mut(session));
        let (is_inside, is_pane) = (agent.is_some(), pane.is_some());
        let now = agent.or(pane).unwrap_or(&mut self.chats);
        let before = now.clone();
        change(now);
        if is_inside {
            self.is_shut_inside = !now.is_open;
        }
        // Neither has room but its own.
        now.is_wide &= !is_inside && !is_pane;
        *now != before
    }

    /// Changes what is beside the chat of `session`, wherever the user is.
    pub fn change_beside(&mut self, session: &str, change: impl FnOnce(&mut Workspace)) -> bool {
        match self.panes.get_mut(session) {
            Some(pane) if self.inside.is_none() => {
                let before = pane.clone();
                change(pane);
                pane.is_wide = false;
                *pane != before
            }
            _ => self.change(change),
        }
    }

    /// The user is inside of the agent that works in this session, or inside of
    /// none. Its page `is_there` once the way in is over, and until the way out
    /// begins. Whether something is another then.
    pub fn follow(&mut self, session: Option<&str>, is_there: bool) -> bool {
        let next = session.map(|session| Inside {
            session: session.to_owned(),
            is_there,
        });
        if self.inside == next {
            return false;
        }
        if let Some(session) = session.filter(|session| self.inside() != Some(session)) {
            self.enter(session);
        }
        self.inside = next;
        true
    }

    fn enter(&mut self, session: &str) {
        let agent = self.agents.entry(session.to_owned()).or_default();
        if agent.views.is_empty() {
            // It begins with those that are open beside the chats.
            agent.views.clone_from(&self.chats.views);
            agent.front = self.chats.front;
            if agent.views.is_empty() {
                agent.views.push(View::Files);
            }
        }
        agent.is_open = !self.is_shut_inside;
    }

    /// Whether what a view has of a session goes on: the view is open beside the
    /// chats, or beside the agent that works in that session.
    pub fn keeps(&self, view: View, session: &str) -> bool {
        let own = [self.agents.get(session), self.panes.get(session)];
        let mut all = own.into_iter().flatten().chain([&self.chats]);
        all.any(|workspace| workspace.views.contains(&view))
    }

    /// Whether a view is open anywhere.
    pub fn has(&self, view: View) -> bool {
        let own = self.agents.values().chain(self.panes.values());
        let mut all = own.chain([&self.chats]);
        all.any(|workspace| workspace.views.contains(&view))
    }
}

/// The agent whose run shows: the one that was picked, else the newest that
/// works, else the newest.
pub fn agent_shown<'a>(
    agents: &'a [Arc<Subagent>],
    picked: Option<&str>,
) -> Option<&'a Arc<Subagent>> {
    let picked = agents.iter().find(|agent| Some(&*agent.id) == picked);
    let works = |agent: &&Arc<Subagent>| agent.status == SubagentStatus::Running;
    let newest =
        |agents: Vec<&'a Arc<Subagent>>| agents.into_iter().max_by_key(|agent| agent.started_at);
    picked
        .or_else(|| newest(agents.iter().filter(works).collect()))
        .or_else(|| newest(agents.iter().collect()))
}

/// How an agent's run stands, in a word.
pub fn word(status: SubagentStatus) -> &'static str {
    match status {
        SubagentStatus::Running => "Running",
        SubagentStatus::Completed => "Done",
        SubagentStatus::Failed => "Failed",
        SubagentStatus::Stopped => "Stopped",
    }
}
