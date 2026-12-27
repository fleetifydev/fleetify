//! The session list.

pub mod list;
pub mod order;
mod vm;

pub use vm::{CommandError, SessionList, SessionListChange, SessionListVm, Sessions};
