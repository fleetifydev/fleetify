//! Embedded Fleetify backend (FastAPI 1:1). `serve()` builds config + the
//! sqlx pool + JWKS auth + the SessionManager, runs the lifespan stale-reset,
//! then binds an axum server on a background tokio task; the Tauri shell
//! calls it from its setup hook.

// Every `unsafe` block says why it is sound.
#![warn(clippy::undocumented_unsafe_blocks)]

mod http;
mod log_budget;

pub mod access;
pub mod agentic;
pub mod auth;
pub mod bridges;
pub mod config;
pub mod db;
pub mod models;
pub mod open_external;
pub mod providers;
pub mod routers;
pub mod services;
pub mod session_manager;
pub mod studio;
#[cfg(test)]
pub mod test_support;
pub mod ui;
pub mod websocket;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::oneshot;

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

/// Lifespan parity with `_reset_stale_session_state`: error sessions →
/// idle + cleared resume id ([`reset_errored_sessions`]). The sessions left in
/// a transient state are the session runtime's to settle, right after this
/// ([`services::session_runtime::reconcile_at_boot`]).
///
/// A row that is still `running` had a turn of Fleetify's cut off when the
/// app last stopped. Where the row mirrors a CLI transcript, that turn is
/// in the transcript, after the mirror's cursor, and Fleetify stored its
/// messages itself while it streamed. So the cursor moves to the end of the
/// transcript first, as it does at every other end of a turn
/// (`cli_sessions::guard::end_turn`): otherwise the mirror would take the
/// turn for the terminal's and store it a second time. This has to come
/// before the reset, because `running` (or `waiting`) is all that tells
/// which rows those are.
pub(crate) async fn reset_stale_session_state(pool: &sqlx::SqlitePool) {
    let cut_off: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM sessions WHERE status IN {} AND transcript_path IS NOT NULL",
        crate::models::session::TURN_STATUSES_SQL
    ))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!("could not look for the turns the last stop cut off: {e}");
        Vec::new()
    });
    for id in cut_off {
        if let Err(e) = services::cli_sessions::importer::advance_to_end(pool, &id).await {
            tracing::warn!(session = %id, "could not move the mirror past a cut-off turn: {e:#}");
        }
    }
    if let Err(e) = reset_errored_sessions(pool).await {
        tracing::warn!("could not reset the sessions that ended in an error: {e}");
    }
}

/// Put every session that ended in an error back to `idle`, at startup.
///
/// The error may have come from the CLI conversation the session was on, so
/// the session gives that conversation up and its next turn starts a new
/// one. A terminal-linked session can't: it mirrors a conversation of the
/// user's CLI and has to stay on it, so it keeps its upstream id.
pub async fn reset_errored_sessions(pool: &sqlx::SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "UPDATE sessions SET claude_session_id = \
         CASE WHEN {linked} THEN claude_session_id ELSE NULL END, status = 'idle' \
         WHERE status = 'error'",
        linked = services::cli_sessions::TERMINAL_LINKED_SQL
    ))
    .execute(pool)
    .await?;
    Ok(())
}

/// One-shot back-fix for Windows `\\?\`-prefixed `project_path` rows
/// stored before fleet-core's `strip_verbatim_prefix` landed at the
/// `canonicalize` sites. Without this, some ACP agents reject the
/// session/new with `-32603 EISDIR` because lstat treats `\\?\C:\…`
/// as a path with `C:` as its leaf component. No-op on non-Windows
/// targets and on pools that don't have any verbatim-prefixed rows.
async fn normalize_legacy_verbatim_project_paths(pool: &sqlx::SqlitePool) {
    #[cfg(windows)]
    {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, project_path FROM sessions WHERE project_path LIKE '\\\\?\\%'",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        for (id, raw) in rows {
            let stripped = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&raw))
                .to_string_lossy()
                .into_owned();
            if stripped != raw {
                tracing::info!(
                    target: "fleet-backend",
                    session_id = %id,
                    from = %raw,
                    to = %stripped,
                    "normalizing legacy verbatim project_path"
                );
                let _ = sqlx::query("UPDATE sessions SET project_path = ? WHERE id = ?")
                    .bind(&stripped)
                    .bind(&id)
                    .execute(pool)
                    .await;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pool;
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
        }
    }
}

/// Resolve the file-backed sessions DB path. Delegates the policy to
/// [`noauth_on_shared_home`] and [`resolve_db_path_in`] so it's unit-testable
/// without touching the process environment.
fn resolve_db_path(configured: &str) -> PathBuf {
    let fleetify_home_var = std::env::var("FLEETIFY_HOME").ok();
    resolve_db_path_in(
        configured,
        &fleetify_core::fleetify_home(),
        noauth_on_shared_home(auth::is_no_auth(), fleetify_home_var.as_deref()),
    )
}

/// Whether a no-auth run (`FLEETIFY_NOAUTH=1`, debug-only) is on the shared
/// home: `FLEETIFY_HOME` is unset or empty, as [`fleetify_core::fleetify_home`]
/// reads it. A `dev:tauri:wt` instance is no-auth by default but sets
/// `FLEETIFY_HOME`, so its home, and the `fleet.db` in it, are its own.
fn noauth_on_shared_home(no_auth: bool, fleetify_home_var: Option<&str>) -> bool {
    no_auth && fleetify_home_var.is_none_or(str::is_empty)
}

/// Pure resolution: an absolute configured path is used verbatim; a relative
/// one goes under `home`, never the working directory. With
/// `noauth_on_shared_home` the file name becomes `<stem>-noauth.<ext>`
/// (`fleet.db` → `fleet-noauth.db`), which keeps the no-auth "John Doe" stub
/// user's sessions out of the signed-in user's DB. Sharing one DB broke
/// cross-session dispatch: a dispatch target owned by one identity is
/// invisible to a caller scoped to the other.
fn resolve_db_path_in(configured: &str, home: &Path, noauth_on_shared_home: bool) -> PathBuf {
    let configured = Path::new(configured);
    if configured.is_absolute() {
        return configured.to_path_buf();
    }
    let path = home.join(configured);
    if !noauth_on_shared_home {
        return path;
    }
    let Some(stem) = path.file_stem() else {
        return path;
    };
    let mut name = stem.to_os_string();
    name.push("-noauth");
    if let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    path.with_file_name(name)
}

/// The app's own loopback ports: the backend's, and the port of each of
/// `app_origins` on a loopback host.
fn app_loopback_ports(backend_port: u16, app_origins: &[String]) -> Vec<u16> {
    let mut ports = vec![backend_port];
    for origin in app_origins {
        let Ok(url) = url::Url::parse(origin) else {
            continue;
        };
        let loopback = match url.host() {
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if let Some(port) = url.port_or_known_default().filter(|_| loopback) {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    ports
}

/// Whether startup loads a `.env` file into the process environment. Only
/// debug builds do. `dotenvy` searches the working directory and its
/// ancestors, so a release build launched from a terminal inside some
/// project would otherwise pick up that project's `.env`.
pub(crate) fn should_load_dotenv(release_build: bool) -> bool {
    !release_build
}

/// `FLEETIFY_REQUIRE_API_TOKEN=1`: a debug build asks for the API token even
/// when it runs with `FLEETIFY_NOAUTH=1`. A release build never reads the
/// variable; it always asks ([`access::token_required`]).
fn api_token_forced() -> bool {
    cfg!(debug_assertions) && std::env::var("FLEETIFY_REQUIRE_API_TOKEN").as_deref() == Ok("1")
}

/// Bind `addr` and start serving on a background task, with the UI files,
/// external routers and API token in `opts`. The access guard
/// ([`access::guard`]) answers only requests addressed to the port actually
/// bound, and asks API requests for the token unless this is a debug build
/// running with `FLEETIFY_NOAUTH=1` (and without
/// `FLEETIFY_REQUIRE_API_TOKEN=1`). Both are read once, here.
pub async fn serve(addr: SocketAddr, opts: ServeOptions) -> anyhow::Result<ServerHandle> {
    let ServeOptions {
        ui,
        routing_setup,
        api_token,
        app_origins,
    } = opts;
    // Debug builds load the first `.env` found walking up from the working
    // directory (the workspace root's under `npm run dev:tauri`) into the
    // process environment. Existing env vars are NOT overridden — a real
    // shell-set value wins over the file. Powers single-source dev config
    // for POSTHOG_API_KEY and similar without forcing a wrapper shell
    // script. Release builds never read `.env`: a project's `.env` in the
    // launch directory must not configure Fleetify.
    if should_load_dotenv(!cfg!(debug_assertions)) {
        let _ = dotenvy::dotenv();
    }
    // Read the system's certificate store now, off this task, so the first
    // outbound request doesn't wait for it (slow on macOS). After the
    // `.env` load, which may set `SSL_CERT_FILE` in a debug build.
    fleetify_core::tls::preload_in_background();

    // Lifespan parity: one-shot ~/.fleet → ~/.fleetify migration.
    services::migration::migrate_fleet_to_fleetify();
    // Agy MCP entries a previous run wrote and never removed (a crash or a
    // kill mid-turn) carry its secret and the user's MCP tokens.
    bridges::antigravity::sweep_stale_fleet_mcp();

    // The built-in config: nothing comes from the working directory, which
    // for an installed app is wherever it was launched from.
    let cfg = config::AppConfig::load(None)?;
    // Sessions DB. Tests pin FLEET_DB_URL=sqlite::memory:. Otherwise a file
    // under the Fleetify home (`~/.fleetify/fleet.db`, or `$FLEETIFY_HOME`),
    // with its own name for a no-auth run on the shared home (see
    // `resolve_db_path_in`).
    let db_path = resolve_db_path(&cfg.database.path);
    // The home holds every transcript, clones' remotes, sign-ins and logs:
    // make it, and what an earlier version left with the default umask,
    // private before anything else is written.
    services::private_data::secure_data_home(&fleetify_core::fleetify_home(), &db_path);
    let pool = match std::env::var("FLEET_DB_URL") {
        Ok(url) => db::init_pool(&url).await?,
        Err(_) => db::init_pool_at(&db_path).await?,
    };
    // The session runtime's log: a file beside the sessions DB, or in memory
    // when `FLEET_DB_URL` pins the DB. A file that can't be opened is set
    // aside inside `open_log_store`; this fails only when not even an
    // in-memory log opens.
    let log_store = if std::env::var("FLEET_DB_URL").is_ok() {
        services::session_runtime::open_log_store(None).await?
    } else {
        let log = services::session_runtime::runtime_db_path(&resolve_db_path(&cfg.database.path));
        services::session_runtime::open_log_store(Some(log.as_path())).await?
    };
    let session_rt = fleetify_session_runtime::Supervisor::new(
        log_store,
        fleetify_session_runtime::RuntimeConfig::default(),
        Arc::new(fleetify_session_runtime::SystemClock),
    );
    reset_stale_session_state(&pool).await;
    // Before the first command reaches the runtime, and before its driver is
    // installed: the turns the last run left in flight are marked
    // interrupted, and their sessions told.
    services::session_runtime::reconcile_at_boot(&pool, &session_rt).await;
    normalize_legacy_verbatim_project_paths(&pool).await;
    // The app's shell is asked for git setup by folder alone, and must not
    // do it in the folder of a session that runs in a terminal: it asks
    // these rows.
    services::cli_sessions::attach_pool(&pool);
    // One-shot rewrite of `sessions.model_name` rows whose pinned id was
    // dropped from the provider catalog by Tasks 7+8. Idempotent — once
    // every row points at a live id this becomes a no-op. Runs before
    // the HTTP server binds so the first chat turn after boot can't race
    // against an un-migrated row.
    services::session_migrations::migrate_orphaned_model_names(&pool).await;

    let auth_cfg = Arc::new(auth::AuthConfig::from_env());
    let jwks = auth::default_jwks_cache(&auth_cfg.jwks_url);
    // The loopback secret for `/api/internal/*`, in process memory only
    // (`services::internal_auth`): the fleet sidecars get it by name in
    // their own env, the shell through the accessor.
    let internal_secret = Arc::new(services::internal_auth::internal_secret().to_string());
    // Routing orchestrator: BuiltInRouter (capability-matrix backed) +
    // DirectGateway are the always-present defaults. External routers
    // (Not Diamond, Weave, LiteLLM) are hydrated below from `routing_setup`
    // — the Tauri shell composed it from fleet.config.json + the per-user
    // keychain before calling us. Master toggle reflects the user's saved
    // choice (default OFF for fresh installs).
    let routing = {
        use parking_lot::RwLock;
        use services::routing::capability_matrix::CapabilityMatrix;
        use services::routing::decision::builtin::BuiltInRouter;
        use services::routing::decision::registry::DecisionRouterRegistry;
        use services::routing::proxy::direct::DirectGateway;
        use services::routing::proxy::registry::ProxyGatewayRegistry;
        use services::routing::traits::{DecisionRouter, ProxyGateway};
        use services::routing::RoutingOrchestrator;

        // Capability matrix is best-effort: the built-in config/agents.toml
        // is pinned by a unit test, but a parse failure still shouldn't kill
        // the backend. The built-in router degrades to "no candidates"
        // (still returns a defensive fallback decision) when its matrix is
        // empty.
        let matrix = CapabilityMatrix::load_default().unwrap_or_else(|e| {
            tracing::warn!(
                target: "fleet-backend",
                error = %e,
                "routing: capability matrix load failed; using empty matrix"
            );
            CapabilityMatrix {
                agents: Default::default(),
            }
        });
        let builtin: Arc<dyn DecisionRouter> = Arc::new(BuiltInRouter::new(matrix));
        let dr = Arc::new(RwLock::new(DecisionRouterRegistry::new(builtin)));
        let direct: Arc<dyn ProxyGateway> = Arc::new(DirectGateway);
        let pr = Arc::new(RwLock::new(ProxyGatewayRegistry::new(direct)));
        let orch = Arc::new(RoutingOrchestrator::new(dr, pr, false));

        // Hydrate external routers from the supplied setup. Walk the
        // resolved-credentials map, register the right router type per
        // known id, then apply the saved active selections + master
        // toggle. Unknown ids are logged + skipped so a stale config
        // entry can't brick the backend.
        {
            use services::routing::decision::notdiamond::NotDiamondRouter;
            use services::routing::decision::weave::{WeaveDecisionRouter, DEFAULT_MANAGED_URL};
            use services::routing::proxy::litellm::LiteLLMGateway;
            use services::routing::proxy::weave::WeaveProxyGateway;

            for (id, cred) in routing_setup.resolved.iter() {
                match id.as_str() {
                    "notdiamond" => {
                        let r = NotDiamondRouter::new(cred.api_key.clone());
                        orch.register_decision(Arc::new(r));
                    }
                    "weave" => {
                        let base = cred
                            .base_url
                            .clone()
                            .unwrap_or_else(|| DEFAULT_MANAGED_URL.to_string());
                        let dec =
                            WeaveDecisionRouter::with_base_url(cred.api_key.clone(), base.clone());
                        let prx = WeaveProxyGateway::new(cred.api_key.clone(), base);
                        orch.register_decision(Arc::new(dec));
                        orch.register_proxy(Arc::new(prx));
                    }
                    "litellm" => {
                        let base = cred
                            .base_url
                            .clone()
                            .unwrap_or_else(|| "http://localhost:4000".to_string());
                        let prx = LiteLLMGateway::new(cred.api_key.clone(), base);
                        orch.register_proxy(Arc::new(prx));
                    }
                    other => {
                        tracing::warn!(
                            target: "fleet-backend",
                            router_id = %other,
                            "routing: unknown router id in setup; skipping"
                        );
                    }
                }
            }

            // Apply saved active selections — log+ignore failures so a
            // disconnected router that's still pinned in config falls
            // back to builtin / none-proxy via the registry's `active()`
            // accessor (which defensively returns the immortal default
            // when the saved active id is unregistered).
            if !routing_setup.active_decision_router.is_empty()
                && routing_setup.active_decision_router != "builtin"
            {
                if let Err(e) = orch.set_active_decision(&routing_setup.active_decision_router) {
                    tracing::warn!(
                        target: "fleet-backend",
                        router_id = %routing_setup.active_decision_router,
                        error = %e,
                        "routing: saved active decision router not registered; using builtin"
                    );
                }
            }
            if !routing_setup.active_proxy_gateway.is_empty()
                && routing_setup.active_proxy_gateway != "none-proxy"
            {
                if let Err(e) = orch.set_active_proxy(&routing_setup.active_proxy_gateway) {
                    tracing::warn!(
                        target: "fleet-backend",
                        gateway_id = %routing_setup.active_proxy_gateway,
                        error = %e,
                        "routing: saved active proxy gateway not registered; using none-proxy"
                    );
                }
            }

            orch.set_enabled(routing_setup.enabled);
            tracing::info!(
                target: "fleet-backend",
                enabled = routing_setup.enabled,
                resolved = routing_setup.resolved.len(),
                active_decision = %routing_setup.active_decision_router,
                active_proxy = %routing_setup.active_proxy_gateway,
                "routing: orchestrator hydrated"
            );
        }

        orch
    };

    let remote = services::remote::RemoteManager::new(
        pool.clone(),
        services::remote::RemoteManagerConfig::production(),
    );
    let state = routers::AppState {
        auth: auth::AuthState {
            pool,
            cfg: auth_cfg,
            jwks,
        },
        app_cfg: Arc::new(cfg),
        sm: session_manager::session_manager(),
        internal_secret: internal_secret.clone(),
        shell_secret: Arc::new(services::internal_auth::shell_secret().to_string()),
        routing,
        permission_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        ask_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        agent_scan_cache: routers::providers::AgentScanCache::default(),
        http_health_cache: routers::providers::HttpHealthCache::default(),
        remote,
        session_rt: session_rt.clone(),
    };
    // After the boot reconcile, before the first command: the runtime runs
    // every session's turns through the agent bridges. The runtime and the
    // state now hold each other; its `shutdown` lets go of the driver.
    state
        .session_rt
        .install_driver(Arc::new(services::session_runtime::ChatTurnDriver::new(
            state.clone(),
        )));
    // A mission's reports reach its caller as a send of the backend's own,
    // through the runtime (`fleet_mission`).
    services::fleet_mission::use_runtime(&state.session_rt);
    let listener = TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    // Pin the loopback URL the spawned MCP sidecars (and the in-process
    // fleet_permission MCP-over-HTTP server) resolve, to the port we ACTUALLY
    // bound. Worktree dev runs on a non-default port (e.g. 8862). The URL is
    // always this bind: an inherited FLEETIFY_BACKEND_URL could send the
    // secret somewhere else.
    services::internal_auth::set_bound_port(local_addr.port());
    // The browser never opens the backend itself, nor the dev server
    // (services::browser_url).
    services::browser_url::set_app_ports(app_loopback_ports(local_addr.port(), &app_origins));
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let agent_scan_cache = state.agent_scan_cache.clone();
    // Captured before `state` is moved into `app(..)` so the terminal
    // sessions poller (started below) works off the same pool / manager.
    let poller_pool = state.auth.pool.clone();
    let metrics_pool = state.auth.pool.clone();
    let poller_sm = state.sm;
    let poller_cfg = state.app_cfg.clone();
    let token_required = access::token_required(
        !cfg!(debug_assertions),
        auth::is_no_auth(),
        api_token_forced(),
    );
    tracing::info!(
        target: "fleet-backend",
        api_token_required = token_required,
        "access policy"
    );
    let policy = access::AccessPolicy {
        port: local_addr.port(),
        origins: access::app_origins(local_addr.port(), &app_origins),
        token: api_token,
        token_required,
        refusal_log: Default::default(),
    };
    // One-shot migrations of the MCP registry, stored sign-ins and plugin
    // records. They run before the server takes requests and before the MCP
    // status warm-up below, so nothing starts from the old state.
    if std::env::var("FLEET_DB_URL")
        .ok()
        .as_deref()
        .unwrap_or("")
        .ne("sqlite::memory:")
    {
        services::mcp_registry::purge_legacy_builtin_seeds();
        // Plugins installed before their files and MCP servers were
        // recorded get them recorded, once.
        services::plugins::installer::record_legacy_installs();
        // Retry what earlier removals couldn't take out.
        services::plugins::installer::retry_leftovers_at_startup();
        // Sign-ins stored before secrets were bound get bound, once, to the
        // server their name points at now, except under a name a plugin
        // owns: those sign in again.
        // `is_plugin_owned` fails closed when the plugin state can't be read.
        let registry = services::mcp_registry::list_all();
        let plugin_owned = registry
            .keys()
            .filter(|name| services::plugins::state::is_plugin_owned(name))
            .cloned()
            .collect();
        services::mcp_secrets::bind_unbound(&registry, &plugin_owned);
    }

    let router = app(state, ui, policy);
    tokio::spawn(http::serve_connections(
        listener,
        router,
        async move {
            let _ = shutdown_rx.await;
            // Writes what every session holds. A turn in flight is left as
            // the log shows it, for the next start to reconcile.
            session_rt.shutdown().await;
        },
        http::HEADER_READ_TIMEOUT,
    ));

    // Warm the CLI agent scan cache so Settings → Agents renders
    // instantly on first open. Best-effort: any failure logs and the
    // first scan endpoint call falls back to a live scan.
    tokio::spawn(async move {
        let snapshot = routers::providers::scan_all_agents().await;
        agent_scan_cache.set(snapshot).await;
        tracing::debug!("agent_scan_cache: warmed at startup");
        // Pre-warm Hermes' multi-provider model catalog so the model picker
        // shows real providers + models on first open instead of flashing the
        // static "Hermes (configured model)" placeholder while discovery runs.
        routers::providers::prewarm_hermes_models().await;
    });

    // Show the Claude Code sessions that run in the user's terminals, or
    // under Claude's background supervisor, as Fleet rows, and mirror their
    // transcripts into the rows' messages. "Show sessions from terminals" in
    // Settings turns it off; FLEETIFY_CLAUDE_BG_AUTODETECT=0 keeps it from
    // starting at all (the rows an earlier run left open are still closed,
    // once), and FLEETIFY_CLAUDE_BG_POLL_MS sets how often the sessions are
    // listed (default 5000, floored at 2000).
    services::cli_sessions::poller::spawn(poller_pool, poller_sm, poller_cfg);

    // Rebuild the turns of the sessions whose messages changed while the app was closed (and,
    // the first time, of every session), so the first metrics asked for are quick.
    tokio::spawn(async move {
        let read = services::metrics::derive::sync(&metrics_pool).await;
        tracing::info!(target: "metrics", sessions = read, "derived turns brought up to date");
    });

    // Warm the remote model catalog (fleetify.dev/api → jsDelivr) at boot so the
    // composer's model picker shows the live, up-to-date lineup on first open
    // instead of the embedded snapshot baseline until the lazy on-open fetch
    // returns. Own task (not chained after the agent scan above) so the network
    // fan-out runs in parallel with the local agent probing. Best-effort +
    // non-blocking: offline self-degrades to the snapshot, never stalls boot.
    tokio::spawn(async {
        routers::providers::prewarm_remote_catalog().await;
        tracing::debug!("remote_catalog_cache: warmed at startup");
    });

    // Take the GitHub token out of the origin URL of clones earlier versions
    // made (`clone::sweep_stored_tokens`), once, in the background and a
    // little after startup: the shell pushes the token in by then, which
    // turning a partial clone of a private repository into a full one needs.
    // Best-effort: a clone it can't fix gets fixed the next time it's used.
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        services::clone::sweep_stored_tokens().await;
    });
    // Prune plugin backups older than 30 days, off the request path.
    if std::env::var("FLEET_DB_URL")
        .ok()
        .as_deref()
        .unwrap_or("")
        .ne("sqlite::memory:")
    {
        tokio::task::spawn_blocking(services::plugins::installer::prune_old_backups);
    }

    // Warm MCP server statuses at boot so Settings → Tools & MCPs and the
    // composer show real connection state on first open instead of "Unknown"
    // until the user clicks Test connection. Best-effort: a failed probe just
    // caches a failed/auth_needed status the UI surfaces honestly.
    tokio::spawn(async {
        crate::services::mcp_status::warm_all().await;
        tracing::debug!("mcp_status_cache: warmed at startup");
    });

    // Telemetry pipeline — outbox init + heartbeat loop. Best-effort:
    // a failed outbox init logs and continues so a busted home dir
    // doesn't kill the backend; emit_* sites will see "telemetry outbox
    // not initialised" and skip enqueue gracefully.
    //
    // FLEETIFY_NOAUTH=1 skips the heartbeat loop entirely — emit_* is
    // also short-circuited so the outbox stays empty.
    if crate::auth::is_no_auth() {
        tracing::info!("telemetry: disabled (FLEETIFY_NOAUTH=1)");
    } else if let Err(e) = services::telemetry::outbox::init().await {
        tracing::warn!("telemetry: outbox init failed: {e} (telemetry disabled)");
    } else {
        tokio::spawn(services::telemetry::run_heartbeat_loop());
        // PostHog sink: independent from the Fleetify cloud outbox.
        // No-op without a project key: POSTHOG_API_KEY from the
        // environment, else the one compiled in at build time
        // (`posthog::project_key`). The runtime gate
        // (telemetry.posthog_enabled in fleet.config.json) is
        // controlled by the Tauri shell via the
        // `telemetry_set_posthog_enabled` command and starts closed.
        if let Err(e) = services::telemetry::posthog::init().await {
            tracing::warn!("telemetry: posthog init failed: {e} (posthog sink disabled)");
        }
        // Backend lifecycle bookend. Fires AFTER posthog::init so the
        // worker is live to pick it up. No-op when the runtime gate
        // is closed — but if the user has opted in (set via the Tauri
        // shell after this returns), it becomes the very first event
        // of the session.
        let version = env!("CARGO_PKG_VERSION");
        let platform = if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unknown"
        };
        services::telemetry::emitters::emit_app_started(version, platform).await;
    }

    // Fleet built-in MCP servers (fleet_memory / fleet_dispatch /
    // fleet_reveng) are NOT seeded into ~/.fleetify/mcp_servers.json.
    // ClaudeBridge::builtin_mcp_config splices them into the per-spawn
    // --mcp-config JSON instead, so the user-facing /api/mcp/servers
    // list shows ONLY the MCPs the user explicitly added — matching
    // the Python sdk_bridge.py behaviour where builtins live in-process
    // and never appear in the persisted registry. One-shot migration
    // strips stale `builtin: true` rows from registries written by
    // older builds so upgrades don't leave the user with phantom MCPs
    // they can't delete from the UI.

    tracing::info!("fleetify-backend listening on http://{local_addr}");
    Ok(ServerHandle {
        local_addr,
        shutdown_tx: Some(shutdown_tx),
    })
}

#[cfg(test)]
mod stale_state_tests {
    use super::reset_stale_session_state;
    use crate::services::cli_sessions::importer;
    use crate::session_manager::SessionManager;
    use serde_json::json;
    use std::path::Path;

    /// One transcript line in the key shape Claude Code writes, ended by
    /// its newline: a prompt (`user`) or a reply in words (`assistant`).
    fn line(uuid: &str, parent: Option<&str>, kind: &str) -> String {
        let content = match kind {
            "user" => json!(format!("prompt {uuid}")),
            _ => json!([{"type": "text", "text": format!("reply {uuid}")}]),
        };
        let mut line = json!({
            "type": kind,
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": kind, "content": content},
        })
        .to_string();
        line.push('\n');
        line
    }

    /// A Claude Code row in `status`, linked to a transcript of its own
    /// that holds one exchange of the terminal's, A and B.
    async fn linked(pool: &sqlx::SqlitePool, dir: &Path, id: &str, status: &str) {
        let transcript = dir.join(format!("{id}.jsonl"));
        let lines = [line("A", None, "user"), line("B", Some("A"), "assistant")];
        std::fs::write(&transcript, lines.concat()).expect("write the transcript");
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,status,transcript_path) \
             VALUES (?,?,'claude-code','claude-code','2026-11-27T08:00:00Z',?,?)",
        )
        .bind(id)
        .bind(id)
        .bind(status)
        .bind(transcript.to_str().expect("a UTF-8 path"))
        .execute(pool)
        .await
        .expect("insert session row");
    }

    async fn status_and_cursor(pool: &sqlx::SqlitePool, id: &str) -> (String, Option<i64>) {
        sqlx::query_as("SELECT status, transcript_offset FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("the row exists")
    }

    /// The transcript entries a row holds as messages, by upstream `uuid`.
    async fn imported(pool: &sqlx::SqlitePool, id: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT upstream_uuid FROM messages \
             WHERE session_id = ? AND upstream_uuid IS NOT NULL ORDER BY rowid",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .expect("read the messages")
    }

    /// The app stopped in the middle of a turn it ran on a mirrored row.
    /// Fleetify stored that turn's messages itself, and the transcript holds
    /// them too, after the mirror's cursor.
    #[tokio::test]
    async fn a_turn_cut_off_by_the_last_stop_is_not_mirrored_as_the_terminals() {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        let sm = SessionManager::for_tests();
        let dir = tempfile::tempdir().expect("a temp dir");
        linked(&pool, dir.path(), "cut-off", "idle").await;
        importer::import_session(&pool, &sm, "cut-off")
            .await
            .expect("the terminal's exchange is imported");
        // The turn: the status it left behind, and what its CLI wrote.
        sqlx::query("UPDATE sessions SET status = 'running' WHERE id = 'cut-off'")
            .execute(&pool)
            .await
            .expect("start the turn");
        let transcript = dir.path().join("cut-off.jsonl");
        let turn = [
            line("C", Some("B"), "user"),
            line("D", Some("C"), "assistant"),
        ];
        let mut all = std::fs::read(&transcript).expect("the transcript");
        all.extend_from_slice(turn.concat().as_bytes());
        std::fs::write(&transcript, &all).expect("append to the transcript");
        // No turn of Fleetify's ran on this one: what its transcript holds
        // and isn't imported yet is the terminal's.
        linked(&pool, dir.path(), "terminals", "idle").await;
        // And one that Fleetify ran a turn on without any transcript.
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,status) \
             VALUES ('plain','plain','claude-code','claude-code','2026-11-27T08:00:00Z','running')",
        )
        .execute(&pool)
        .await
        .expect("insert session row");

        reset_stale_session_state(&pool).await;
        let rt = crate::test_support::session_rt().await;
        crate::services::session_runtime::reconcile_at_boot(&pool, &rt).await;

        assert_eq!(
            status_and_cursor(&pool, "cut-off").await,
            ("idle".to_string(), Some(all.len() as i64))
        );
        assert_eq!(
            status_and_cursor(&pool, "terminals").await,
            ("idle".to_string(), None)
        );
        assert_eq!(
            status_and_cursor(&pool, "plain").await,
            ("idle".to_string(), None)
        );
        // The mirror takes nothing of the turn, and all of the other row's.
        for (id, stored, holds) in [("cut-off", 0, ["A", "B"]), ("terminals", 2, ["A", "B"])] {
            let count = importer::import_session(&pool, &sm, id)
                .await
                .expect("the import succeeds");
            assert_eq!(count, stored, "{id}");
            assert_eq!(imported(&pool, id).await, holds, "{id}");
        }
    }
}

#[cfg(test)]
mod app_port_tests {
    use super::app_loopback_ports;

    #[test]
    fn the_apps_loopback_ports_are_the_backends_and_its_loopback_origins() {
        let origins = |list: &[&str]| list.iter().map(|o| o.to_string()).collect::<Vec<_>>();
        assert_eq!(app_loopback_ports(8765, &[]), [8765]);
        assert_eq!(
            app_loopback_ports(8765, &origins(&["http://localhost:3000"])),
            [8765, 3000]
        );
        assert_eq!(
            app_loopback_ports(8765, &origins(&["http://127.0.0.1:8765"])),
            [8765]
        );
        assert_eq!(
            app_loopback_ports(8765, &origins(&["https://example.com", "not a url"])),
            [8765]
        );
    }
}

#[cfg(test)]
mod db_path_tests {
    use super::{noauth_on_shared_home, resolve_db_path_in};
    use std::path::{Path, PathBuf};

    #[test]
    fn no_auth_is_on_the_shared_home_unless_fleetify_home_is_set() {
        // A `dev:tauri:wt` instance is no-auth by default but sets
        // FLEETIFY_HOME, so it keeps `fleet.db` in a home of its own.
        for (no_auth, fleetify_home_var, want) in [
            (true, None, true),
            (true, Some(""), true),
            (true, Some("/x/.fleetify-wt-07"), false),
            (false, None, false),
        ] {
            assert_eq!(
                noauth_on_shared_home(no_auth, fleetify_home_var),
                want,
                "no_auth = {no_auth}, FLEETIFY_HOME = {fleetify_home_var:?}"
            );
        }
    }

    #[test]
    fn relative_path_goes_under_home() {
        let home = Path::new("/h/.fleetify");
        assert_eq!(
            resolve_db_path_in("fleet.db", home, false),
            home.join("fleet.db")
        );
    }

    #[test]
    fn no_auth_on_the_shared_home_gets_its_own_file() {
        let home = Path::new("/h/.fleetify");
        assert_eq!(
            resolve_db_path_in("fleet.db", home, true),
            home.join("fleet-noauth.db")
        );
        // Only the file name changes; without an extension it is `<stem>-noauth`.
        assert_eq!(
            resolve_db_path_in("db/sessions", home, true),
            home.join("db").join("sessions-noauth")
        );
    }

    #[test]
    fn absolute_path_used_verbatim() {
        let abs = if cfg!(windows) {
            r"C:\data\fleet.db"
        } else {
            "/data/fleet.db"
        };
        assert_eq!(
            resolve_db_path_in(abs, Path::new("/home/.fleetify"), true),
            PathBuf::from(abs)
        );
        assert_eq!(
            resolve_db_path_in(abs, Path::new("/home/.fleetify"), false),
            PathBuf::from(abs)
        );
    }
}

#[cfg(test)]
mod dotenv_tests {
    use super::should_load_dotenv;

    #[test]
    fn dotenv_is_read_only_by_debug_builds() {
        assert!(!should_load_dotenv(true));
        assert!(should_load_dotenv(false));
    }
}

#[cfg(test)]
mod api_token_tests {
    use super::api_token_forced;

    #[test]
    fn only_require_api_token_1_forces_the_token_and_only_in_debug_builds() {
        // The variable is process-wide: change it only under the crate's
        // env lock, and put back whatever was there before asserting.
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let prev = std::env::var_os("FLEETIFY_REQUIRE_API_TOKEN");
        std::env::set_var("FLEETIFY_REQUIRE_API_TOKEN", "1");
        let one = api_token_forced();
        std::env::set_var("FLEETIFY_REQUIRE_API_TOKEN", "true");
        let other = api_token_forced();
        std::env::remove_var("FLEETIFY_REQUIRE_API_TOKEN");
        let unset = api_token_forced();
        match prev {
            Some(v) => std::env::set_var("FLEETIFY_REQUIRE_API_TOKEN", v),
            None => std::env::remove_var("FLEETIFY_REQUIRE_API_TOKEN"),
        }
        assert_eq!(one, cfg!(debug_assertions));
        assert!(!other);
        assert!(!unset);
    }
}
