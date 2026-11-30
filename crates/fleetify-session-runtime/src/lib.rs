//! The session runtime: one actor per session that owns its turn, its queue of
//! sends and its permission prompts, a durable event log in SQLite, and the
//! commands that steer a session.
//!
//! It does no I/O beyond that log and starts no process, and it depends on
//! neither the backend, axum, Tauri nor an agent bridge.

pub mod clock;
pub mod state;

pub use clock::{Clock, SystemClock};
pub use state::{FailStage, SessionState, ALL_STATES};
