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
    /// Whether new sessions run on it.
    #[serde(default)]
    pub is_default: bool,
    /// `None` when the program didn't answer.
    #[serde(default)]
    pub auth: Option<AccountPlan>,
}

/// How an account that an agent is signed in to is paid for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AccountPlan {
    #[serde(default)]
    pub billing: Option<Billing>,
    #[serde(default)]
    pub plan: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct AgentAccounts {
    #[serde(deserialize_with = "readable")]
    pub accounts: Vec<AgentAccount>,
}
