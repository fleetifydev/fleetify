//! What the composer asks of the agents: their models, their commands and the
//! files of the folder they work in.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::chat::readable;

/// How hard a model can be asked to think. The backend has more kinds than
/// these; the ones with no levels to pick from arrive as [`Effort::Other`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Effort {
    Levels {
        levels: Vec<String>,
    },
    ThinkingLevel {
        levels: Vec<String>,
    },
    #[default]
    #[serde(other)]
    Other,
}

impl Effort {
    /// The levels to pick from, lowest first.
    pub fn levels(&self) -> &[String] {
        match self {
            Self::Levels { levels } | Self::ThinkingLevel { levels } => levels,
            Self::Other => &[],
        }
    }
}

/// A model, as an agent or a provider lists it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ListedModel {
    pub id: String,
    pub label: String,
    /// Its context window, as it is shown: `200K`, `1M`.
    #[serde(default)]
    pub ctx: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    /// Whether the agent uses it when none is picked.
    #[serde(default)]
    pub default: Option<bool>,
    /// `false` once it is retired.
    #[serde(default)]
    pub active: Option<bool>,
    /// The higher, the further up it is listed.
    #[serde(default)]
    pub priority: Option<f64>,
}

/// What an agent or a provider answers when asked for its models.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ListedModels {
    #[serde(default, deserialize_with = "readable")]
    pub models: Vec<ListedModel>,
    /// The one the agent's own settings name.
    #[serde(default)]
    pub current: Option<String>,
}

/// Something that an agent finds in its folders: a skill, a hook or a command.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentItem {
    pub name: String,
    /// What the name is in, such as the plugin.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Where it comes from: `bundled`, `user`, `project`, `plugin` or `system`.
    #[serde(default)]
    pub source_tier: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A prompt to send: the user's own from the library, or one of a plugin's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SavedPrompt {
    pub id: String,
    pub name: String,
    /// What `/prompts` finds it by.
    pub slug: String,
    #[serde(default)]
    pub description: Option<String>,
    /// `user`, or the plugin's name.
    pub source: String,
    pub body: String,
}

/// A CLAUDE.md that an agent reads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ClaudeFile {
    pub path: String,
    pub content: String,
    /// `project`, or `user` for one that is for all of them.
    pub scope: String,
}

/// Whether the shared model catalogue was found changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CatalogCheck {
    #[serde(default)]
    pub changed: bool,
}

/// A file or a folder that a search found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FoundFile {
    pub name: String,
    pub path: String,
    /// Its path from the folder searched.
    pub relative: String,
    /// `file` or `folder`.
    #[serde(rename = "type")]
    pub kind: String,
}

/// What is in a folder (`/api/fs/dir`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    /// `file` or `folder`.
    #[serde(rename = "type")]
    pub kind: String,
}

impl FolderEntry {
    pub fn is_folder(&self) -> bool {
        self.kind == "folder"
    }
}

/// A line that has what was searched for (`/api/fs/grep`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TextHit {
    /// From the folder searched.
    pub path: String,
    pub line: u32,
    pub text: String,
}

/// What git says of a folder (`/api/fs/git`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct GitState {
    pub branch: Option<String>,
    pub staged: Vec<String>,
    pub modified: Vec<String>,
    /// A folder with only new files ends in `/`.
    pub untracked: Vec<String>,
}

impl FoundFile {
    pub fn is_folder(&self) -> bool {
        self.kind == "folder"
    }

    /// The folder it is in, from the one searched. Empty right in that one.
    pub fn folder(&self) -> &str {
        self.relative.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// A slash command of a plugin. It stands for a text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub body: String,
    /// The names of what is typed after it, in order.
    #[serde(default)]
    pub args: Vec<String>,
}

/// An agent to start from, of the backend, a plugin or the Library.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentTemplate {
    /// What a new session names it by.
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// `builtin`, `library`, or the plugin it is of.
    #[serde(default)]
    pub plugin: String,
}

/// A ready-made agent of the backend's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Persona {
    pub id: String,
    pub name: String,
    /// An emoji.
    #[serde(default)]
    pub icon: String,
    /// What it does, in a few words.
    #[serde(default)]
    pub brief: String,
}

/// The optional features of a backend. One it says nothing about counts as
/// present.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Features {
    /// Whether it has Fleet, which plans work and hands it out.
    pub fleet: bool,
    /// Whether it picks agent and model for a message itself, if asked.
    pub auto_routing: bool,
    /// Whether it can write a draft better.
    pub prompt_enhancer: bool,
    /// Whether it has ready-made agents of its own.
    pub personas: bool,
    /// Whether Fleet is free for now, and will need a paid plan later.
    #[serde(rename = "fleet_plan", deserialize_with = "is_early_access")]
    pub early_access: bool,
}

fn is_early_access<'de, D: Deserializer<'de>>(plan: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(plan)? == "early_access")
}

impl Default for Features {
    fn default() -> Self {
        Self {
            fleet: true,
            auto_routing: true,
            prompt_enhancer: true,
            personas: true,
            early_access: false,
        }
    }
}
