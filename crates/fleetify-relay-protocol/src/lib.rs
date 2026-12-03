//! The relay protocol: how two ends talk end to end through a relay that
//! forwards their bytes and can't read them.
//!
//! The two ends are the *desktop* and the *host*, the machine that runs
//! sessions. This crate holds the protocol's versioned wire schema: the
//! messages about sessions — listing, opening with a resume position,
//! commands, events — with capability flags and a must-understand bit on
//! every field ([`schema`], encoded by [`codec`], driven by [`peer`]).
//!
//! The crate is pure: no async runtime, no sockets, no clock. Callers move
//! bytes and pass the time in.

pub mod codec;
pub mod peer;
pub mod schema;

pub use codec::DecodeError;
pub use peer::{Incoming, Peer, PeerError};
pub use schema::Message;
