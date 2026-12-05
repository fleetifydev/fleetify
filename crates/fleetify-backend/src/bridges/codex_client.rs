//! Generic JSON-RPC 2.0 client for the Codex V2 protocol over stdio. It is
//! the Codex driver's, in `fleetify_agents::codex::client`; this module keeps
//! its old path, for the bridges and its tests.

pub use fleetify_agents::codex::client::{
    ApprovalHandler, CodexClient, NotificationHandler, RequestHandler,
};

// Only the tests read these.
#[cfg(test)]
use serde_json::{json, Value};
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use tokio::sync::{oneshot, Mutex};

#[cfg(test)]
mod tests;
