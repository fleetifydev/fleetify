//! Each session's durable event log, in SQLite.
//!
//! A session's log is a run of [`Record`]s, each at a [`LogPos`], plus one
//! [`SessionMeta`] row: where the log stands and the session's state. Each
//! record's hash covers the record before it ([`chain_hash`]), so
//! [`LogStore::verify_chain`] can tell when a kept record was changed or
//! removed.
//!
//! A [`LogWriter`] is the only writer of its session's records and meta row
//! (while the runtime runs a session, its actor holds it). It
//! numbers and hashes records as they are pushed, and a flush writes them with
//! the meta row in one transaction. Records never flushed are lost with the
//! process, so the next one starts a new epoch ([`LogWriter::bump_epoch`]) and
//! a position from the old epoch is [`Tail::Gone`]. [`LogStore`] reads,
//! compacts and deletes.

mod store;
mod types;
mod writer;

pub use store::LogStore;
pub use types::{
    chain_hash, ChainStatus, LogPos, Record, RecordKind, Remembered, SessionMeta, StoreError, Tail,
};
pub use writer::LogWriter;

#[cfg(test)]
mod tests;
