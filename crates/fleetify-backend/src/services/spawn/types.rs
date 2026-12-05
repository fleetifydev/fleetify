//! The spawn request as Fleet or the MCP tool sends it, and what the
//! resolver makes of it.

use serde::{Deserialize, Serialize};

/// One spawn directive as emitted by the staff LLM — best-effort, raw,
/// every field optional. Deserialized from the request's JSON payload.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct RawSpawn {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub perm: Option<String>,
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    /// Git worktree isolation. Default OFF — only `true` when the user
    /// explicitly asked for an isolated worktree/branch.
    #[serde(default)]
    pub worktree: Option<bool>,
}

/// A resolved, canonical spawn spec — a subset of `SessionCreate` plus
/// the optional first task. Serialized into the `spawn_form` WS event's
/// `draft` and accepted verbatim by `POST /api/sessions/spawn`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SpawnSpec {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub agent_template: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub first_task: Option<String>,
    /// Git worktree isolation. `None`/`Some(false)` → work in the project
    /// folder directly (the default); `Some(true)` → eager worktree carve.
    #[serde(default)]
    pub use_worktree: Option<bool>,
    /// The session whose agent asked for this spawn: the Staff Agent, on a
    /// card the user finishes with the folder picker. The spawn route clamps
    /// the spawn against it when the user's Create posts the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// The user chose "Create anyway" on a card the clamp refused. Their
    /// click is the approval, so the spawn route doesn't clamp it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub override_clamp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    Missing,
    Ambiguous,
}

/// A field the resolver could not pin down. `candidates` is non-empty only
/// for `Ambiguous` (the choices to surface in the form's picker).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gap {
    pub field: String,
    pub reason: GapReason,
    #[serde(default)]
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResolvedSpawn {
    pub spec: SpawnSpec,
    pub gaps: Vec<Gap>,
}
