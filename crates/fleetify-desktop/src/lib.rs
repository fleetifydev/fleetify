//! The desktop services every Fleetify app shares, whatever draws its window:
//! settings, the OS keychain, sign-in, this install's account record, feedback,
//! git with GitHub, terminals, voice dictation, the log, and the agents,
//! providers and routers the user sets up.
//!
//! Nothing here knows a UI framework. What a service needs from the app around
//! it goes through a seam the app fills in at start: [`events::EventSink`] for
//! what the UI must hear about, [`auth::AuthHost`] for sign-in,
//! [`host::DesktopHost`] for the data folder and the backend, and [`runtime`]
//! for work that outlives the call that started it.

// Every `unsafe` block says why it is sound.
#![warn(clippy::undocumented_unsafe_blocks)]

pub mod account_devices;
pub mod auth;
pub mod config;
pub mod diagnostics;
pub mod events;
pub mod feedback;
pub mod gh_login;
pub mod git;
pub mod git_ai;
pub mod git_host;
pub mod github_link;
pub mod github_pr;
pub mod head_watcher;
pub mod host;
pub mod installers;
pub mod integrations_cache;
pub mod keychain;
pub mod logging;
pub mod message;
pub mod migration;
pub mod ollama;
pub mod pictures;
pub mod plugin_scaffold;
pub mod providers;
pub mod providers_link;
pub mod pty;
pub mod routers;
pub mod routers_link;
pub mod runtime;
pub mod screenshots;
pub mod single_instance;
pub mod sound;
pub mod system;
pub mod updater;
pub mod voice;
