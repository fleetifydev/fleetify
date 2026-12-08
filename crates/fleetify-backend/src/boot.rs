//! What a start does: [`serve`] and the pieces it is built of.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::oneshot;

use self::db_path::resolve_db_path;
use self::state::{normalize_legacy_verbatim_project_paths, reset_stale_session_state};
use crate::http::{self, app};
use crate::{access, auth, bridges, config, db, routers, services, session_manager};
use crate::{ServeOptions, ServerHandle};

mod db_path;
mod routing_setup;
mod state;
mod warmup;

pub use state::reset_errored_sessions;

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
        intelligence,
        session_backends,
    } = opts;
    // Code without the app's state reaches it through the process.
    crate::intelligence::install(intelligence.clone());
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
    // Routing orchestrator: the intelligence's fallback decision router +
    // DirectGateway are the always-present defaults. External routers
    // (Not Diamond, Weave, LiteLLM) are hydrated below from `routing_setup`
    // — the Tauri shell composed it from fleet.config.json + the per-user
    // keychain before calling us. Master toggle reflects the user's saved
    // choice (default OFF for fresh installs).
    let routing = routing_setup::orchestrator(routing_setup, intelligence.as_ref());

    let remote = services::remote::RemoteManager::new(
        pool.clone(),
        services::remote::RemoteManagerConfig::production(),
    );
    // Bridges and dispatched turns, which have no `AppState`, start agents
    // on servers through it. A kill a dropped connection missed is sent
    // once that connection is back.
    remote.install_global();
    services::remote::run::finish_kills_on_connect(&remote);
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
        agent_scan_cache: services::provider_caches::AgentScanCache::default(),
        http_health_cache: services::provider_caches::HttpHealthCache::default(),
        remote,
        session_rt: session_rt.clone(),
        intelligence,
        session_backends: crate::session_backends::SessionBackends::new(session_backends),
    };
    // After the boot reconcile, before the first command: the runtime runs
    // every session's turns through the agent bridges. The runtime and the
    // state now hold each other; its `shutdown` lets go of the driver.
    state
        .session_rt
        .install_driver(Arc::new(services::session_runtime::ChatTurnDriver::new(
            state.clone(),
        )));
    // The reports of the tasks a session gave out reach it as a send of the
    // backend's own, through the runtime.
    state.intelligence.use_runtime(&state.session_rt);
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
        // OpenCode sub-agents written before OpenCode 2 get their `mode`.
        services::plugins::installer::mark_opencode_subagents();
        services::library::materialize::mark_opencode_subagents();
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

    // The tunnel's listener: agents on servers reach the token-checked MCP
    // routes through it, over each connection's reverse forward
    // (`routers::remote_tunnel`). Without it, run sessions that must ask
    // first are refused, as a server that refuses forwarding is.
    let (tunnel_stop_tx, tunnel_stop_rx) = oneshot::channel::<()>();
    serve_tunnel(state.clone(), tunnel_stop_rx).await;

    let router = app(state, ui, policy);
    tokio::spawn(http::serve_connections(
        listener,
        router,
        async move {
            let _ = shutdown_rx.await;
            let _ = tunnel_stop_tx.send(());
            // Writes what every session holds. A turn in flight is left as
            // the log shows it, for the next start to reconcile.
            session_rt.shutdown().await;
        },
        http::HEADER_READ_TIMEOUT,
    ));

    warmup::start(
        agent_scan_cache,
        poller_pool,
        poller_sm,
        poller_cfg,
        metrics_pool,
    )
    .await;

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

/// Binds the tunnel's listener on a loopback port of its own and serves
/// `routers::remote_tunnel` on it until `stop` resolves. A failed bind
/// leaves `tunnel::port` unset.
async fn serve_tunnel(state: routers::AppState, stop: oneshot::Receiver<()>) {
    let bound = match TcpListener::bind(("127.0.0.1", 0)).await {
        Ok(listener) => listener.local_addr().map(|addr| (listener, addr)),
        Err(e) => Err(e),
    };
    let (listener, addr) = match bound {
        Ok(bound) => bound,
        Err(e) => {
            tracing::warn!(error = %e, "remote: the tunnel's listener couldn't bind");
            return;
        }
    };
    services::remote::tunnel::set_port(addr.port());
    tokio::spawn(http::serve_connections(
        listener,
        routers::remote_tunnel::router(state),
        async move {
            let _ = stop.await;
        },
        http::HEADER_READ_TIMEOUT,
    ));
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
