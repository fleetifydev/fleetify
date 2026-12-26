//! What the user writes to Fleet itself: what goes with the message, the
//! orders it may be, and who can be mentioned in it (`handleStaffSend` in
//! `chat/chat-view.tsx`).

use std::collections::HashSet;
use std::sync::LazyLock;

use fleetify_client::protocol::{FleetTurn, RosterSession, Session, SessionElsewhere};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::js;
use crate::sessions::list::folder_name;

/// The title of the session behind Fleet's own chat.
pub const FLEET_TITLE: &str = "Staff Agent";

/// How much Fleet does with a message on its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FleetMode {
    #[default]
    Manual,
    RefineOnly,
    Copilot,
    Auto,
}

impl FleetMode {
    pub const ALL: [Self; 4] = [Self::Manual, Self::RefineOnly, Self::Copilot, Self::Auto];

    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::RefineOnly => "Refine only",
            Self::Copilot => "Co-pilot",
            Self::Auto => "Auto",
        }
    }

    /// What it means, in a few words.
    pub fn about(self) -> &'static str {
        match self {
            Self::Manual => "Fleet off",
            Self::RefineOnly => "rewrite on send",
            Self::Copilot => "refine + decision card",
            Self::Auto => "refine + auto-continue",
        }
    }

    /// Whether Fleet makes a plan of a message first.
    pub fn plans(self) -> bool {
        matches!(self, Self::Copilot | Self::Auto)
    }
}

/// Who a message goes to that isn't for Fleet itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub ids: Vec<String>,
    pub label: String,
}

impl Target {
    /// Those picked on the map.
    pub fn picked(ids: Vec<String>) -> Self {
        let label = format!("{} agents", ids.len());
        Self { ids, label }
    }

    /// The selected one.
    pub fn session(session: &Session) -> Self {
        let label = match &*session.title {
            "" => "this agent",
            title => title,
        };
        Self {
            ids: vec![session.id.clone()],
            label: label.to_owned(),
        }
    }

    /// All that work.
    pub fn working(ids: Vec<String>) -> Self {
        let label = format!("every working agent ({})", ids.len());
        Self { ids, label }
    }
}

/// What the empty composer says under the map.
pub fn invites(target: Option<&Target>, is_hub_selected: bool, mode: FleetMode) -> String {
    let says = match (target, mode) {
        (Some(target), _) => return format!("Message {}…", target.label),
        _ if is_hub_selected => {
            "Tell Fleet what to do: start a session, hand off a task, check on an agent…"
        }
        (_, FleetMode::Auto) => {
            "Describe a goal — Fleet plans and dispatches it across your agents…"
        }
        (_, FleetMode::Copilot) => {
            "Describe a goal — Fleet plans it across your agents for you to approve…"
        }
        _ => "Ask anything…  @ to target a specific agent",
    };
    says.to_owned()
}

/// Whether Fleet may give work to a session: not to one that is open in
/// another app, or was only found there.
pub fn is_in_roster(session: &Session) -> bool {
    let is_found = matches!(session.origin.as_deref(), Some("cli" | "claude-bg"));
    !is_elsewhere(session) && !(is_found && session.adopted_at.is_none())
}

pub(super) fn is_elsewhere(session: &Session) -> bool {
    let place = session.external_where.as_deref();
    place.is_some_and(|place| !place.is_empty())
}

/// What goes with a message to Fleet: the `sessions` of its agents as they
/// are now. The backend leaves out those in other apps while the user keeps
/// them from Fleet.
pub fn fleet_turn<'a>(sessions: impl Iterator<Item = &'a Session>, auto_mode: bool) -> FleetTurn {
    let mut turn = FleetTurn {
        auto_mode,
        ..FleetTurn::default()
    };
    for session in sessions.filter(|session| session.archived_at.is_none()) {
        if is_in_roster(session) {
            turn.roster.push(in_roster(session));
        }
        if is_elsewhere(session) {
            turn.elsewhere.push(elsewhere(session));
        }
    }
    turn
}

fn in_roster(session: &Session) -> RosterSession {
    let or = |text: &str, other: &str| match text {
        "" => other.to_owned(),
        text => text.to_owned(),
    };
    RosterSession {
        title: session.title.clone(),
        id: session.id.clone(),
        project: or(folder_name(&session.project_path), "none"),
        status: or(&session.status, "idle"),
    }
}

pub(super) fn elsewhere(session: &Session) -> SessionElsewhere {
    let state = match session.external_state.as_deref() {
        Some("needs_you") => "waiting",
        Some("working") => "working",
        _ => "idle",
    };
    let used = session.last_message_at.as_ref();
    let used = used.or(session.last_accessed.as_ref());
    SessionElsewhere {
        id: session.id.clone(),
        tool: session.tool.clone(),
        title: session.title.clone(),
        project_path: session.project_path.clone(),
        state: state.to_owned(),
        where_open: session.external_where.clone().unwrap_or_default(),
        last_activity: Some(used.unwrap_or(&session.created_at).clone()),
    }
}

/// A message to Fleet that the app carries out itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FleetOrder {
    /// Opens a new session.
    New,
    /// Tells what every agent does.
    Status,
    /// Stops the agent of this name, or all.
    Stop(Option<String>),
    /// Restarts the agent of this name.
    Restart(Option<String>),
}

impl FleetOrder {
    pub fn read(text: &str) -> Option<Self> {
        static STOP: LazyLock<Regex> = LazyLock::new(|| {
            let stop = r"^(?i)/stop[\s\u{feff}]*(all|@[^\s\u{feff}]+)?$";
            Regex::new(stop).expect("the pattern is well formed")
        });
        static RESTART: LazyLock<Regex> = LazyLock::new(|| {
            let restart = r"^(?i)/restart[\s\u{feff}]*(@[^\s\u{feff}]+)?$";
            Regex::new(restart).expect("the pattern is well formed")
        });
        let text = js::trim(text);
        let named = |found: &regex::Captures| {
            let name = found.get(1)?.as_str().to_lowercase();
            (name != "all").then(|| name.replacen('@', "", 1))
        };
        match text {
            "/new" => Some(Self::New),
            "/status" => Some(Self::Status),
            _ => STOP
                .captures(text)
                .map(|found| Self::Stop(named(&found)))
                .or_else(|| {
                    let found = RESTART.captures(text)?;
                    Some(Self::Restart(named(&found)))
                }),
        }
    }

    /// The agents it is for, of all there are.
    pub fn agents<'a>(&self, agents: impl Iterator<Item = &'a Session>) -> Vec<&'a Session> {
        let is_named = |session: &&Session, name: &str| session.title.to_lowercase() == *name;
        match self {
            Self::Stop(None) => agents
                .filter(|session| matches!(&*session.status, "running" | "starting" | "waiting"))
                .collect(),
            Self::Stop(Some(name)) | Self::Restart(Some(name)) => {
                agents.filter(|session| is_named(session, name)).collect()
            }
            Self::New | Self::Status | Self::Restart(None) => Vec::new(),
        }
    }

    /// What Fleet's chat says to it. `agents` are those it is for, and for
    /// [`Status`](Self::Status) all there are.
    pub fn reply(&self, agents: &[&Session]) -> String {
        let titles = || {
            let titles: Vec<_> = agents.iter().map(|session| &*session.title).collect();
            titles.join(", ")
        };
        match self {
            Self::New => String::new(),
            Self::Status if agents.is_empty() => "Fleet Status\n\nNo agents running.".to_owned(),
            Self::Status => {
                let lines = agents.iter().map(|session| {
                    let sign = if session.status == "running" {
                        "●"
                    } else {
                        "○"
                    };
                    format!("{sign} {} — {}", session.title, session.status)
                });
                let lines: Vec<_> = lines.collect();
                format!("Fleet Status\n\n{}", lines.join("\n"))
            }
            Self::Stop(_) if agents.is_empty() => "No matching running agents found.".to_owned(),
            Self::Stop(_) => format!("Stopped: {}", titles()),
            Self::Restart(None) => "Usage: /restart @agentName".to_owned(),
            Self::Restart(Some(name)) if agents.is_empty() => {
                format!("No agent named \"{name}\" found.")
            }
            Self::Restart(Some(_)) => format!("Restarted: {}", titles()),
        }
    }
}

/// What a message to Fleet says to every agent as well, if it does.
pub fn to_everyone(text: &str) -> Option<&str> {
    static EVERYONE: LazyLock<Regex> = LazyLock::new(|| {
        let everyone = r"(?i)(?-u:\b)all agents(?-u:\b)|tüm agentlar|hepsi(?-u:\b)|everyone(?-u:\b)|herkese(?-u:\b)";
        Regex::new(everyone).expect("the pattern is well formed")
    });
    if let Some(said) = js::trim(text).strip_prefix("/broadcast") {
        return Some(js::trim(said));
    }
    EVERYONE.is_match(text).then_some(text)
}

/// Who or what can be mentioned in a message to Fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mention {
    Agent {
        id: String,
        name: String,
        /// Its folder's name. Empty without a folder.
        folder: String,
        status: String,
    },
    Folder {
        name: String,
        path: String,
    },
}

impl Mention {
    pub fn name(&self) -> &str {
        match self {
            Self::Agent { name, .. } | Self::Folder { name, .. } => name,
        }
    }

    /// The agents of `sessions`, and each folder they work in, whose names
    /// have `typed` in them.
    pub fn all<'a>(sessions: impl Iterator<Item = &'a Session>, typed: &str) -> Vec<Self> {
        let typed = typed.to_lowercase();
        let (mut agents, mut folders) = (Vec::new(), Vec::new());
        let mut seen = HashSet::new();
        for session in sessions {
            let folder = folder_name(&session.project_path);
            agents.push(Self::Agent {
                id: session.id.clone(),
                name: session.title.clone(),
                folder: folder.to_owned(),
                status: session.status.clone(),
            });
            let path = &session.project_path;
            if !path.is_empty() && seen.insert(path) {
                folders.push(Self::Folder {
                    name: folder.to_owned(),
                    path: path.clone(),
                });
            }
        }
        agents.append(&mut folders);
        agents.retain(|one| one.name().to_lowercase().contains(&typed));
        agents
    }
}
