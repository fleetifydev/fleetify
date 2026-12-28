//! A typed client for the backend's HTTP and WebSocket protocol.
//!
//! [`protocol`] holds what goes over the wire. [`Client`] makes the REST
//! calls, `live` (feature `live`) follows sessions over the one shared socket,
//! `status` (the same feature) hears every session's status, and `servers`
//! follows the user's servers; all go through a [`Transport`], so nothing above
//! this crate knows how the backend is reached. `loopback` (feature `loopback`) is the
//! transport to a backend on this machine.
//!
//! So far it covers the life of a session: listing, creating, changing,
//! copying and archiving it, reading its messages, following it, sending to
//! it, interrupting and stopping it, asking about it on the side; and what the
//! settings ask for.

mod client;
mod events;
#[cfg(feature = "live")]
pub mod live;
#[cfg(feature = "loopback")]
pub mod loopback;
pub mod protocol;
pub mod resume;
#[cfg(feature = "live")]
pub mod servers;
#[cfg(feature = "live")]
pub mod status;
mod transport;

pub use client::{Client, ClientError, SideAnswer};
pub use transport::{
    Body, BoxFuture, ByteStream, Method, OpenAnswer, Request, Response, Socket, Transport,
    TransportError,
};
