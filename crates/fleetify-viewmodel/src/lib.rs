//! What the native apps show and how it changes, with no UI framework.

pub mod account;
pub mod agents;
pub mod chat;
pub mod clock;
mod collation;
pub mod container;
pub mod draft;
pub mod feedback;
pub mod first_setup;
pub mod fleet;
pub mod github;
pub mod help;
mod js;
pub mod library;
pub mod mcp;
pub mod mentions;
pub mod navigation;
pub mod observe;
pub mod palette;
pub mod panes;
pub mod plugins;
pub mod remote;
pub mod routines;
pub mod sessions;
pub mod settings;
pub mod steps;
pub mod tool_names;
pub mod tour;
pub mod usage;
mod work;
pub mod workspace;

pub use collation::Collation;
pub use work::Closed;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

// UniFFI leaves out the integers whose size depends on the machine. Swift has
// its own of the same size, `Int`, which its lists count with
// (crates/fleetify-bindgen/swift.toml).
#[cfg(feature = "uniffi")]
uniffi::custom_type!(usize, u64, {
    remote,
    lower: |number| number as u64,
    try_lift: |number| Ok(usize::try_from(number)?),
});
