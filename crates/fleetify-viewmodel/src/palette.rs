//! The command palette: what it lists, and what is found in it
//! (`command-palette.tsx`).

use std::sync::Arc;

use fleetify_client::protocol::Session;

use crate::js;
use crate::navigation::Page;
use crate::sessions::list::folder_name;

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    /// Opens the session with this ID.
    Open(String),
    /// Asks for a task for it.
    Task(String),
    Stop(String),
    Go(Page),
    Library,
    Settings,
    New,
    /// Shows Fleet as its map, or else as its chat.
    Fleet {
        as_map: bool,
    },
    Sidebar,
    Theme,
    /// Has Fleet go on without asking, or no longer.
    Auto(bool),
    /// Stops these sessions.
    StopAll(Vec<String>),
}

impl Does {
    /// What only the row that does this has, whatever else is listed.
    pub fn key(&self) -> String {
        match self {
            // Which ones run changes.
            Self::StopAll(_) => "stop all".to_owned(),
            does => format!("{does:?}"),
        }
    }
}

/// A row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub does: Does,
    /// The heading that it is under.
    pub section: &'static str,
    pub title: String,
    pub about: String,
    /// How the session stands that it opens.
    pub status: Option<String>,
    pub is_danger: bool,
    /// It is listed only once something is typed.
    is_searched: bool,
}

/// What the rows depend on.
pub struct Standing<'a> {
    /// The sessions that can be gone to, without Fleet's own.
    pub agents: Vec<&'a Arc<Session>>,
    /// Whether Fleet shows as its map.
    pub is_map: bool,
    pub is_auto: bool,
    /// The name of the theme that was picked.
    pub theme: &'a str,
}

fn waits(session: &Session) -> bool {
    matches!(&*session.status, "waiting" | "error")
}

/// Every row there is.
pub fn commands(standing: &Standing) -> Vec<Command> {
    let row = |does, section, title: &str, about: &str| Command {
        does,
        section,
        title: title.to_owned(),
        about: about.to_owned(),
        status: None,
        is_danger: false,
        is_searched: false,
    };
    let agents = &standing.agents;
    let named = |session: &Session| match &*session.title {
        "" => "Session".to_owned(),
        title => title.to_owned(),
    };
    let open = |session: &Session| {
        let branch = session.worktree_branch.as_deref().unwrap_or_default();
        let places = [folder_name(&session.project_path), branch];
        let places: Vec<_> = places.into_iter().filter(|at| !at.is_empty()).collect();
        let section = if waits(session) {
            "Waiting on you"
        } else {
            "Sessions"
        };
        let does = Does::Open(session.id.clone());
        Command {
            status: Some(session.status.clone()),
            ..row(does, section, &named(session), &places.join(" · "))
        }
    };
    let (waiting, others): (Vec<&Session>, Vec<_>) =
        agents.iter().map(|one| &***one).partition(|one| waits(one));
    let mut all: Vec<_> = waiting.into_iter().chain(others).map(open).collect();
    for session in agents {
        let (id, name) = (&session.id, named(session));
        all.push(Command {
            is_searched: true,
            ..row(
                Does::Task(id.clone()),
                "Agents",
                &format!("Send a task to {name}…"),
                "Straight to this agent",
            )
        });
        if session.status == "running" {
            all.push(Command {
                is_searched: true,
                is_danger: true,
                ..row(
                    Does::Stop(id.clone()),
                    "Agents",
                    &format!("Stop {name}"),
                    "Abort what it's running",
                )
            });
        }
    }
    let go = |page, title| row(Does::Go(page), "Go to", title, "");
    all.extend([
        go(Page::Fleet, "Fleet"),
        go(Page::Routines, "Routines"),
        go(Page::Plugins, "Plugins"),
        row(Does::Library, "Go to", "Library", ""),
        row(Does::Settings, "Go to", "Settings", ""),
        row(
            Does::New,
            "Create",
            "New session",
            "Start an agent on a task",
        ),
    ]);
    let (title, about) = if standing.is_map {
        ("Chat view", "Talk to Fleet without the map")
    } else {
        ("Map view", "See the fleet as a map")
    };
    let as_map = !standing.is_map;
    let theme = format!("Now {} · System → Light → Dark", standing.theme);
    let auto = if standing.is_auto {
        "Turn off Auto mode"
    } else {
        "Turn on Auto mode"
    };
    all.extend([
        row(Does::Fleet { as_map }, "View", title, about),
        row(Does::Sidebar, "View", "Toggle sidebar", ""),
        row(Does::Theme, "View", "Switch theme", &theme),
        row(
            Does::Auto(!standing.is_auto),
            "Fleet",
            auto,
            "Fleet takes incoming tasks on its own",
        ),
    ]);
    let running = agents.iter().filter(|one| one.status == "running");
    let running: Vec<_> = running.map(|one| one.id.clone()).collect();
    if !running.is_empty() {
        let about = format!("{} running", running.len());
        all.push(Command {
            is_danger: true,
            ..row(Does::StopAll(running), "Fleet", "Stop all agents", &about)
        });
    }
    all
}

/// The row that the keyboard is on. It stays on its command while the list
/// changes. Once that is gone, there is none until the user picks again.
#[derive(Debug, Clone, Default)]
pub struct Picked {
    at: usize,
    lit: Option<Does>,
}

impl Picked {
    /// Where the picked row is. At first it is the first one.
    pub fn place(&self, rows: &[Command]) -> Option<usize> {
        let Some(lit) = &self.lit else {
            return (!rows.is_empty()).then_some(0);
        };
        let lit = lit.key();
        rows.iter().position(|row| row.does.key() == lit)
    }

    /// Keeps to the row that it is on, now that these are listed. Returns where
    /// that is.
    pub fn settle(&mut self, rows: &[Command]) -> Option<usize> {
        let at = self.place(rows)?;
        self.pick(at, rows);
        Some(at)
    }

    pub fn pick(&mut self, at: usize, rows: &[Command]) {
        self.at = at;
        self.lit = rows.get(at).map(|row| row.does.clone());
    }

    /// Goes to the next row, or to the one before.
    pub fn step(&mut self, down: bool, rows: &[Command]) {
        let last = rows.len().saturating_sub(1);
        let at = match (self.place(rows), down) {
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
            // The row that took its place is the next one.
            (None, true) => self.at.min(last),
            (None, false) => self.at.saturating_sub(1).min(last),
        };
        self.pick(at, rows);
    }
}

/// Whether `text` has all of `query`, or at least its letters in order.
fn answers(text: &str, query: &str) -> bool {
    let (text, query) = (text.to_lowercase(), query.to_lowercase());
    let mut left = query.chars().peekable();
    text.contains(&query) || {
        for letter in text.chars() {
            left.next_if_eq(&letter);
        }
        left.peek().is_none()
    }
}

/// The rows for what is typed, in their order.
pub fn matching(query: &str, all: Vec<Command>) -> Vec<Command> {
    let is_empty = js::trim(query).is_empty();
    let is_shown = |command: &Command| {
        if is_empty {
            !command.is_searched
        } else {
            answers(&command.title, query) || answers(&command.about, query)
        }
    };
    all.into_iter().filter(is_shown).collect()
}
