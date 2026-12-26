//! Docker on this computer, for sessions in a container.

use serde::{Deserialize, Serialize};

use super::remote::ServerEntry;

/// Whether Docker can be used.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DockerStatus {
    /// Its command is there.
    pub installed: bool,
    /// Its daemon answers.
    pub running: bool,
    pub error: Option<String>,
}

/// A container that runs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DockerContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    /// `running`, `paused`, …
    pub state: String,
}

/// An image on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DockerImage {
    /// With its tag.
    pub name: String,
    /// In Docker's own words, like `1.12GB`.
    pub size: String,
    pub id: String,
}

/// A folder in a container.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ContainerFolder {
    pub path: String,
    pub entries: Vec<ServerEntry>,
}

/// A compose file that was written for an image that can't hold an agent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ComposeFile {
    /// In the folder it was written to.
    pub file: String,
    /// The service that the agent runs in.
    pub agent_service: String,
}

/// What a container is made from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerSource {
    #[default]
    Image,
    Dockerfile,
    Compose,
}

/// The container that Fleetify is to start for a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ContainerRecipe {
    #[serde(rename = "container_source")]
    pub source: ContainerSource,
    #[serde(rename = "container_image", skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The Dockerfile or the compose file, in the session's folder unless it is
    /// a whole path. The usual one without it.
    #[serde(rename = "container_file", skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The service of the compose file that the agent runs in.
    #[serde(rename = "container_service", skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Whether a copy of the agent's sign-in goes into it.
    #[serde(rename = "container_mount_credentials")]
    pub copies_sign_in: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DockerContainers {
    pub containers: Vec<DockerContainer>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DockerImages {
    pub images: Vec<DockerImage>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AgentInside {
    pub present: bool,
}
