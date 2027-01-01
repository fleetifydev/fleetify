# ADR-0003: Process model

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0004](0004-state-and-threads.md), [0008](0008-webview-strategy.md), [0011](0011-identity-and-secrets.md)

> **2027-01-01:** the Tauri app is removed. Development slots are in `scripts/dev-slot.mjs`.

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
  (`~/.fleetify`). Native development instances take their slot as
  `scripts/dev-tauri-wt.mjs` does, but not its port and home: the slot comes from
  the worktree's name, so a Tauri and a native instance of one worktree get the
  same one. They use port `8865 + slot` and home `~/.fleetify-native-<slot>`
  (the Tauri ones have 8765 to 8864 and `~/.fleetify-wt-<slot>`), so a native
  instance never shares `fleet.db` with a Tauri one.
- **The UI files** the backend serves to the webview aren't needed by a native
  build: the host passes `ServeOptions { ui: None, .. }`, which serves the API
  only, as a debug build already does (the backend also has
  `ServeOptions::api_only(token)` for headless runs); `app_origins` is empty, since the
  backend's own origin is always allowed and a native client sends no `Origin`.
- **Data and identity are shared with the legacy app.** Native builds keep
  the identifier `com.fleetify.app`, so they read and write the same
  application data directory (`dirs::data_dir()/com.fleetify.app`:
  `fleet.config.json`, `device-id`), the same log directory and the same
  keychain services (`Fleetify`, `Fleetify-GitHub`, `Fleetify-Provider-*`,
  `Fleetify-Router-*`, `Fleetify-Voice`), besides `FLEETIFY_HOME`. A user can
  switch between the legacy and a native app without losing settings or
  sign-in. The host computes these paths without Tauri, exactly as Tauri does
  today.
- **Single instance:** one running app per user and home, legacy or native,
  checked before the host calls `fleetify_backend::serve`
  ([ADR-0010](0010-packaging-signing-updates.md)). Before it binds the port,
  `serve` opens the database and marks the turns in flight as interrupted, so a
  check at the bind would come too late.

## Consequences

- No behaviour change for the sidecars, the agents or the legacy app.
- Every UI action pays a loopback round trip; for chat streaming this is the
  path the renderer uses today, so it is known to be fast enough. The
  in-process transport is the escape hatch if measurements say otherwise.
- The headless example (M2) proves the model: boot the host, list sessions,
  print a session's live events, with no UI at all. It must boot its own
  backend: the API token exists only in the process that calls `serve()`, so a
  separate process can't borrow a running app's. It signs in through the
  desktop crate's OIDC flow, or runs with `FLEETIFY_NOAUTH=1` on its own
  `FLEETIFY_HOME` in a debug build.
- The legacy app starts the backend with `fleetify-host`'s functions since M2.
  The steps around it still exist twice.
- **One host per process.** Much of the moving shell code keeps process-wide
  state today (auth tokens, the tracked backend, PTY registries, watchers);
  the host is a singleton, which matches the one-app-per-user rule.
- In the legacy app the host's functions run on Tauri's runtime, which it names
  through `fleetify_desktop::runtime`; only `Host` makes a runtime of its own.
- Two Linux environment settings the shell makes today for WebKitGTK and the
  updater (loopback hosts in `NO_PROXY`, `SSL_CERT_*`) are inherited by agent
  processes. The host keeps them, in the same order, so agents see the same
  environment under every app.
