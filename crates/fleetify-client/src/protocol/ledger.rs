//! What a session did and used, what the routers picked, and what Fleet is
//! asked and keeps about the user: what Fleet's panel reads.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{readable, SessionElsewhere, TokenCount};

/// What a session has used and done so far (`GET /api/sessions/{id}/detail`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SessionDetail {
    pub message_count: u64,
    pub total_cost_usd: f64,
    /// The model of its newest answer, else the one it is set to.
    pub model: Option<String>,
    pub tokens: TokenCount,
    /// How often it called each tool.
    pub tools: HashMap<String, u64>,
    #[serde(deserialize_with = "readable")]
    pub todos: Vec<Todo>,
    /// What was kept in its memory, newest first.
    #[serde(deserialize_with = "readable")]
    pub memory_items: Vec<MemoryItem>,
}

/// One task of the list an agent works through.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Todo {
    pub content: String,
    /// `pending`, `in_progress` or `completed`.
    #[serde(default)]
    pub status: String,
    /// The task as it reads while the agent is at it.
    #[serde(default, rename = "activeForm")]
    pub active_form: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemoryItem {
    #[serde(default)]
    pub title: String,
    pub content: String,
}

/// Something a session did (`GET /api/sessions/{id}/activity`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Activity {
    pub id: String,
    /// `file_edit`, `file_read`, `command`, `web_fetch`, `todo`, `plan`,
    /// `error`, `tool` or `note`.
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    pub ts: String,
    /// What the tool was given and answered. Its shape is the kind's.
    #[serde(default)]
    pub payload: Value,
}

impl Activity {
    /// The tool that did it. Empty when that isn't known.
    pub fn tool(&self) -> &str {
        self.payload["tool"].as_str().unwrap_or_default()
    }

    /// What came out of it.
    pub fn output(&self) -> &str {
        self.payload["output"].as_str().unwrap_or_default()
    }
}

/// What the routers do and did (`GET /api/routing/summary`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RoutingSummary {
    pub enabled: bool,
    pub active_decision_router: NamedRouter,
    pub active_proxy_gateway: NamedRouter,
    pub totals_24h: RoutingTotals,
    pub last_decision: Option<RoutingDecision>,
    /// The sessions whose model was picked for them in the last 24 hours.
    pub routed_session_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct NamedRouter {
    pub id: String,
    pub display_name: String,
}

impl NamedRouter {
    /// Whether the models are called through it. Without a gateway the backend
    /// names this one.
    pub fn is_gateway(&self) -> bool {
        !matches!(self.id.as_str(), "" | "none-proxy")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct RoutingTotals {
    pub decisions: u64,
    pub fallbacks: u64,
    pub avg_latency_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RoutingDecision {
    /// Unix seconds.
    pub ts: i64,
    pub model: String,
    pub source: String,
    #[serde(default)]
    pub fallback_used: bool,
}

/// Something Fleet keeps about the user (`/api/user/memory`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UserMemory {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    /// `auto` for what Fleet learned by itself, else `explicit`.
    #[serde(default)]
    pub source: String,
}

/// A note that is kept for a session's project
/// (`/api/sessions/{id}/memory`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProjectNote {
    pub id: String,
    pub title: String,
    pub content: String,
    /// In RFC 3339.
    #[serde(default)]
    pub created_at: String,
    /// `agent`, `user` or a name.
    #[serde(default)]
    pub created_by: String,
    /// Another session of the project saved it.
    #[serde(default)]
    pub from_other_session: bool,
}

/// What the agent of a session remembers by itself, and what it is told to
/// begin with (`/api/sessions/{id}/agent-memory`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AgentMemory {
    /// The folder of its notes.
    #[serde(default)]
    pub memory_dir: Option<String>,
    #[serde(default)]
    pub entries: Vec<MemoryFile>,
    #[serde(default)]
    pub instructions: Vec<InstructionFile>,
}

/// One of an agent's own notes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemoryFile {
    pub path: String,
    pub file: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    /// Without what stands before the text.
    #[serde(default)]
    pub body: String,
    /// It is longer: `body` isn't to be saved back.
    #[serde(default)]
    pub truncated: bool,
    /// The list of the notes in its folder, if there is one.
    #[serde(default)]
    pub index_path: Option<String>,
    /// In Unix milliseconds.
    #[serde(default)]
    pub modified: Option<i64>,
}

/// A CLAUDE.md or an AGENTS.md.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InstructionFile {
    pub path: String,
    /// `project` or `user`.
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub content: String,
    /// It is longer: `content` isn't to be saved back.
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub modified: Option<i64>,
}

/// The fleet as its panel shows it, for a question to Fleet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FleetSnapshot {
    /// How many sessions Fleet may work with, and how many of them work.
    pub agents: usize,
    pub active: usize,
    /// How many decisions wait on the user.
    pub pending: usize,
    /// What they have spent, `None` when that is nothing.
    pub spend: Option<String>,
    pub sessions: Vec<FleetSnapshotSession>,
    pub decisions: Vec<Value>,
    /// The sessions open in another app, for Fleet to know of and no more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<SessionElsewhere>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FleetSnapshotSession {
    pub title: String,
    pub state: String,
    /// What Fleet does with it.
    pub fleet: String,
    pub project: String,
    pub spend: String,
    pub last: Option<LastDeed>,
    /// What Fleet last made of it.
    pub fleet_last_action: Option<String>,
}

/// What a session did last, and how long ago.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastDeed {
    pub what: String,
    pub ago: String,
}

/// What Fleet answers to a question.
#[derive(Deserialize)]
pub(crate) struct FleetAnswer {
    pub text: String,
}
