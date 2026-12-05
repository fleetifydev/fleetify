//! The agent drivers the open app runs: the code that speaks the Claude Code
//! and Codex CLIs' protocols, apart from the app that hosts them.
//!
//! A driver describes how its CLI is started, reads what the CLI prints into
//! [`BridgeEvent`]s, and answers what the CLI asks. A host runs it: it starts
//! the process its own way, decides each permission prompt, and does what it
//! likes with the events.
//!
//! - [`event`]: [`BridgeEvent`], the normalized event every turn produces,
//!   and its wire shape.
//! - [`transport`]: the launch and transport seam. A driver describes the
//!   process in a [`transport::Launch`]; the host starts it and hands back
//!   its streams and a handle to kill and wait on it
//!   ([`transport::Started`]).
//! - [`prompt`]: the prompt seam. A driver hands every approval to the
//!   host's [`prompt::PromptHost`] through a [`prompt::Prompter`], which
//!   fails closed, and reports any attempt by the agent to change its
//!   permission mode or approval policy without applying it.
//! - [`claude`]: Claude Code over stream-json.
//! - [`codex`]: Codex over its app-server's JSON-RPC.
//! - [`usage`]: how an agent's account is billed and what its plan's
//!   windows say, from what the agents report.

pub mod claude;
pub mod codex;
pub mod event;
pub mod prompt;
pub mod transport;
pub mod usage;

pub use event::BridgeEvent;

/// The fallback price of a turn's tokens, for an agent that reports none:
/// `(model, input, output, cache_read, cache_write)` to US dollars. A host
/// with a price table passes one; without it the cost is 0.
pub type PriceFn = fn(&str, i64, i64, i64, i64) -> f64;
