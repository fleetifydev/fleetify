//! How the servers of a plugin stand that the user signs in to
//! (`detail/PluginConnections.tsx`).

use fleetify_client::protocol::{McpProbe, McpServer, McpStatus};
use serde_json::Value;

use crate::mcp::Kind;

/// How a server stands, as far as a sign-in goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// Somebody looks, or is about to.
    Checking,
    Connected,
    /// The user has to sign in to it.
    SignedOut,
    Unreachable,
}

impl Connection {
    pub fn of(probe: &McpProbe) -> Self {
        match probe.status {
            McpStatus::Connected => Self::Connected,
            McpStatus::AuthNeeded => Self::SignedOut,
            McpStatus::Failed => Self::Unreachable,
            McpStatus::Checking | McpStatus::Unknown => Self::Checking,
        }
    }
}

/// Whether a server is somewhere else: only those are signed in to.
pub fn is_remote(server: &McpServer) -> bool {
    Kind::of(&server.config) != Kind::Stdio
}

/// Whether a server is GitHub's, which the app itself is signed in to.
pub fn uses_github(server: &McpServer) -> bool {
    is_remote(server) && server.config["auth"]["provider"] == "github"
}

/// Whether the page shows how a server stands: when it wants a sign-in, or had
/// one.
pub fn is_offered(server: &McpServer, connection: Connection) -> bool {
    let config = &server.config;
    let has = |value: &Value| match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        _ => true,
    };
    let signs_in = has(&config["auth"]["provider"]) || has(&config["oauth"]);
    is_remote(server) && (signs_in || connection == Connection::SignedOut)
}
