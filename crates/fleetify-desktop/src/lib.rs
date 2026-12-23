//! The desktop services every Fleetify app shares, whatever draws its window:
//! settings, the OS keychain, sign-in, this install's account record and
//! feedback.
//!
//! Nothing here knows a UI framework. What a service needs from the app around
//! it goes through a seam the app fills in at start: [`events::EventSink`] for
//! what the UI must hear about, [`auth::AuthHost`] for sign-in, and
//! [`runtime`] for work that outlives the call that started it.

pub mod account_devices;
pub mod auth;
pub mod config;
pub mod events;
pub mod feedback;
pub mod keychain;
pub mod providers_link;
pub mod routers_link;
pub mod runtime;
