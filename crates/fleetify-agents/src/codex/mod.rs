//! The Codex driver: `codex app-server` over stdio JSON-RPC.
//!
//! - [`client`]: the JSON-RPC client ([`CodexClient`]), attached to any
//!   reader and writer the host hands it.
//! - [`protocol`]: the command line's core ([`app_server_args`]), the
//!   handshake up to a thread ([`open_thread`]), and what notifications and
//!   items mean as events.
//! - [`approvals`]: approval requests through the prompt seam, answered in
//!   each method's own values ([`answer_approvals`]).
//! - [`turn`]: one turn on an open thread ([`run_turn`]).
//!
//! The approval policy and the sandbox are the caller's, fixed when the
//! thread opens ([`ThreadOpen`]). The host keeps what is its own: the MCP
//! servers it puts in the thread's config, credentials, and how the process
//! is started and stopped.

pub mod approvals;
pub mod client;
pub mod protocol;
pub mod turn;

pub use approvals::{answer_approvals, approval_response};
pub use client::CodexClient;
pub use protocol::{
    app_server_args, app_server_launch, effort_to_codex, open_thread, ThreadOpen,
    CODEX_NOT_LOGGED_IN,
};
pub use turn::{run_turn, CodexTurn, CODEX_TURN_IDLE_LIMIT};
