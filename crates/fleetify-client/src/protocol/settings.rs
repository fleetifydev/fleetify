//! What the settings read and save over the backend's routes.

use serde::Deserialize;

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

#[derive(Deserialize)]
pub(crate) struct Rules {
    #[serde(default)]
    pub content: String,
    /// The file is there, but can't be read.
    #[serde(default)]
    pub unreadable: bool,
}
