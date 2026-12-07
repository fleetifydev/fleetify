# ADR-0003: Process model

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0004](0004-state-and-threads.md), [0008](0008-webview-strategy.md), [0011](0011-identity-and-secrets.md)

## Context

Today the Tauri process does everything: `setup()` in `src-tauri/src/lib.rs`
generates a per-run `ApiToken`, builds `ServeOptions { ui, routing_setup,
api_token, app_origins, intelligence }` and runs `fleetify_backend::serve` on
`127.0.0.1:<FLEETIFY_BACKEND_PORT or 8765>` as a tokio task. The renderer talks
to it over REST, one multiplexed WebSocket and an `EventSource` status stream,
and to the shell over 143 Tauri commands.

Others depend on the loopback backend staying where it is:

- the four MCP sidecars (`fleet-*-mcp`) and the agents' helper processes reach
  it with the backend's address and an internal secret from their environment
  (`crates/mcp-stdio`);
- the access guard (`crates/fleetify-backend/src/access.rs`) protects it: a
  request must be addressed to the backend's own host, a request with an
  `Origin` must come from one of `app_origins`, and an API request must carry
  the run's token in `X-Fleetify-Token` (WebSocket and `EventSource` URLs may
  carry it as the `api_token` query parameter);
- the legacy Tauri app keeps using it unchanged.

## Options

1. **Single process; the core in its own tokio runtime; the UI talks to the
   backend over loopback** (today's protocol, typed by `fleetify-client`).
2. **Single process; the UI calls backend services directly**, skipping HTTP.
   Fast, but bypasses the access guard and the session runtime's protocol, and
   forks the code paths the legacy app and the sidecars use.
3. **Two processes** (a core daemon and a UI process). Survives UI crashes, but
   adds lifecycle, upgrade and IPC problems we don't have today.

## Decision

Option 1 now, with room for an in-process transport later.

- **One process.** `fleetify-host` owns a multi-threaded tokio runtime on
  background threads and boots the backend, auth and desktop services in it.
  The UI thread (AppKit's main thread, GPUI's foreground executor) never blocks
  on the core.
- **The axum backend stays on loopback**, because the MCP sidecars, the agents'
  helpers and the access guard depend on it. Its HTTP and WebSocket API keeps
  its meaning; Phase 1 only adds.
- **UI ↔ core goes through `fleetify-client`**, whose `Transport` trait has two
  implementations over time:
  1. `LoopbackTransport` (Phase 1): HTTP and WebSocket to the backend with the
     run's `ApiToken` in `X-Fleetify-Token`. A native client sends no `Origin`,
     so the existing guard accepts it without change.
  2. An in-process transport (later): the same trait, calling the router and
     the session runtime without a socket. It must keep the guard's guarantees.
- **Ports and homes come from the environment**, with defaults: the backend
  port from `FLEETIFY_BACKEND_PORT` (8765), data from `FLEETIFY_HOME`
  (`~/.fleetify`). Native development instances take a slot exactly like
  `scripts/dev-tauri-wt.mjs` (port `8765 + slot`, home `~/.fleetify-wt-<slot>`),
  so a native instance never shares `fleet.db` with a Tauri one.
- **The UI files** the backend serves to the webview aren't needed by a native
  build: the host passes `ServeOptions { ui: None, .. }`, which serves the API
  only, as a debug build already does; `app_origins` is empty, since the
  backend's own origin is always allowed and a native client sends no `Origin`.
- **Single instance:** one running app per user and home, as today
  ([ADR-0010](0010-packaging-signing-updates.md)).

## Consequences

- No behaviour change for the sidecars, the agents or the legacy app.
- Every UI action pays a loopback round trip; for chat streaming this is the
  path the renderer uses today, so it is known to be fast enough. The
  in-process transport is the escape hatch if measurements say otherwise.
- The headless example (M2) proves the model: boot the host, list sessions,
  print a session's live events, with no UI at all.
- Until `src-tauri` moves onto `fleetify-host` (optional in M2), backend
  startup exists twice; the [inventory](../INVENTORY.md) records it.
