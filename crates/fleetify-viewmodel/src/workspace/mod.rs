//! The workspace beside a chat: which of its views are open, and which is in
//! front (`stores/app-store.ts`, `workspace/panes/tabs.tsx`,
//! `workspace/panel-views.tsx`). One for all sessions, for as long as the app
//! runs.

pub mod changes;
pub mod files;
pub mod memories;
pub mod shells;
pub mod side_chat;
pub mod tasks;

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

    /// What stands in the place of one that the app doesn't have yet.
    pub fn missing(self) -> String {
        let is = match self {
            Self::Changes | Self::Files | Self::Tasks | Self::Memories => "aren't",
            Self::Browser | Self::Terminal | Self::SideChat | Self::Agent => "isn't",
        };
        format!("{} {is} here yet", self.name())
    }

    /// In a list, a line is over it.
    pub fn starts_group(self) -> bool {
        matches!(self, Self::Files | Self::Tasks)
    }
}

/// What is said beside a view in a list: the folder's name, by its path, beside
/// that of its files.
pub fn note(view: View, folder: &str) -> Option<&str> {
    let folder = folder.trim_end_matches(['/', '\\']);
    let name = folder.rsplit(['/', '\\']).next()?;
    (view == View::Files && !name.is_empty()).then_some(name)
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
