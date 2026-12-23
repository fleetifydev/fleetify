//! The desktop services every Fleetify app shares, whatever draws its window:
//! settings, the OS keychain, sign-in, this install's account record, feedback,
//! and git with GitHub.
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
pub mod git;
pub mod git_ai;
pub mod git_host;
pub mod github_link;
pub mod github_pr;
pub mod head_watcher;
pub mod integrations_cache;
pub mod keychain;
pub mod providers_link;
pub mod routers_link;
pub mod runtime;
