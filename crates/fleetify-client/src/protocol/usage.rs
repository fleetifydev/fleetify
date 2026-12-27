//! How agents are paid for, and how much of a plan is used.

use serde::{Deserialize, Serialize};

use super::chat::readable;

/// How an account is paid for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// A flat price. What runs out are the plan's windows.
    Subscription,
    /// For what is used, with a key.
    Api,
    /// One this client doesn't know.
    #[serde(untagged)]
    Other(String),
}

/// A window of a plan: so much can be used until it starts over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanWindow {
    /// `five_hour`, `seven_day`, `overage`, `300m`, …
    pub id: String,
    /// From 0 to 1. `None` where the agent didn't say.
    #[serde(default)]
    pub used: Option<f64>,
    /// In Unix milliseconds.
    #[serde(default)]
    pub resets_at: Option<i64>,
    #[serde(default)]
    pub status: WindowStatus,
    /// How long it is.
    #[serde(default)]
    pub minutes: Option<i64>,
    /// What goes over the plan is used now, at a price.
    #[serde(default)]
    pub overage: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowStatus {
    /// It is nearly used up.
    Warning,
    /// It is used up.
    Limited,
    #[default]
    #[serde(other)]
    Ok,
}

/// An account of an agent, as the agent's own program describes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AgentAccount {
    /// The agent as [`Event::Usage`](super::Event::Usage) names it (`claude`,
    /// `codex`).
    pub provider: String,
    pub account: String,
    /// What the user calls it. `System` for the agent's own login.
    #[serde(default)]
    pub label: String,
    /// Whether new sessions run on it.
    #[serde(default)]
    pub is_default: bool,
    /// `None` when the program didn't answer.
    #[serde(default)]
    pub auth: Option<AccountPlan>,
}

/// How an account is signed in to and paid for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AccountPlan {
    #[serde(default)]
    pub logged_in: bool,
    #[serde(default)]
    pub billing: Option<Billing>,
    #[serde(default)]
    pub plan: Option<String>,
    /// `claude.ai`, `chatgpt`, `api_key`, …
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub org: Option<String>,
}

/// What a session that leaves its model open ran its last turn with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutedTurn {
    pub agent: String,
    pub model: String,
    /// What the agent got. Without one it takes its own.
    #[serde(default)]
    pub effort: Option<String>,
    /// What the session asked for, of which the model may have less.
    #[serde(default)]
    pub requested_effort: Option<String>,
}

/// What an agent runs with, as it said when it started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentSetup {
    /// Of its program.
    pub version: Option<String>,
    pub permission_mode: Option<String>,
    #[serde(deserialize_with = "readable")]
    pub mcp: Vec<SetupServer>,
    #[serde(deserialize_with = "readable")]
    pub tools: Vec<String>,
    #[serde(deserialize_with = "readable")]
    pub skills: Vec<String>,
    #[serde(deserialize_with = "readable")]
    pub plugins: Vec<String>,
    #[serde(deserialize_with = "readable")]
    pub agents: Vec<String>,
}

/// An MCP server that an agent runs with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupServer {
    pub name: String,
    /// `connected`, `pending`, `failed`, …
    #[serde(default)]
    pub status: String,
}

/// How a turn went, as its agent said when it was over.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnReport {
    pub duration_ms: Option<f64>,
    /// How long it waited for the model.
    pub api_ms: Option<f64>,
    pub ttft_ms: Option<f64>,
    /// How often it called the model.
    pub turns: Option<u64>,
    pub stop_reason: Option<String>,
    pub is_error: bool,
    /// The tools that it wasn't allowed to use.
    #[serde(deserialize_with = "readable")]
    pub denied: Vec<String>,
    #[serde(deserialize_with = "readable")]
    pub models: Vec<ModelTokens>,
}

/// What a turn used of a model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelTokens {
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub web_searches: u64,
}

#[derive(Deserialize)]
pub(crate) struct AgentAccounts {
    #[serde(deserialize_with = "readable")]
    pub accounts: Vec<AgentAccount>,
}
