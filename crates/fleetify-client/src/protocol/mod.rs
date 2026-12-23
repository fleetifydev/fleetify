//! What goes over the wire, as the backend writes and reads it. No I/O.
//!
//! The backend has its own types; these are the client's. Fields a newer
//! backend adds are ignored, and a frame of a type not listed here arrives as
//! [`Event::Other`].

mod frames;
mod session;

pub use frames::{
    now_ms, Attach, Command, CommandFrame, Event, Frame, LogPos, RejectReason, RuntimeState,
    StreamFrame, TextDelta, Turn, INTERRUPT_TTL_MS, SEND_TTL_MS,
};
pub use session::{Message, NewSession, Session, Stopped};
