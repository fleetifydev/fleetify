//! What a start sets going in the background once the server takes
//! requests: the caches warmed, the terminal sessions poller, the derived
//! metrics, the sweeps, and telemetry.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::config::AppConfig;
use crate::services::provider_caches::AgentScanCache;
use crate::session_manager::SessionManager;
use crate::{routers, services};

/// Start the background work, in the order a start has always started it.
pub(super) async fn start(
    agent_scan_cache: AgentScanCache,
    poller_pool: SqlitePool,
    poller_sm: &'static SessionManager,
    poller_cfg: Arc<AppConfig>,
    metrics_pool: SqlitePool,
) {
    // The heartbeat lists the open sessions from the same database.
    let heartbeat_pool = poller_pool.clone();
    // Probe every installed CLI agent's models (Antigravity's `agy acp`,
    // Hermes' inventory, OpenCode, Grok Build, …) first thing, each on its
    // own: the renderer holds its splash for these lists
    // (ui/src/lib/startup-models.ts), so the model picker is right the first
    // time it opens instead of showing an agent's "(configured model)"
    // placeholder until a probe started on open comes back. Own task, not
    // chained after the agent scan below, so it doesn't wait on it.
    tokio::spawn(routers::providers::prewarm_agent_models());
    // Warm the CLI agent scan cache so Settings → Agents renders
    // instantly on first open. Best-effort: any failure logs and the
    // first scan endpoint call falls back to a live scan.
    tokio::spawn(async move {
        let snapshot = routers::providers::scan_all_agents().await;
        agent_scan_cache.set(snapshot).await;
        tracing::debug!("agent_scan_cache: warmed at startup");
    });

    // Show the Claude Code sessions that run in the user's terminals, or
    // under Claude's background supervisor, as Fleet rows, and mirror their
    // transcripts into the rows' messages. "Show sessions from other apps" in
    // Settings turns it off, and a provider's own switch under it turns off
    // that provider's part; FLEETIFY_CLAUDE_BG_AUTODETECT=0 keeps it from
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
        tokio::spawn(services::telemetry::run_heartbeat_loop(heartbeat_pool));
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
}
