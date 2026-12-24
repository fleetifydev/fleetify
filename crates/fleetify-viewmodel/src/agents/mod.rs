//! The agents and providers a chat can run on: their models, how much they
//! may do without asking, and their slash commands.

pub mod commands;
pub mod models;
pub mod modes;
mod vm;

use fleetify_client::protocol::Effort;
use serde::Deserialize;

pub use models::{Group, Model};
pub use modes::{Mode, Permission};
pub use vm::{AgentsVm, Lineup};

/// An agent or a provider of models, as the app's catalogue lists it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Agent {
    pub spec: Spec,
    /// Whether the user has it on.
    #[serde(default)]
    pub connected: bool,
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
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Capabilities {
    #[serde(default)]
    pub permission: Permission,
    #[serde(default)]
    pub model_efforts: Vec<ModelEffort>,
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
