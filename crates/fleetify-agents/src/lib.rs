//! The agent drivers Fleetify's hosts share.
//!
//! A driver speaks one agent CLI's protocol: it describes how the CLI is
//! started, reads what the CLI prints into [`BridgeEvent`]s, and answers
//! what the CLI asks. A host runs it: it starts the process its own way,
//! decides each permission prompt, and does what it likes with the events.
//!
//! - [`event`]: [`BridgeEvent`], the normalized event every turn produces.

pub mod event;

pub use event::BridgeEvent;
