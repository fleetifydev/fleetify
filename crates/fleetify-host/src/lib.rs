//! Starts Fleetify's core in this process: the embedded backend, the keys and
//! routers it runs with, and what runs for the signed-in account.
//!
//! An app that draws its own window boots a [`Host`], which does all of it on
//! threads of its own. The Tauri app calls the same modules from its own
//! `setup()`, on its own runtime (`fleetify_desktop::runtime`). No UI
//! framework here (docs/native/adr/0002-crate-boundaries.md).

pub mod account;
pub mod account_services;
pub mod agent_setup;
pub mod attachments;
pub mod backend;
pub mod backend_ready;
pub mod branches;
pub mod browser;
pub mod chat_export;
pub mod containers;
pub mod details;
pub mod environment;
pub mod feedback;
pub mod first_setup;
pub mod github;
mod host;
pub mod introduction;
pub mod library;
pub mod mcp_servers;
mod models;
pub mod new_session;
pub mod old_settings;
pub mod other_devices;
pub mod paths;
pub mod plugin_sign_ins;
pub mod plugins;
pub mod provider_changes;
pub mod provider_health;
pub mod providers_setup;
pub mod remote_servers;
pub mod router_services;
pub mod routines;
pub mod routing_setup;
pub mod server_folders;
pub mod servers;
pub mod session_changes;
pub mod session_files;
pub mod session_memories;
pub mod session_removal;
pub mod session_tasks;
pub mod side_chat;
pub mod spawn_cards;
pub mod telemetry;
pub mod terminal;
pub mod ui_state;
pub mod updates;
pub mod voice;

pub use host::{BootError, Host, HostOptions, Link};
pub use models::{load_agents, ViewModels};
