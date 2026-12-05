//! The agent drivers the open app runs: the code that speaks the Claude Code
//! and Codex CLIs' protocols, apart from the app that hosts them.
//!
//! - [`event`]: [`BridgeEvent`], the normalized event every turn produces,
//!   and its wire shape.

pub mod event;

pub use event::BridgeEvent;
