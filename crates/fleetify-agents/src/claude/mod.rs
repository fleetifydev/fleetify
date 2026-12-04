//! The Claude Code driver: `claude -p` with stream-json output.
//!
//! - [`args`]: the command line's host-independent core, and the two prompt
//!   routes: an MCP tool the host serves, or stdio.
//! - [`parse`]: stream-json messages into [`BridgeEvent`](crate::BridgeEvent)s.
//! - [`stdio`]: the stdio prompt route's control channel.
//! - [`turn`]: reading a turn's stdout and stderr, and a whole turn on the
//!   stdio route ([`ClaudeTurn`]).
//!
//! The host keeps what is its own: MCP servers and their config, system
//! prompts, which conversation a turn resumes, credentials, and how the
//! process is started.

pub mod args;
pub mod parse;
pub mod stdio;
pub mod turn;

pub use args::{cli_mode, effort_to_claude, ArgsBuilder, PromptRoute};
pub use parse::{parse_event, sign_in_failure, ParseState, StreamJsonDecoder};
pub use stdio::StdioControl;
pub use turn::{
    pump, read_stderr_capped, report_failed_exit, stderr_log_preview, ClaudeTurn, StdioTurn,
    STDERR_KEEP,
};
