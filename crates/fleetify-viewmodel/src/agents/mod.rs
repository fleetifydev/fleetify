//! The agents and providers a chat can run on: their models, how much they
//! may do without asking, and their slash commands.

pub mod commands;
pub mod models;
pub mod modes;
pub mod reach;
mod vm;

use fleetify_client::protocol::Effort;
use serde::Deserialize;

pub use models::{Group, Model};
pub use modes::{Mode, Permission};
pub use reach::ToolMatrix;
pub use vm::{AgentsVm, Lineup};

/// An agent or a provider of models, as the app's catalogue lists it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Agent {
    pub spec: Spec,
    /// Whether the user has it on.
    #[serde(default)]
    pub connected: bool,
    /// Whether a key of the user's is saved for it.
    #[serde(default)]
    pub has_key: bool,
    /// The models the user picks from. None for all of them.
    #[serde(default)]
    pub enabled_models: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Spec {
    pub id: String,
    pub display_name: String,
    pub kind: Kind,
    /// The models the catalogue itself knows.
    #[serde(default)]
    pub default_models: Vec<KnownModel>,
    #[serde(default)]
    pub default_base_url: Option<String>,
    #[serde(default)]
    pub auth: Auth,
    /// How to install it, and to sign in, in a terminal.
    #[serde(default)]
    pub install_hint: Option<String>,
    #[serde(default)]
    pub login_hint: Option<String>,
}

/// What a provider wants with its calls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Auth {
    pub kind: String,
    /// The variable its key is taken from when none is saved.
    pub env_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A program of its own.
    Cli,
    /// Models over a provider's API, with a key.
    Api,
    /// Models over HTTP on this computer.
    LocalHttp,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KnownModel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub context_window: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// What it is listed under.
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Capabilities {
    #[serde(default)]
    pub permission: Permission,
    #[serde(default)]
    pub model_efforts: Vec<ModelEffort>,
    /// Whether it can use the tools of a server.
    #[serde(default)]
    pub server_tools: Option<ServerTools>,
    /// The tools that it can be given rules for.
    #[serde(default)]
    pub tool_matrix: Option<ToolMatrix>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServerTools {
    /// `none` where it can't.
    pub kind: String,
    /// Why it can't.
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModelEffort {
    pub id: String,
    pub effort: Effort,
}

impl Agent {
    fn effort(&self, model: &str) -> Effort {
        let efforts = &self.capabilities.model_efforts;
        let effort = efforts.iter().find(|effort| effort.id == model);
        effort.map(|e| e.effort.clone()).unwrap_or_default()
    }

    fn known_models(&self) -> impl Iterator<Item = Model> + '_ {
        self.spec.default_models.iter().map(|model| Model {
            id: model.id.clone(),
            label: model.label.clone(),
            window: model.context_window.clone(),
            effort: self.effort(&model.id),
            ..Model::default()
        })
    }
}
