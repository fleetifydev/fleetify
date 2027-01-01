# ADR-0002: Crate boundaries

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0001](0001-ui-per-platform.md), [0003](0003-process-model.md), [0004](0004-state-and-threads.md), [0005](0005-swift-bridge.md)

> **2027-01-01:** the Tauri app is removed, and `src-tauri`, `ui` and the inventory with it.

## Context

Two native UIs ([ADR-0001](0001-ui-per-platform.md)) must share everything that
isn't drawing. Today that logic is spread over three places: the backend crates
(already shared), `src-tauri/src/shell` (Rust, but tied to Tauri in places) and
`ui/src` (TypeScript). An inventory classified every piece.

## Options

1. **One big `fleetify-native` crate** under both UIs. Simple to start; every
   change rebuilds everything, and nothing stops UI code from reaching into HTTP
   or SQLite.
2. **Layered crates with enforced dependency rules** (below).
3. **Let each UI talk to the backend directly** (Swift `URLSession`, a Rust
   client in GPUI). Duplicates the protocol, state and logic per UI.

## Decision

Option 2: four layers. The existing core stays as it is; seven new crates join
the workspace; two apps sit on top.

| Crate | Path | Holds |
|---|---|---|
| `fleetify-desktop` | `crates/fleetify-desktop` | Desktop services split out of `src-tauri/src/shell` that don't need Tauri: git, config, OIDC sign-in, keychain, PTY, voice, logging, migrations… |
| `fleetify-host` | `crates/fleetify-host` | Boots everything in one process: the tokio runtime, the backend (`fleetify_backend::serve`), auth and desktop services. Takes an `AppParts`. |
| `fleetify-client` | `crates/fleetify-client` | A typed client for the backend's REST and WebSocket protocol, over a `Transport` trait. |
| `fleetify-content` | `crates/fleetify-content` | Markdown → AST, highlighting spans, diffs, terminal grid snapshots ([ADR-0007](0007-content-processing.md)). |
| `fleetify-viewmodel` | `crates/fleetify-viewmodel` | UI state and logic independent of any toolkit: sessions, chat, the Fleet map, metrics ([ADR-0004](0004-state-and-threads.md)). |
| `fleetify-tokens` | `crates/fleetify-tokens` | Design and motion tokens: one source, Rust and Swift output ([ADR-0009](0009-design-and-motion-tokens.md)). |
| `fleetify-ffi` | `crates/fleetify-ffi` | The Swift bridge, with UniFFI ([ADR-0005](0005-swift-bridge.md)). |
| `fleetify-gpui` | `apps/gpui` | The Windows and Linux app. |
| (Xcode project) | `apps/macos` | The SwiftUI app: an XcodeGen `project.yml` and the Swift package the FFI script generates. |

### Dependency rules

- `fleetify-viewmodel`, `fleetify-content`, `fleetify-client` and
  `fleetify-desktop` depend on no UI framework: no `gpui`, no `tauri`.
- UniFFI attributes in those four crates sit behind an optional `uniffi`
  feature. The default build has no `uniffi` dependency; only `fleetify-ffi`
  turns the feature on.
- Of our crates, `fleetify-viewmodel` depends only on `fleetify-client`,
  `fleetify-content` and `fleetify-tokens`, as far as it needs them. Network and
  file access go through the client and desktop crates, never from a view model
  directly.
- `fleetify-desktop` depends on `fleetify-core` and `fleetify-backend`: the shell
  code it takes over already calls backend services (the telemetry gates, CLI
  sessions, worktrees, the provider catalog and CLI sign-in, `open_external`,
  the browser URL policy, the clone service), and keeping those calls is what
  makes M1 a mechanical move. It never depends on `fleetify-host`,
  `fleetify-viewmodel` or a UI framework. Where a small pure helper is the
  simpler cut, M1 may move it down to `fleetify-core` instead.
- `fleetify-host` composes `fleetify-backend`, `fleetify-desktop`,
  `fleetify-client` and `fleetify-viewmodel`, and takes an `AppParts`: the
  `Arc<dyn FleetIntelligence>` and the session backends
  (`Vec<Arc<dyn SessionBackend>>`), as `fleetify_app_lib::run_with` does today.
- `fleetify-gpui` uses host, viewmodel and tokens (plus GPUI and
  gpui-base). `fleetify-ffi` exposes host, viewmodel and tokens to Swift.
  Swift sees only the package `fleetify-ffi` generates.
- The open build and any other build use the same crates. The only
  difference is the parts passed at the entry point: `fleetify-gpui`
  exposes `run(parts)` and its own binary passes `BasicIntelligence` and no
  session backends; `fleetify-ffi` exposes `boot(parts)` at the Rust level, and
  the open build's static library is a thin entry crate that calls it with the
  same. Another build produces its own static library or binary
  the same way.
- `src-tauri` (legacy) may depend on `fleetify-desktop` (M1) and, optionally,
  `fleetify-host` (M2). Nothing new depends on `src-tauri`.

### Refinements this ADR adds

- **Wire types live in `fleetify-client`.** Its `protocol` module holds the
  serde types for REST bodies and WebSocket frames and has no I/O; the
  transports sit behind features (`loopback`: reqwest and tokio-tungstenite).
  `fleetify-viewmodel` depends on the client with default features off and `live`
  on (types, the `Transport` trait, and following sessions over whatever
  transport it is given); `fleetify-host` turns `loopback` on. The
  backend keeps its own types in Phase 1: the HTTP and WebSocket API's meaning
  doesn't change, and only additions are allowed.
- **A route beats a command.** Where a Tauri command duplicates a backend
  route (the inventory lists them), the native apps use the route through
  `fleetify-client`, and only the legacy command keeps the duplicate. Desktop
  services keep what needs the OS: the keychain, dialogs, PTYs, sign-in, git
  with credentials, local installs.
- **Events out of desktop services go through traits or channels**, not Tauri
  events: for example a sign-in state stream, or an updater progress stream.
  `src-tauri` forwards them as Tauri events; the host forwards them into view
  models.
- **New crates are workspace members** under the root `Cargo.toml`, with
  `publish = false` and the workspace's package metadata, so `cargo deny` and
  the licence policy cover them. CI jobs that build `--workspace` must keep
  passing: `apps/gpui` brings system libraries and a long compile, so M6 decides
  whether it joins `default-members` and how the existing jobs keep their scope
  (it has a [workflow of its own](../README.md#ci)).

## Consequences

- Each crate can be built and checked alone; a view model can't open a socket
  or touch SQLite by accident.
- Wire types exist twice for a while (backend and client). Drift is caught by
  the headless example (M2) and by the view model parity tests (M3); a shared
  protocol crate can come later, without changing the API.
- Swift and GPUI see exactly the same view models, so a behaviour fix lands
  once.
