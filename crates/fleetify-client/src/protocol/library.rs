//! What the user wrote for the agents and keeps in the library, and the plugins
//! that bring more of it.

use serde::{Deserialize, Serialize};

use super::chat::words;

/// What an item of the library is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Prompt,
    Skill,
    Hook,
    Template,
    Subagent,
    Rule,
}

/// An item of the library: the user's own, or one that a plugin brings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub kind: LibraryKind,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The agents that it is written for. None where every agent has it.
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub rule_spec: Option<RuleSpec>,
    #[serde(default)]
    pub hook_spec: Option<HookSpec>,
    /// `user`, or the name of the plugin that it is from.
    #[serde(default)]
    pub source: Option<String>,
    /// Whether the user can change it. A plugin's they can't.
    #[serde(default = "yes")]
    pub editable: bool,
    /// The file that says most about it.
    #[serde(default)]
    pub primary_path: Option<String>,
}

fn yes() -> bool {
    true
}

/// Which files a rule goes to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleFormat {
    /// GitHub Copilot's own.
    Copilot,
    /// `CLAUDE.md`, `GEMINI.md` or `AGENTS.md`.
    #[default]
    #[serde(other)]
    General,
}

/// Where a rule or a hook is written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryScope {
    /// In one folder.
    Folder,
    /// In the user's home, for every session.
    #[default]
    #[serde(other)]
    Global,
}

/// What a rule has besides its text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RuleSpec {
    #[serde(default)]
    pub format: RuleFormat,
    #[serde(default)]
    pub scope: LibraryScope,
    #[serde(default)]
    pub folder: Option<String>,
    /// The files that it is for, between commas.
    #[serde(default)]
    pub globs: Option<String>,
}

/// How a hook is run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookMode {
    /// It is a file that `OpenCode` loads.
    Plugin,
    /// It is a file that Hermes's gateway calls.
    Gateway,
    /// The agent runs a command.
    #[default]
    #[serde(other)]
    Command,
}

/// When a hook runs, and what.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct HookSpec {
    #[serde(default)]
    pub mode: HookMode,
    /// When a command runs, by the backend's name.
    #[serde(default)]
    pub trigger: Option<String>,
    /// When a gateway's file is called.
    #[serde(default)]
    pub events: Vec<String>,
    /// The tools that it is for, as a regular expression.
    #[serde(default)]
    pub matcher: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    /// In seconds.
    #[serde(default)]
    pub timeout: Option<u32>,
    #[serde(default)]
    pub handler_file: Option<String>,
    #[serde(default)]
    pub scope: LibraryScope,
    #[serde(default)]
    pub folder: Option<String>,
}

/// What an item is saved with. The slug of a saved one stays as it is, and an
/// empty body leaves the one it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryDraft {
    pub kind: LibraryKind,
    pub name: String,
    pub slug: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub providers: Vec<String>,
    pub body: String,
    #[serde(flatten)]
    pub rule: Option<RuleDraft>,
    #[serde(flatten)]
    pub hook: Option<HookDraft>,
}

/// What a rule is saved with besides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleDraft {
    pub rule_format: RuleFormat,
    pub scope: LibraryScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub globs: Option<String>,
}

/// What a hook is saved with besides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookDraft {
    pub hook_mode: HookMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_trigger: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hook_events: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_matcher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    pub scope: LibraryScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler_file: Option<HandlerFile>,
}

/// A file that is sent with a hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HandlerFile {
    pub name: String,
    pub content_base64: String,
}

/// A plugin that is installed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginInstall {
    pub id: String,
    pub manifest: PluginManifest,
}

/// What a plugin says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default, deserialize_with = "words")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default, deserialize_with = "words")]
    pub description: Option<String>,
    /// An image as a `data:` address. Any other address is never asked for:
    /// its server would learn who looks.
    #[serde(default, deserialize_with = "words")]
    pub icon: Option<String>,
    #[serde(default)]
    pub declares: Declares,
}

/// How much a plugin brings of what isn't listed as an item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Declares {
    pub mcp_servers: usize,
    pub workflows: usize,
}
