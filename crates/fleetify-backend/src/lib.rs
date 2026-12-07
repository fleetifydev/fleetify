//! Embedded Fleetify backend (FastAPI 1:1). `serve()` builds config + the
//! sqlx pool + JWKS auth + the SessionManager, runs the lifespan stale-reset,
//! then binds an axum server on a background tokio task; the Tauri shell
//! calls it from its setup hook.

// Every `unsafe` block says why it is sound.
#![warn(clippy::undocumented_unsafe_blocks)]

mod boot;
mod http;
mod log_budget;

pub mod access;
pub mod agentic;
pub mod app_state;
pub mod auth;
pub mod bridges;
pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod intelligence;
pub mod models;
pub mod open_external;
pub mod providers;
pub mod routers;
pub mod services;
pub mod session_backends;
pub mod session_manager;
#[cfg(any(test, feature = "test-util"))]
pub mod test_support;
pub mod ui;
pub mod websocket;

use std::net::SocketAddr;

use tokio::sync::oneshot;

pub use boot::{reset_errored_sessions, serve};
pub use http::{app, HEALTH_PATH};

pub struct ServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
    /// Trigger graceful shutdown (mirrors FastAPI lifespan teardown).
    pub fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// What [`serve`] starts with.
pub struct ServeOptions {
    /// The release UI's files, which the shell embeds in the binary and the
    /// backend serves on its own origin ([`ui`]). `None` serves the API
    /// only: a debug build loads its UI from the Vite dev server.
    pub ui: Option<ui::UiAssets>,
    /// The external routers to hydrate the routing orchestrator with. The
    /// Tauri shell composes it from `fleet.config.json` + the per-user
    /// keychain, so the backend stays Tauri-agnostic.
    pub routing_setup: services::routing::setup::RoutingSetup,
    /// This run's API token. The shell gives the same token to the renderer.
    pub api_token: access::ApiToken,
    /// The origins the app's UI loads from besides the backend's own: in a
    /// debug build, the Vite dev server's (`http://localhost:<VITE_PORT>`).
    /// The access guard refuses a request whose `Origin` is neither one of
    /// these nor the backend's ([`access::app_origins`]), and the
    /// browser never opens their loopback ports ([`services::browser_url`]).
    pub app_origins: Vec<String>,
    /// Fleet's logic, or the build without it ([`intelligence`]).
    pub intelligence: std::sync::Arc<dyn intelligence::FleetIntelligence>,
    /// The other places whose sessions the app shows read-only
    /// ([`session_backends`]). Empty in this repository's build.
    pub session_backends: Vec<std::sync::Arc<dyn session_backends::SessionBackend>>,
}

impl ServeOptions {
    /// For callers that don't have hydrated router credentials (tests,
    /// headless dev runs): no UI files, and external routers stay
    /// un-registered — only builtin + DirectGateway are available, and the
    /// master toggle defaults to OFF.
    pub fn api_only(api_token: access::ApiToken) -> Self {
        Self {
            ui: None,
            routing_setup: services::routing::setup::RoutingSetup::default(),
            api_token,
            app_origins: Vec::new(),
            intelligence: intelligence::default(),
            session_backends: Vec::new(),
        }
    }
}
