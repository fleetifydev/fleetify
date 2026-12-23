//! What the native apps show and how it changes, with no UI framework.

pub mod chat;
mod clock;
mod collation;
pub mod fleet;
mod js;
pub mod observe;
pub mod sessions;
pub mod tool_names;
mod work;

pub use collation::Collation;
pub use work::Closed;
