//! A typed client for the backend's HTTP and WebSocket protocol.
//!
//! [`protocol`] holds what goes over the wire. [`Client`] makes the REST
//! calls and `live` (feature `live`) follows sessions over the one shared
//! socket; both go through a [`Transport`], so nothing above this crate knows
//! how the backend is reached. `loopback` (feature `loopback`) is the
//! transport to a backend on this machine.
//!
//! So far it covers the life of a session: listing, creating, reading its
//! messages, following it, sending to it, interrupting and stopping it.

mod client;
#[cfg(feature = "live")]
pub mod live;
#[cfg(feature = "loopback")]
pub mod loopback;
pub mod protocol;
pub mod resume;
mod transport;

pub use client::{Client, ClientError};
pub use transport::{BoxFuture, Method, Request, Response, Socket, Transport, TransportError};
