//! The Tauri commands behind `window.fleetify` and `window.electronAPI`
//! (src/preload.js), one module per topic: auth, settings, the OS (links,
//! editors, clipboard, dialogs), the window, files, git and GitHub,
//! installers, PTYs, terminals on a server, voice, logs, routers, providers
//! and Ollama. The
//! Browser panel's commands live with the panel (`shell::browser_embed`),
//! and the updater's with the updater.

pub mod account;
pub mod auth;
pub mod diagnostics;
pub mod fs;
pub mod git;
pub mod git_ai;
pub mod github;
pub mod installers;
pub mod ollama;
pub mod providers;
pub mod pty;
pub mod remote;
pub mod routers;
pub mod settings;
pub mod system;
pub mod voice;
pub mod window;
