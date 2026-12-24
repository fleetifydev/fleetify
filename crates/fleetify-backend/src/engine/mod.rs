//! The chat engine: a session's turn, as the session runtime runs it: the user's message is
//! stored, the agent's bridge is built and its stream is relayed through the
//! turn's emitter and persisted (user + assistant + cost + upstream id).
//! Also the turns dispatched to other agents.
//!
//! The connection that carries the chat (`/ws/sessions`) is in
//! `routers::chat_conn`:
//! it only subscribes to sessions and sends them commands. A turn belongs to
//! the runtime (`services::session_runtime`), not to that connection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fleetify_session_runtime::{
    Emitter, FailStage, InterruptFn, PromptSpec, Supervisor, TurnContext, TurnEnd,
};
use serde_json::{json, Value};
use tokio::sync::{Mutex, Notify};

use crate::bridges::claude::ClaudeBridge;
use crate::bridges::codex::CodexBridge;
use crate::bridges::permission::PromptSource;
use crate::bridges::{AnyBridge, BridgeEvent};
use crate::intelligence::{
    FollowUp, AGENT_HISTORY_MARKER, AGENT_MESSAGE_MARKER, AGENT_RESULTS_MARKER,
};
use crate::models::session::Session;
use crate::routers::AppState;
use crate::services::cli_sessions::guard::{self, GuardOutcome};
use crate::services::cli_sessions::{self, should_auto_compact};
use crate::services::metrics;
use crate::services::session_runtime::permission_handler;

mod admission;
mod attached_servers;
mod bridge_factory;
mod bridge_setup;
mod compaction;
mod dispatch_admit;
mod dispatch_result;
mod dispatch_stream;
mod dispatched_turn;
mod exchange;
mod finalize;
mod provider_urls;
mod read_agent;
mod remote_turn;
mod routing_ctx;
mod send_flow;
mod side_question;
mod stream_util;
mod turn_cwd;

use admission::*;
use attached_servers::*;
use bridge_factory::*;
use bridge_setup::*;
use compaction::*;
use dispatch_admit::*;
use dispatch_result::*;
use dispatch_stream::*;
use dispatched_turn::*;
use exchange::*;
use finalize::*;
use provider_urls::*;
use read_agent::*;
use remote_turn::*;
use routing_ctx::*;
use send_flow::*;
use stream_util::*;
use turn_cwd::*;

pub use bridge_factory::{fleet_prompt, system_prompt_for};
pub(crate) use dispatched_turn::run_dispatched_task_internal;
pub use dispatched_turn::{spawn_dispatched_task, DispatchRun};
pub(crate) use exchange::run_send_exchange;
pub(crate) use provider_urls::{ollama_base_url, ollama_cloud_base_url_from_cfg};
pub(crate) use read_agent::asks_user;
pub use read_agent::staff_text;
pub use read_agent::MAX_HISTORY_ROUNDS;
pub use send_flow::unwrap_hidden_markers;
pub(crate) use side_question::{
    side_context, side_cwd, side_prompt, side_question_bridge, side_transcript,
};

/// The hidden marker the renderer's prompt rewrite (Enhance) starts its
/// send with: the rest asks the session's agent to rewrite the user's draft.
const ENHANCE_MARKER: &str = "[fleet:enhance-prompt]";

/// The hidden marker the renderer's auto-intro starts its send with: the
/// rest asks the agent of a new session what the project is.
const AUTO_INTRO_MARKER: &str = "[fleet:auto-intro]";

/// The hidden marker the renderer starts a `/compact` the user typed with:
/// Fleetify's compactor runs instead of a turn ([`run_compaction`]).
const COMPACTION_MARKER: &str = "[fleet:compaction]";

/// Prefix on a re-sent prompt after a sign-in (see `run_send_flow`).
pub(crate) const RESUME_MARKER: &str = "[fleet:resume]";

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cloudflare_tests;
