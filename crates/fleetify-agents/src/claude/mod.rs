//! The Claude Code driver: `claude -p` with stream-json output.
//!
//! - [`args`]: the command line's host-independent core ([`ArgsBuilder`]).
//! - [`parse`]: stream-json messages into [`BridgeEvent`](crate::BridgeEvent)s.
//! - [`turn`]: reading a turn's stdout ([`pump`]) and the reason a failed
//!   exit gives ([`report_failed_exit`]).
//! - [`control`]: the control-request hook, for a host that handles the
//!   stream messages the parser doesn't read ([`ControlHook`]).
//!
//! The host keeps what is its own: MCP servers and their config, its system
//! prompts and tool lists, how it asks for permission, which conversation a
//! turn resumes, credentials, and how the process is started and stopped.

pub mod args;
pub mod control;
pub mod parse;
pub mod turn;

pub use args::{cli_mode, effort_to_claude, ArgsBuilder};
pub use control::{ClaudeInput, Control, ControlHook};
pub use parse::{parse_event, reads_type, sign_in_failure, ParseState, StreamJsonDecoder};
pub use turn::{pump, read_stderr_capped, report_failed_exit, stderr_log_preview, STDERR_KEEP};
