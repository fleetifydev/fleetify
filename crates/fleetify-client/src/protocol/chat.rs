//! What the frames of a chat carry: its prompts, the fixes it offers, and
//! Fleet's work given to other sessions.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A question asked about a session on the side, with what was answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SideAnswered {
    pub question: String,
    pub answer: String,
}

/// What comes of a question that is asked on the side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideEvent {
    /// More of the answer.
    Text(String),
    Done,
    /// Why there is no answer, or no more of it.
    Failed(String),
}

/// A question of whether a tool may run.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PermissionPrompt {
    pub id: String,
    /// What its answer names, with its ID.
    pub digest: Option<String>,
    pub tool_name: String,
    pub tool_description: Option<String>,
    /// What it would do, in one line. Left out for Fleetify's own agents,
    /// which give only the `input`.
    pub command: Option<String>,
    #[serde(default)]
    pub input: Value,
    /// The attached server it would run on.
    pub server: Option<AttachedServer>,
    /// Whether "Always allow" can be answered.
    pub can_always_allow: Option<bool>,
    /// What "Always allow" would cover.
    pub always_key: Option<String>,
}

/// A server whose tools an agent on this machine has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachedServer {
    pub connection_id: String,
    pub name: String,
    /// `read_only`, `ask` or `full`.
    pub policy: String,
}

/// A server attached to a session, and the name its tools go by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// The `<slug>` of `server_<slug>__<tool>`.
    pub slug: String,
    /// The folder there that its tools start in. Without it, the usual one.
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(flatten)]
    pub server: AttachedServer,
}

/// An agent's questions to the user.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct QuestionPrompt {
    pub id: String,
    pub digest: Option<String>,
    #[serde(default)]
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multi_select: bool,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// Whether the user may answer in their own words. A question with no
    /// options takes only them.
    #[serde(default = "yes")]
    pub allow_other: bool,
    /// What the field for them shows while it is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// What it starts with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// How an agent is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    Browser,
    ApiKey,
    ProviderKey,
    Command,
}

/// A turn on a server that didn't start, and what can be done about it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RemoteRefusal {
    /// `not_installed`, `no_folder`, `not_ready`, …
    pub reason: String,
    pub message: String,
    /// The fixes to offer: `sign_in`, `install`, `terminal`, `settings`,
    /// `pick_folder`, `server_sign_in`, `check_again`.
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub connection_id: String,
    #[serde(default)]
    pub server: String,
    pub provider_id: Option<String>,
}

/// A message refused because its session is open outside the app, or may be.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExternalOpen {
    /// `None` when it couldn't be checked.
    pub open: Option<bool>,
    /// `terminal` or `background`.
    #[serde(rename = "where")]
    pub held_by: Option<String>,
    /// Another reason, in the backend's words.
    pub reason: Option<String>,
}

/// A conversation that was made shorter, or wasn't.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Compacted {
    pub pre_chars: Option<u64>,
    pub post_chars: Option<u64>,
    pub pre_message_count: Option<u64>,
    /// When. What was said before it is gone.
    pub compact_at: Option<String>,
    pub model: Option<String>,
    pub trigger: Option<String>,
    pub summary: Option<String>,
    pub summary_message_id: Option<String>,
    pub summary_at: Option<String>,
    pub error: Option<String>,
}

/// One of the models an agent lists as it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentModel {
    pub id: String,
    pub label: String,
}

impl<'de> Deserialize<'de> for AgentModel {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Listed {
            id: String,
            label: Option<String>,
        }
        let Listed { id, label } = Listed::deserialize(from)?;
        let label = label.unwrap_or_else(|| id.clone());
        Ok(Self { id, label })
    }
}

/// One of the slash commands an agent lists as it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// What a session that Fleet, or another agent, gave work to does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DispatchStream {
    pub target_id: String,
    pub kind: DispatchStreamKind,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_name: String,
    pub tool_id: Option<String>,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub output: String,
    #[serde(default, deserialize_with = "count")]
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchStreamKind {
    MessageDelta,
    Thinking,
    ToolStart,
    ToolEnd,
    Error,
    Cost,
}

/// How far work given to a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchPhase {
    Received,
    Starting,
    Running,
}

/// How work given to a session ended.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DispatchResult {
    pub target_id: String,
    pub target_name: Option<String>,
    pub project_path: Option<String>,
    #[serde(default)]
    pub task: String,
    #[serde(default = "yes")]
    pub success: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub artifacts: Vec<Artifact>,
}

/// Something an agent made, to show on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub artifact_id: String,
    /// `code`, `file`, `data`, `report` or `image`.
    pub artifact_type: String,
    pub name: String,
    pub content: String,
    /// Of code: `python`, `typescript`, …
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// The session that made it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

/// A session Fleet wants to make, for the user to look over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpawnForm {
    pub request_id: String,
    #[serde(default)]
    pub draft: SpawnDraft,
    /// What the user has to fill in.
    #[serde(default)]
    pub gaps: Vec<SpawnGap>,
    pub status: SpawnStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Refused, since it would have more permissions than the agent that
    /// asked for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clamp_refused: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpawnStatus {
    Pending,
    Creating,
    Created,
    Cancelled,
    Failed,
}

/// The session a [`SpawnForm`] would make.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnDraft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_worktree: Option<bool>,
    /// The session whose agent asked for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_clamp: Option<bool>,
    /// A saved server: its ID, or its name as Fleet wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// `run` on the server, or here with it `attach`ed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnGap {
    pub field: String,
    /// `missing` or `ambiguous`.
    pub reason: String,
    #[serde(default)]
    pub candidates: Vec<String>,
}

/// A number of things, whatever kind of number it came as.
pub(super) fn count<'de, D: Deserializer<'de>>(from: D) -> Result<u64, D::Error> {
    Ok(counted(&Value::deserialize(from)?).unwrap_or(0))
}

/// As [`count`], for one that may not be there.
pub(super) fn maybe_count<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u64>, D::Error> {
    Ok(counted(&Value::deserialize(from)?))
}

fn counted(value: &Value) -> Option<u64> {
    // A negative one is none, and no count comes near what a float can't hold.
    value.as_u64().or(value.as_f64().map(|n| n as u64))
}

/// Words that somebody else wrote, who may have put a number there.
pub(super) fn words<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(words) => Some(words),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
}

/// The items of a list that can be read.
pub(crate) fn readable<'de, D, T>(from: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(match Value::deserialize(from)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}
