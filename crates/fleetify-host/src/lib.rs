//! Starts Fleetify's core in this process: the embedded backend, the keys and
//! routers it runs with, and what runs for the signed-in account.
//!
//! The Tauri app calls these from its own `setup()`, on its own runtime
//! (`fleetify_desktop::runtime`). No UI framework here
//! (docs/native/adr/0002-crate-boundaries.md).

pub mod account_services;
pub mod backend;
pub mod backend_ready;
pub mod environment;
pub mod providers_setup;
pub mod routing_setup;
pub mod servers;
pub mod telemetry;
