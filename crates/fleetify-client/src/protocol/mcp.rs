//! The MCP servers that every agent gets, and the bundles they come in.

use serde::Deserialize;
use serde_json::{Map, Value};

use super::chat::{readable, words};

/// A saved MCP server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct McpServer {
    pub name: String,
    /// As it is in the file, which the user may have edited.
    #[serde(default)]
    pub config: Value,
    /// Why some agents go without it.
    #[serde(default)]
    pub warning: Option<String>,
    pub status: McpProbe,
}

/// What came of the last look at a server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct McpProbe {
    pub status: McpStatus,
    #[serde(default)]
    pub tool_count: usize,
    #[serde(default, deserialize_with = "readable")]
    pub tools: Vec<McpTool>,
    #[serde(default)]
    pub error: Option<String>,
    /// How to sign in to it, as it says.
    #[serde(default)]
    pub auth_hint: Option<String>,
    /// When that was, in RFC 3339.
    #[serde(default)]
    pub probed_at: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpStatus {
    Connected,
    /// The user has to sign in to it.
    AuthNeeded,
    Failed,
    Checking,
    /// Nobody has looked yet.
    #[default]
    #[serde(other)]
    Unknown,
}

/// What a server lets an agent do.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// An MCP bundle that the backend has read and keeps for a while.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct McpBundle {
    /// Installs it.
    pub id: String,
    pub name: String,
    #[serde(default, deserialize_with = "words")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "words")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "words")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "words")]
    pub server_type: Option<String>,
    /// What its server will be called.
    pub server_name: String,
    /// What it wants to be told, by key, as its maker wrote it.
    #[serde(default)]
    pub user_config: Value,
    #[serde(default)]
    pub tools: Value,
}

/// What the routes answer that may not work out: they say so with a 200. Those
/// of the plugins do it too.
#[derive(Deserialize)]
pub(crate) struct Attempted {
    /// Left out by the routes that only ever work.
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}
