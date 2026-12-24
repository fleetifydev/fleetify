# ADR-0011: Identity and secrets

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0003](0003-process-model.md), [0010](0010-packaging-signing-updates.md)

## Context

Sign-in today is in `src-tauri/src/shell/auth.rs`: OAuth 2.1 with PKCE against
the identity provider at `FLEETIFY_ISSUER`, with an RFC 8252 loopback redirect
(it binds `127.0.0.1:0`, serves one `/callback` with `tiny_http` and opens the
authorize page in the system browser). The refresh token is kept in the OS
credential store through the `keyring` crate (3.x: Apple, Windows and Linux
native stores); the access token stays in memory. The renderer gets the access
token over IPC (`auth_get_access_token`) and the backend's cloud clients get it
in process (`cloud_auth::set_bearer_source`). `FLEETIFY_NOAUTH=1` swaps sign-in
for a stub in development, and an installer can't set it. Provider API keys are
in the OS keychain too ([ARCHITECTURE.md](../../ARCHITECTURE.md#on-disk-layout-fleetify)).

Almost all of this is plain Rust; the Tauri parts are the app handle it keeps
for opening the browser and telling the window about state changes.

## Options

1. **Keep the RFC 8252 loopback flow, in Rust, on every platform**
   (`fleetify-desktop`).
2. **Platform sign-in sessions:** `ASWebAuthenticationSession` on macOS and a
   registered URL scheme elsewhere. Per-platform code, a deep link to register
   and new redirect URIs at the identity provider, for no gain the loopback
   doesn't already give.

## Decision

- **The OIDC flow moves to `fleetify-desktop`** (M1): PKCE, the loopback
  redirect, token refresh, the keyring entries and the no-auth stub, with the
  same keyring service names, so a user who signed in with the Tauri app is
  still signed in after switching to a native one, and back.
- **The platform only opens the browser and shows state.** `fleetify-desktop`
  asks the host to open a URL (macOS: `NSWorkspace`; Windows and Linux: the
  default browser) and publishes sign-in state as a stream
  ([ADR-0004](0004-state-and-threads.md)). The loopback captures the redirect in
  Rust on every platform; no platform-specific auth session API is needed.
- **Secrets stay in the OS credential store through `keyring`**, as today. No
  secret is written to `FLEETIFY_HOME`, logged, or passed to a UI that doesn't
  need it. The native UIs never hold the refresh token; the access token is
  handed out only to code that calls the cloud.
- **The backend's `ApiToken`** is generated per run by the host and given to
  `fleetify-client`'s loopback transport in process. It is never shown to a web
  view ([ADR-0008](0008-webview-strategy.md)).

## Consequences

- One sign-in implementation for the legacy app (through thin Tauri commands)
  and both native apps.
- The `keyring` major version stays as it is in Phase 1; moving to 4.x is a
  separate change, because it must read what 3.x wrote.
- A macOS app signed with a different certificate than the Tauri app may make
  the keychain ask once for access to existing items; this is expected and
  noted for the first native release.
