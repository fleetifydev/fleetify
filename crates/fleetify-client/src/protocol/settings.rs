//! What the settings read and save over the backend's routes.

use serde::{Deserialize, Serialize};

/// Whether the sessions of one agent that are open in other apps show in Fleet.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ElsewhereSwitch {
    /// The agent, as in `Session::tool`.
    pub id: String,
    pub label: String,
    pub enabled: bool,
}

/// What a switch's route answers.
#[derive(Deserialize)]
pub(crate) struct Switched {
    pub enabled: bool,
}

#[derive(Deserialize)]
pub(crate) struct ElsewhereSwitches {
    pub providers: Vec<ElsewhereSwitch>,
}

/// Whether a new user is still to be asked if the sessions in other apps
/// should show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ElsewhereQuestion {
    pub ask: bool,
    /// How many are open there. `None` when the backend couldn't tell.
    pub open: Option<usize>,
}

/// How the agents run that Fleet starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentMode {
    /// They ask before they edit or run a command.
    Ask,
    /// They run without asking.
    Full,
}

#[derive(Deserialize)]
pub(crate) struct KeptAgentMode {
    pub mode: AgentMode,
}

#[derive(Deserialize)]
pub(crate) struct Rules {
    #[serde(default)]
    pub content: String,
    /// The file is there, but can't be read.
    #[serde(default)]
    pub unreadable: bool,
}
