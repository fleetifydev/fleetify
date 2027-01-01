//! The session runtime: one actor per session that owns its turn, its queue of
//! sends and its permission prompts, a durable event log in SQLite, and the
//! commands that steer a session.
//!
//! It does no I/O beyond that log and starts no process, and it depends on
//! neither the backend, axum, a UI framework nor an agent bridge.

mod actor;
pub mod clock;
pub mod coalesce;
pub mod command;
pub mod driver;
pub mod log;
pub mod prompt;
pub mod state;
mod subscribers;
pub mod supervisor;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
mod wire;

pub use clock::{Clock, SystemClock};
pub use coalesce::{is_chunk, Coalescer};
pub use command::{admit, Admission, Command, CommandOutcome, ControlOp, Op, RejectReason};
pub use driver::{Emitter, TurnContext, TurnDriver, TurnEnd, TurnInput};
pub use log::{
    chain_hash, ChainStatus, LogPos, LogStore, LogWriter, Record, RecordKind, Remembered,
    SessionMeta, StoreError, Tail,
};
pub use prompt::{request_digest, Opened, PromptBook, PromptSpec, Prompts, Resolver};
pub use state::{FailStage, SessionState, ALL_STATES};
pub use supervisor::{
    Attach, ExternalTurn, HistoryLimits, InterruptFn, RuntimeConfig, SubEvent, Subscription,
    Supervisor, TurnView,
};

#[cfg(test)]
mod tests;
