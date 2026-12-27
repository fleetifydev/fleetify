//! Starting the embedded backend: its routers from the config and the
//! keychain, the bind, and the report of how it went.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_backend::access::ApiToken;
use fleetify_backend::intelligence::FleetIntelligence;
use fleetify_backend::services::routing::setup::RoutingSetup;
use fleetify_backend::session_backends::SessionBackend;
use fleetify_backend::ui::UiAssets;
use fleetify_desktop::{auth, runtime};
use tokio::sync::watch;

use crate::backend_ready::{self, BackendStart, StartFailure};
use crate::routing_setup;

/// How long the start waits for the signed-in user's id.
const USER_ID_WAIT: Duration = Duration::from_secs(5);
/// How often, and how many times, the routers that started without their keys
/// are tried again.
const ROUTER_RETRY_EVERY: Duration = Duration::from_secs(3);
const ROUTER_RETRIES: u32 = 60;

/// What the embedded backend runs with, which the binary that starts the app
/// picks.
pub struct AppParts {
    /// Fleet's logic (`fleetify_backend::ServeOptions::intelligence`).
    pub intelligence: Arc<dyn FleetIntelligence>,
    /// The other places whose sessions the app shows read-only
    /// (`fleetify_backend::ServeOptions::session_backends`).
    pub session_backends: Vec<Arc<dyn SessionBackend>>,
}

/// What [`start`] starts the backend with.
pub struct BackendOptions {
    /// The loopback port it binds ([`backend_ready::port_from_env`]).
    pub port: u16,
    /// The app's data folder, whose config names the connected routers.
    pub data_dir: Option<PathBuf>,
    /// The UI files it serves; none for an app that draws its own window.
    pub ui: Option<UiAssets>,
    /// The origins a web UI loads from, which the access guard allows. None
    /// for an app that draws its own window: it sends no `Origin`.
    pub app_origins: Vec<String>,
    /// This run's API token.
    pub api_token: ApiToken,
    /// What the binary picked.
    pub parts: AppParts,
    /// When the app started, for the log's `backend_bind_ms`.
    pub app_started: Instant,
}

/// Starts the backend in this process and reports on `report` whether it
/// bound. It then runs until the process ends.
///
/// The routers the user connected are resolved first, so the backend starts
/// with them registered. [`backend_ready::track`] has to know the port before
/// this runs.
pub async fn start(options: BackendOptions, report: watch::Sender<BackendStart>) {
    let BackendOptions {
        port,
        data_dir,
        ui,
        app_origins,
        api_token,
        parts: AppParts {
            intelligence,
            session_backends,
        },
        app_started,
    } = options;
    // Whether a connected router started without its key, the user's id not
    // known in time or the keychain not answering yet: it gets it once both
    // do (below).
    let mut routers_unresolved = false;
    let routing_setup = match &data_dir {
        Some(dir) => {
            // The window loads only once the backend is bound, so don't let a
            // slow or unreachable sign-in server hold it: ask for the user id
            // only when a connected router needs it, and not for long. Without
            // it the routers fall back to the built-in one until their
            // settings are next saved.
            let uid = if routing_setup::needs_user_id(dir) {
                let fetched = tokio::time::timeout(USER_ID_WAIT, auth::get_user_id()).await;
                if fetched.is_err() {
                    tracing::warn!(
                        "the sign-in server didn't answer in time; external routers start unresolved"
                    );
                }
                fetched.ok().flatten()
            } else {
                None
            };
            let setup = routing_setup::build(dir, uid.as_deref());
            routers_unresolved = setup.resolved.len() < routing_setup::connected_external(dir);
            setup
        }
        None => {
            tracing::warn!("app_data_dir unavailable; routing orchestrator boots with defaults");
            RoutingSetup::default()
        }
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let options = fleetify_backend::ServeOptions {
        ui,
        routing_setup,
        api_token,
        app_origins,
        intelligence,
        session_backends,
    };
    match fleetify_backend::serve(addr, options).await {
        Ok(handle) => {
            // Dropping the handle would stop the backend.
            std::mem::forget(handle);
            // backend_bind_ms splits the boot path: this is the phase from the
            // app's start to the backend's bind; cold_start_ms at the window
            // reveal is the total. (total − bind) is the webview-build +
            // URL-reachable wait. measure-first 2.1.
            tracing::info!(
                backend_bind_ms = app_started.elapsed().as_millis() as u64,
                "embedded backend up on {addr}"
            );
            let _ = report.send(BackendStart::Bound);
            // The routers that started without their keys get them once the
            // user's id is known: they would otherwise stay on the built-in
            // router until their settings are next saved, silently.
            if let (true, Some(dir)) = (routers_unresolved, data_dir) {
                runtime::spawn(resolve_routers_later(dir));
            }
        }
        Err(e) => {
            tracing::error!("backend failed to start: {e:#}");
            let _ = report.send(BackendStart::Failed(StartFailure::Backend(format!(
                "{e:#}"
            ))));
        }
    }
}

/// Hands the backend the external routers once all their keys resolve.
async fn resolve_routers_later(data_dir: PathBuf) {
    for _ in 0..ROUTER_RETRIES {
        tokio::time::sleep(ROUTER_RETRY_EVERY).await;
        let uid = tokio::time::timeout(USER_ID_WAIT, auth::get_user_id())
            .await
            .ok()
            .flatten();
        // Every connected router's key resolves now.
        let complete = uid.is_some()
            && routing_setup::build(&data_dir, uid.as_deref())
                .resolved
                .len()
                >= routing_setup::connected_external(&data_dir);
        if complete && backend_ready::bound_port().is_some() {
            tracing::info!("the external routers' keys resolve now: they get them");
            routing_setup::reload_backend(Some(&data_dir)).await;
            return;
        }
    }
    tracing::warn!(
        "the external routers' keys didn't resolve; they stay unresolved until their settings are saved"
    );
}
