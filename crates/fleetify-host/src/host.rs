//! The whole core in one process, for an app that draws its own window
//! (docs/native/adr/0003-process-model.md).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_backend::access::ApiToken;
use fleetify_backend::services::routing::orchestrator::RegisteredRouting;
use fleetify_backend::services::telemetry;
use fleetify_client::loopback::LoopbackTransport;
use fleetify_client::{Client, TransportError};
use fleetify_desktop::auth::{AuthHost, NoBearer};
use fleetify_desktop::events::EventSink;
use fleetify_desktop::host::{DesktopHost, HostFuture};
use fleetify_desktop::single_instance::{self, HomeLock, LockError, Start};
use fleetify_desktop::{
    auth, config, github_link, head_watcher, integrations_cache, logging, migration, pty, runtime,
};
use serde_json::Value;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{mpsc, watch};

use crate::backend::{AppParts, BackendOptions};
use crate::backend_ready::{self, BackendStart};
use crate::updates::{Updates, UpdatesFrom};
use crate::{account_services, backend, paths, providers_setup, routing_setup, servers};

/// How long a shutdown waits for the backend's headless browser to close.
const BROWSER_CLOSE_LIMIT: Duration = Duration::from_secs(10);
/// How often, and how many times, the backend's health route is asked before
/// the provider warm-up is given up.
const HEALTH_POLL_EVERY: Duration = Duration::from_millis(200);
const HEALTH_POLLS: u32 = 20;

/// What a [`Host`] boots with.
pub struct HostOptions {
    /// What the binary picked.
    pub parts: AppParts,
    /// Where the desktop services' events go.
    pub events: Arc<dyn EventSink>,
    /// The folder that holds `fleet.config.json`, or `None` to run on
    /// defaults and save nothing.
    pub data_dir: Option<PathBuf>,
    /// The log's folder, or `None` for the system's own, where the installed
    /// app's log and crash flag are.
    pub log_dir: Option<PathBuf>,
    /// What the process was started with, for the app that runs already.
    pub args: Vec<String>,
    pub updates: UpdatesFrom,
}

impl HostOptions {
    /// `parts` and `events`, with the app's own data folder.
    pub fn new(parts: AppParts, events: Arc<dyn EventSink>) -> Self {
        Self {
            parts,
            events,
            data_dir: paths::data_dir(),
            log_dir: None,
            args: single_instance::args(),
            updates: UpdatesFrom::default(),
        }
    }
}

/// Why nothing was booted.
#[derive(Debug, thiserror::Error)]
pub enum BootError {
    /// The app runs already, and shows itself now. This process is to end.
    #[error("Fleetify is already running")]
    HandedOver,
    /// Another app runs on this Fleetify home, and doesn't answer.
    #[error(transparent)]
    Home(#[from] LockError),
    #[error("couldn't start the app's threads: {0}")]
    Runtime(#[from] std::io::Error),
    #[error("couldn't make the client of the app's backend: {0}")]
    Client(#[from] TransportError),
}

/// The running core. A process has one: the backend, sign-in and the log are
/// the process's own.
///
/// End it with [`shutdown`](Self::shutdown). Dropping it instead counts as a
/// crash, which the next launch reports.
pub struct Host {
    runtime: Runtime,
    link: Link,
    /// Kept so the log's last lines are written.
    _log: Option<tracing_appender::non_blocking::WorkerGuard>,
    home: HomeLock,
    /// What the app was started with each time that it ran already.
    starts: Option<mpsc::UnboundedReceiver<Vec<String>>>,
}

impl Host {
    /// Starts everything on threads of its own and returns without waiting
    /// for the backend; [`started`](Self::started) says how that went.
    /// [`crate::environment::prepare`] comes first, at the top of `main`.
    pub fn boot(options: HostOptions) -> Result<Self, BootError> {
        let HostOptions {
            parts,
            events,
            data_dir,
            log_dir,
            args,
            updates,
        } = options;
        let app_started = Instant::now();
        // Before anything is written: the log's crash flag and the database
        // are the other app's if there is one.
        let folder = fleetify_core::fleetify_home();
        let (mut home, unlocked) = take_home(&folder, &args)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_name("fleetify-core")
            .enable_all()
            .build()?;

        let api_token = ApiToken::generate();
        let transport = LoopbackTransport::new(
            backend_ready::bound_port,
            api_token.as_str().to_owned(),
            Box::new(|renew| Box::pin(access_token(renew))),
        )?;
        // After what can fail: from here on, an end without a shutdown is a
        // crash.
        let log = match log_dir {
            Some(dir) => logging::init_in(dir),
            None => logging::init(paths::fallback_log_dir),
        };
        if let Some(error) = unlocked {
            tracing::warn!(
                %error,
                "Fleetify's folder couldn't be locked, so another app may open it too"
            );
        }
        let (tell, starts) = mpsc::unbounded_channel();
        let opened = home.on_start(&folder, move |args| {
            tracing::info!("started again while it runs; its window is to show");
            // Nobody listens once the app has quit.
            let _ = tell.send(args);
        });
        if let Err(error) = opened {
            tracing::warn!(%error, "starting Fleetify again won't show its window");
        }
        let services = Arc::new(Services {
            events,
            data_dir: data_dir.clone(),
            api_token: api_token.clone(),
        });
        // The services start work on this runtime, wherever they are called.
        runtime::set_handle(runtime.handle().clone());
        auth::set_host(services.clone());

        // Whether this launch opens the dashboard sync. An unreadable config
        // turns it off, for later launches too.
        let cloud_sync = data_dir.as_deref().is_some_and(|dir| {
            config::sweep_stale_temp_files(dir);
            config::startup_cloud_decision(dir)
        });
        runtime.spawn(migrate_keys(data_dir.clone()));

        // The only read of the variable; everything else asks `bound_port`.
        let port =
            backend_ready::port_from_env(std::env::var("FLEETIFY_BACKEND_PORT").ok().as_deref());
        let (report, started) = watch::channel(BackendStart::Pending);
        backend_ready::track(port, started.clone());
        let backend = BackendOptions {
            port,
            data_dir: data_dir.clone(),
            ui: None,
            app_origins: Vec::new(),
            api_token,
            parts,
            app_started,
        };
        runtime.spawn(backend::start(backend, report));

        github_link::register_mcp_renewer(services.clone());
        let updates = Updates::start(updates, data_dir.clone(), runtime.handle());
        runtime.spawn(warm_up(data_dir, port, cloud_sync, started.clone()));
        runtime.spawn(integrations_cache::prime_gh_cli());
        account_services::start();

        let link = Link {
            services,
            client: Client::new(Arc::new(transport)),
            started,
            handle: runtime.handle().clone(),
            updates,
        };
        Ok(Self {
            runtime,
            link,
            _log: log,
            home,
            starts: Some(starts),
        })
    }

    /// What the app's windows need of it.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Tells of each time that the app is started while it runs: its window is
    /// to show. The first caller gets it.
    pub fn starts(&mut self) -> Option<mpsc::UnboundedReceiver<Vec<String>>> {
        self.starts.take()
    }

    /// As [`Link::client`].
    pub fn client(&self) -> &Client {
        self.link.client()
    }

    /// As [`Link::started`].
    pub fn started(&self) -> watch::Receiver<BackendStart> {
        self.link.started()
    }

    /// As [`Link::handle`].
    pub fn handle(&self) -> &Handle {
        self.link.handle()
    }

    /// As [`Link::services`].
    pub fn services(&self) -> Arc<dyn DesktopHost> {
        self.link.services()
    }

    /// Ends the core as the app quits: stops what would outlive the process
    /// (terminals, the headless browser, the ssh connections) and marks the
    /// shutdown clean. Takes 10 s at most. A turn that runs ends with the
    /// process.
    ///
    /// # Panics
    ///
    /// When called from an async task.
    pub fn shutdown(mut self) {
        // Who starts the app now gets one of their own.
        self.home.leaves();
        head_watcher::shutdown();
        pty::kill_piped();
        // The timer is made inside the future: outside a runtime that panics.
        let closed = self.runtime.block_on(async {
            tokio::time::timeout(
                BROWSER_CLOSE_LIMIT,
                fleetify_backend::services::browser::shutdown(),
            )
            .await
        });
        if closed.is_err() {
            tracing::warn!("the headless browser didn't close in time at exit");
        }
        fleetify_backend::services::remote::shutdown_masters();
        logging::mark_clean_shutdown();
        // Blocking work that still runs, a keychain read say, isn't waited
        // for.
        self.runtime.shutdown_background();
        // It waits for this process.
        self.link.updates.go_on();
        // So the home stays this process's until it is gone.
        std::mem::forget(self.home);
    }
}

/// What an app's windows need of its [`Host`] while it runs. Cheap to clone. It
/// doesn't keep the host.
#[derive(Clone)]
pub struct Link {
    services: Arc<Services>,
    client: Client,
    started: watch::Receiver<BackendStart>,
    handle: Handle,
    updates: Updates,
}

impl Link {
    /// The client of this process's backend. Its calls fail with
    /// [`TransportError::NotUp`] until the backend has bound.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// How the backend's start goes: pending, bound, or failed and why.
    pub fn started(&self) -> watch::Receiver<BackendStart> {
        self.started.clone()
    }

    /// The app's own updates.
    pub fn updates(&self) -> &Updates {
        &self.updates
    }

    /// The runtime the core works on, for the app's own async work.
    pub fn handle(&self) -> &Handle {
        &self.handle
    }

    /// The app as the desktop services ask for it.
    pub fn services(&self) -> Arc<dyn DesktopHost> {
        self.services.clone()
    }

    /// Hands the backend over to whoever is signed in now, or to nobody. It
    /// comes after each sign-in and sign-out that the app asked for; the
    /// desktop services do it themselves after the others.
    pub(crate) fn identity_changed(&self) -> impl Future<Output = ()> + Send + 'static {
        let services = self.services.clone();
        async move { services.identity_changed().await }
    }
}

/// Takes the home for this process. Where it can't be locked, as on a file system without
/// locks, the app goes on all the same, and this also returns why. If the home can't be
/// used at all, the backend says so later, in the app's window.
fn take_home(
    folder: &Path,
    args: &[String],
) -> Result<(HomeLock, Option<std::io::Error>), BootError> {
    let (start, unlocked) = match single_instance::start(folder, args) {
        Ok(start) => (start, None),
        Err(LockError::Io(error)) => (single_instance::start_unlocked(folder, args), Some(error)),
        Err(held @ LockError::Held) => return Err(held.into()),
    };
    match start {
        Start::First(home) => Ok((home, unlocked)),
        Start::HandedOver => Err(BootError::HandedOver),
    }
}

/// The user's access token for the app's own client, a new one with `renew`.
async fn access_token(renew: bool) -> Result<String, TransportError> {
    let token = auth::access_token_or_reason(renew).await;
    token.map_err(|why| match why {
        NoBearer::SignedOut => TransportError::SignedOut,
        NoBearer::Refused => {
            // Ends the sign-in, which the app hears of. Not in this call: it
            // is over as soon as the app lets go of the user's view models.
            fleetify_desktop::runtime::spawn(auth::handle_remote_sign_out());
            TransportError::SignedOut
        }
        NoBearer::Unreachable => TransportError::SignInUnreachable,
    })
}

/// What the desktop services ask of the app.
struct Services {
    events: Arc<dyn EventSink>,
    data_dir: Option<PathBuf>,
    api_token: ApiToken,
}

impl EventSink for Services {
    fn emit(&self, event: &str, payload: Value) {
        self.events.emit(event, payload);
    }
}

impl AuthHost for Services {
    /// The colour of the page the browser shows after a sign-in. The window
    /// that has one gives it once there is a window (M5, M6).
    fn tint(&self) -> Option<String> {
        None
    }

    /// Replaces what the backend holds for the last user: closes their
    /// servers and drops their GitHub token, then hands over the keys,
    /// routers and token of whoever is signed in now.
    fn identity_changed(&self) -> HostFuture<'_, ()> {
        Box::pin(async {
            fleetify_backend::services::clone::set_github_token(None);
            fleetify_backend::services::mcp::github::clear();
            // The backend looks the user's keys and servers up by their row,
            // which on a first sign-in this makes.
            providers_setup::ensure_backend_user(&self.api_token).await;
            servers::close_other_accounts_servers().await;
            self.reload_providers().await;
            self.reload_routing().await;
            if auth::get_user_id().await.is_some() {
                github_link::push_clone_token().await;
            }
        })
    }
}

impl DesktopHost for Services {
    fn data_dir(&self) -> Option<PathBuf> {
        self.data_dir.clone()
    }

    fn reload_providers(&self) -> HostFuture<'_, ()> {
        Box::pin(providers_setup::reload_backend(self.data_dir.as_deref()))
    }

    fn reload_routing(&self) -> HostFuture<'_, ()> {
        Box::pin(routing_setup::reload_backend(self.data_dir.as_deref()))
    }

    fn registered_routing(&self) -> HostFuture<'_, Option<RegisteredRouting>> {
        Box::pin(routing_setup::registered_on_backend())
    }

    fn test_router<'a>(&'a self, id: &'a str) -> HostFuture<'a, Result<(), String>> {
        Box::pin(routing_setup::test_on_backend(id))
    }
}

/// Moves keys an old version kept in the config to the keychain. The backend
/// may have been handed its keys before they were there, so it gets them
/// again.
async fn migrate_keys(data_dir: Option<PathBuf>) {
    if migration::migrate_api_keys_to_keychain(data_dir.as_deref()).await {
        providers_setup::reload_backend(data_dir.as_deref()).await;
    }
}

/// Opens the telemetry gates the user left open, then hands the backend its
/// keys once it is up, so the first turn doesn't meet a backend without them.
async fn warm_up(
    data_dir: Option<PathBuf>,
    port: u16,
    cloud_sync: bool,
    started: watch::Receiver<BackendStart>,
) {
    // First, so the backend's early events aren't lost.
    if let Some(dir) = &data_dir {
        if config::telemetry_from(&config::load_config_from(dir)).posthog_enabled {
            telemetry::posthog::set_enabled(true);
        }
    }
    if cloud_sync {
        telemetry::set_cloud_enabled(true).await;
    }

    // Keys go only to the app's own backend, so not before it has bound:
    // until then whatever answers on the port is something else.
    if backend_ready::wait_until_bound(started).await {
        // On its own: the keychain and `gh` can take a while.
        tokio::spawn(github_link::push_clone_token());
        let health = backend_ready::health_url(&port.to_string());
        if backend_ready::wait_for_backend(&health, HEALTH_POLLS, HEALTH_POLL_EVERY).await {
            providers_setup::warm_providers_at_boot(data_dir.as_deref()).await;
        } else {
            tracing::warn!("backend health check timed out; skipping the provider warm-up");
        }
    } else {
        tracing::warn!("the embedded backend didn't start; skipping the provider warm-up");
    }

    // Closes the sync's gate if it was to stay off, or the saved choice
    // doesn't say on any more. It never opens it.
    let still_on = cloud_sync
        && data_dir
            .as_deref()
            .is_some_and(|dir| config::saved_cloud_choice(dir) == Some(true));
    crate::telemetry::finish_cloud_sync_restore(still_on).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_goes_on_without_a_lock_where_the_home_has_none() {
        // A folder in the place of the lock's file: it can't be opened to lock it.
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("app.lock")).unwrap();
        let (_home, unlocked) = take_home(home.path(), &[]).unwrap();
        assert!(unlocked.is_some(), "the log isn't told of it");
    }

    #[test]
    fn a_home_with_locks_is_locked() {
        let home = tempfile::tempdir().unwrap();
        let (_home, unlocked) = take_home(home.path(), &[]).unwrap();
        assert!(unlocked.is_none(), "{unlocked:?}");
        let second = single_instance::lock_home(home.path());
        assert!(matches!(second, Err(LockError::Held)), "{second:?}");
    }
}
