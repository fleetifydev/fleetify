# Inventory

What exists today and where it goes in the native architecture
([README](README.md), [ADR-0002](adr/0002-crate-boundaries.md)). Taken at
commit `9790702` of `main` on 2026-12-07, from reading the code: nothing was
built or run for it. Line counts are `wc -l`.

> **Not updated since.** `main` has moved on; the
> [README](README.md#changes-since-the-first-version) lists the differences that
> matter to the plan. Check a row against the code before you rely on it.

**Statuses.** Every row carries one:

| Status | Meaning |
|---|---|
| `move` | Moves to the target crate with the same observable behaviour, and its tests move with it. |
| `rewrite` | The behaviour is needed natively, but the code is redesigned for the target (or, for window and webview code, each native UI implements it its own way while the legacy app keeps its version). |
| `stay` | Stays where it is: a thin Tauri command over moved logic, or legacy-only code the native apps don't need to share. |
| `drop` | Not needed by the native apps: webview workarounds, dead code, duplicates of Rust that already exists. |

**Targets** are the crates of [ADR-0002](adr/0002-crate-boundaries.md)
(`fleetify-desktop`, `fleetify-host`, `fleetify-client`, `fleetify-content`,
`fleetify-viewmodel`, `fleetify-tokens`), `UI layer` (each native UI builds it
with its own toolkit) and `src-tauri (stays)`. The renderer section shortens
them to `client`, `viewmodel`, `content`, `desktop` and `ui-only`.

Each section below keeps the measurement notes and open questions of the
survey it comes from; the [README](README.md#open-questions) gathers the open
questions that shape the plan. Where a section's suggestion and an ADR differ,
the ADR wins: for example, a command that duplicates a backend route is used
through the route by the native apps ([ADR-0002](adr/0002-crate-boundaries.md#refinements-this-adr-adds)),
whatever target the commands table names.

## Contents

1. [The Rust shell (`src-tauri/`)](#1-the-rust-shell-src-tauri)
2. [Tauri commands and the preload API](#2-tauri-commands-and-the-preload-api)
3. [Renderer logic (`ui/src`)](#3-renderer-logic-uisrc)
4. [The protocol the renderer uses](#4-the-protocol-the-renderer-uses)

## 1. The Rust shell (`src-tauri/`)

### How to read this

**Measurement**

- **Lines.** `wc -l` per file. "prod / test" splits each module: the lines from its `#[cfg(test)] mod … {` to the end of the file, plus every `tests.rs`, count as test lines.
- **`grep a/b`.** `a` is `grep -c tauri` (lines containing `tauri`) over all of a module's files. `b` is the same count limited to production code, with `//` comment lines excluded. This count understates the coupling, because one `use tauri::{AppHandle, Emitter};` line covers every later use. The coupling column therefore also lists the Tauri APIs found in production code.
- **Tests.** Count of `#[test]` and `#[tokio::test]` attributes.

**Tauri coupling**

- **none:** no Tauri identifier in production code.
- **light:** Tauri appears only at the edges: an `AppHandle` used to emit an event, resolve a path, read managed state or spawn a task. An injected trait or value can replace it.
- **heavy:** the module is built on Tauri window, webview, tray, ACL or plugin types.

**Status**

- **move:** the module goes to the named new crate, with its tests. `src-tauri` then calls it there. The Notes say what must be cut first.
- **stay:** it stays in `src-tauri` as legacy-only code, and the native apps neither reuse nor reimplement it (for example the IPC ACL, or serving the React files).
- **rewrite:** it stays in `src-tauri` for the legacy app, and each native UI must implement the same behaviour itself (window, tray, Browser panel). The Notes name any pure helpers that can be lifted out.
- **drop:** dead code that need not survive anywhere. No whole module qualifies. One dead function is noted: `head_watcher::_ensure_manager_in_scope`.

### Summary

- **`src-tauri/src/shell/`:** 76 files, 32,420 lines (21,230 production, 11,190 test), 478 tests.
- **Top-level files:**

  | File | Lines | Tests |
  |---|---|---|
  | `lib.rs` | 1,259 | 10 |
  | `app_commands.rs` | 291 | 3 |
  | `preload.js` | 694 | |
  | `main.rs` | 12 | |
  | `build.rs` | 44 | |

  `src-tauri/src` has 491 tests in total.

**Classification of the 31 modules outside `ipc/`:**

| Status | Modules | Lines (prod) | Tests |
|---|---|---|---|
| move | 24 | 22,473 (14,622) | 335 |
| rewrite | 4: `browser_embed`, `lifecycle`, `startup_window`, `tray` | 4,380 (2,348) | 90 |
| stay | 3: `bundle_config`, `mod.rs`, `ui_files` | 633 (188) | 19 |
| drop | 0 | — | — |

**Where the 24 moves go:**

- **`fleetify-desktop` (19):** `account_devices`, `auth`, `config/`, `feedback`, `git/`, `git_ai/`, `git_host`, `github_link`, `github_pr`, `head_watcher`, `integrations_cache`, `keychain`, `logging`, `migration`, `providers_link`, `pty`, `routers_link`, `updater` (the logic only), `voice/`.
- **`fleetify-host` (4):** `backend_ready`, `providers_setup`, `routing_setup`, `telemetry`.
- **`fleetify-viewmodel` (1):** `window_size`.

Tauri coupling of the 24 moves:

- **none (12):** they can move as they are.
- **light (11).**
- **heavy (1):** `updater`, which is split. The plugin part stays in `src-tauri`.

**`ipc/` (the command layer):** 17 files, 4,934 lines (4,072 production), 131 of the 143 commands, 34 tests. All are marked **stay**. The other 12 commands live in `browser_embed.rs` (9) and `updater.rs` (3).

> **Note.** 10 of the 16 command files hold logic beyond argument mapping; together they are 3,305 production lines (that count includes their wrappers). The native apps will need that logic, so it should be extracted into `fleetify-desktop` or `fleetify-host`. §1.1b lists it file by file.

**Seams to cut before moving anything** (§1.1c):

1. An **event sink** in place of `AppHandle: Emitter`.
2. A **paths** value in place of `app.path().app_data_dir()` / `app_log_dir()`.
3. **Host-owned state** in place of `app.manage()` / `State<>`.
4. The **host's tokio runtime** in place of `tauri::async_runtime`.
5. A **Rust-side subscription** for the two places that listen on Tauri's own event bus.

---

### 1.1 Shell modules

#### 1.1a Modules (everything under `src-tauri/src/shell/` except `ipc/`)

| Module | Lines (prod / test) | Tauri coupling | What it does | Target | Status | Notes |
|---|---|---|---|---|---|---|
| `account_devices.rs` | 256 (256 / 0) | **light**, grep 1/1: `tauri::async_runtime::spawn` in `spawn_report` | Reports this install to the account (`PUT /api/devices/current`) at start and every 15 min. Makes the Settings → Devices REST calls (list, rename, hide, sign out device / browser / all) with the bearer from `auth`. | `fleetify-desktop` | move | Replace the spawn with the host's tokio handle. `auth` and `account_devices` call each other (`auth::sign_in` / refresh → `spawn_report`; `spawn_report`, `run_report_loop` and `on_remote_sign_out` → `auth::handle_remote_sign_out`; the bearer comes from `auth::get_access_token`), so they move together. Sends `env!("CARGO_PKG_VERSION")` as `appVersion`: take the version from the host instead. No tests. |
| `auth.rs` | 917 (774 / 143) | **light**, grep 1/1: `AppHandle` kept in a global `OnceLock` (`set_app_handle`); `Emitter::emit("fleet:auth-event")` | Sign-in with OAuth 2 authorization code + PKCE (S256) against the Fleetify IdP: a loopback callback on `127.0.0.1:0` (`tiny_http`, 300 s timeout), with the browser opened through `fleetify_backend::open_external::open_url`. Keeps the refresh token in the keychain (`Fleetify` / `refresh_token`) and the access token cached in memory. Also userinfo and user id, plus the `FLEETIFY_NOAUTH` stub (debug builds only). | `fleetify-desktop` | move | Replace the global `AppHandle` with an injected event sink. Event kinds: `keychain-unavailable`, `refreshed`, `signed-out` with reason `remote` / `user` / `refresh-failed`. Release builds pin production URLs (`fleetify_core::endpoints`). The OIDC client id is the string `fleetify-desktop`, the same as the planned crate's name: a native app keeps it or registers a new client. 7 tests. |
| `backend_ready.rs` | 543 (185 / 358) | **none**, grep 0/0 | The embedded backend's port, parsed once (`port_from_env`, default 8765), and its start reports (`BackendStart` = `Pending` / `Bound` / `Failed`, plus `StartFailure`). `bound_port()` is the only gate for sending secrets. Also `wait_until_bound`, and health polling of `fleetify_backend::HEALTH_PATH` with a loopback client that bypasses any proxy. | `fleetify-host` | move | `StartFailure::UiFilesMissing(ui_files::UiFilesMissing)` ties it to `ui_files`. Move `UiFilesMissing` too (it is Tauri-free) or make the variant generic. `StartFailure::Permissions` only makes sense in Tauri. State is a global `OnceLock<TrackedBackend>`, one backend per process. 18 tests; two will break on a move: `only_lib_rs_reads_the_backend_port_from_the_environment` asserts that `lib.rs` reads `FLEETIFY_BACKEND_PORT` exactly once, and `the_clients_of_the_apps_own_backend_never_use_a_proxy` `include_str!`s `providers_setup.rs`, `routing_setup.rs`, `backend_ready.rs`, `startup_window.rs` and three MCP sidecars' `main.rs` by relative path. |
| `browser_embed.rs` | 1,235 (1,033 / 202) | **heavy**, grep 40/37. `tauri::webview::WebviewBuilder` (`data_store_identifier`, `user_agent`, `initialization_script`, `on_navigation`, `on_page_load`); `Window::add_child` (needs tauri's `unstable` feature); `get_webview`; `Listener::once`; `Emitter`; `LogicalPosition` / `LogicalSize` / `Rect`; 9 `#[tauri::command]`. Relies on the vendored runtime's `ipc-free-webview` and `v2` patches. | The Browser panel: a native child webview in the main window, labelled `browser-embed`, with its own profile `fleetbrowser0001` and a Safari user agent. Includes the element-select script `SELECT_JS`. Messages come back as cancelled navigations to `https://fleet.internal/{pick,meta,read}/…`. Holds 9 commands (`browser_embed_*`, `browser_url_app_ports`) and `read_embedded_page` / `navigate_embedded_page`, which `setup()` hands to the backend's browser bridge. | UI layer | rewrite | Each native UI needs its own panel; see §1.2 (high risk on Linux). Tauri-free pieces that can be reused: `SELECT_JS`, `panel_navigation` (sentinel protocol over `fleetify_backend::services::browser_url`), `apply_select`, `pick_ends_selection`. The backend hooks (`set_embedded_reader` / `set_embedded_navigator`) take boxed closures, so a native UI can install its own. The security property in §1.4 must survive: the panel gets no app bridge. 8 tests. |
| `bundle_config.rs` | 158 (0 / 158) | **none** in production (test-only module: `#[cfg(test)] mod bundle_config;` in `mod.rs`), grep 13/0 | Tests of `tauri.conf.json` and `tauri.release.conf.json`: legal resources, release overlay (updater artifacts, `THIRD-PARTY-NOTICES`), deb depending on WebKitGTK ≥ 2.40, descriptions, macOS hardened runtime plus the microphone entitlement. | `src-tauri` (stays) | stay | Native bundles need equivalent checks of their own packaging (§1.4). 6 tests. |
| `config/` | 2,384 (768 / 1,616) | **none**, grep 0/0 | `fleet.config.json` in the app data dir. Loads it, keeping a backup of a corrupt file. Saves it atomically under a lock. Sweeps stale temp files. Holds the telemetry choices (`startup_cloud_decision`, `saved_cloud_choice`, `persist_*_choice`) and the routing, providers and attribution sections. Submodules: `mod.rs` 313, `sections.rs` 137, `store.rs` 318, `tests.rs` 1,616. | `fleetify-desktop` | move | It already takes the directory as a `&Path`. Every caller passes `app.path().app_data_dir()`, which is `dirs::data_dir()/com.fleetify.app` (tauri 2.11.2, `src/path/desktop.rs:247`). The host must compute the same path without Tauri, or native and legacy builds stop sharing settings. 74 tests; one reads `mod.rs` by relative path, which still works after a move. |
| `feedback.rs` | 319 (282 / 37) | **none**, grep 0/0 | Feedback upload: decodes the renderer's base64 data-URL attachments and POSTs multipart to `<issuer>/api/feedback` with the bearer from `auth`. Short-circuits with `NO_BEARER` when there is no token. | `fleetify-desktop` | move | Its input `FeedbackBody` mirrors the renderer's JSON (data URLs). A native UI would rather pass bytes, so add a bytes entry point. 4 tests. |
| `git/` | 5,890 (3,737 / 2,153) | **none**: grep 4/0, all comments or a test directory name | The git and `gh` helpers behind the `git_*` commands. Submodules: `mod.rs` 39, `attribution.rs` 36, `exec.rs` 197 (runs git with Fleetify's profile and network auth), `guards.rs` 178, `tools.rs` 369 (detects git and gh), `repo.rs` 615 (ensure repo, snapshot, checkout, commit, push, pull), `redact.rs` 40, `pr_create.rs` 671, `pr_create_gh.rs` 764 (PRs via `gh` or the GitHub link), `pr_status.rs` 494 (status, list, merge, checks), `rounds.rs` 334, `tests.rs` 2,153. | `fleetify-desktop` | move | `pr_create.rs` calls `git_ai::generate_commit_message`, `github_link::get_link` and `github_pr::create_pr_via_link`, so `git/`, `git_ai/`, `github_link`, `github_pr` and `git_host` move as one unit. Uses `fleetify_backend::services::clone` and `fleetify_core::git`. 72 tests; they need the backend's DB pool (`cli_sessions::attach_pool`, through the dev-dependency feature `test-util`) and `fleetify-core`'s `test-support`. |
| `git_ai/` | 2,692 (1,801 / 891) | **none**, grep 0/0 | One-shot AI git helpers: commit message, PR summary, diff review, failure diagnosis, recovery policy. Each runs the session's CLI (`claude --print`, `codex exec`) in the private helper folder, with the prompt on stdin. Submodules: `mod.rs` 46, `cli.rs` 348, `commit_message.rs` 102, `pr_summary.rs` 193, `review.rs` 70, `diagnose.rs` 214, `recovery.rs` 828, `tests.rs` 891. | `fleetify-desktop` | move | Depends on `git`. 27 tests. |
| `git_host.rs` + `git_host/` | 603 (376 / 227) | **none**, grep 0/0 | Sends each PR operation to the `gh` CLI backend or to the token-based REST / GraphQL backend, depending on how the user signed in to GitHub. The directory holds only `tests.rs` (227). | `fleetify-desktop` | move | 16 tests. |
| `github_link.rs` | 1,014 (907 / 107) | **light**, grep 2/2: `AppHandle` (9 functions), `Emitter` (`github-link-changed`, `github-link-browser-fallback`), `Manager::path(app).app_data_dir()` for `<app_data>/device-id` | Per-user GitHub OAuth link, used for PRs when `gh` is missing. Begins, polls and refreshes the link against the Fleetify cloud. Keeps the token in the keychain (`Fleetify-GitHub` / `<sub>`), never sent over IPC. Lists repos and installations. `push_clone_token` hands the token to the backend's clone service. | `fleetify-desktop` | move | Replace `AppHandle` with the event sink and the data dir. There are two device ids: this file's `<app_data_dir>/device-id` (for the GitHub link) and `~/.fleetify/device.json` (telemetry). 9 tests. |
| `github_pr.rs` + `github_pr/` | 1,484 (1,137 / 347) | **none**, grep 0/0 | Creates PRs through the GitHub REST API with the link's token (replaces `gh pr create`), plus REST helpers for PR checks. The directory holds only `tests.rs` (347). | `fleetify-desktop` | move | Sends the User-Agent `Fleetify-Desktop/{CARGO_PKG_VERSION}`: take the version from the host instead. 16 tests. |
| `head_watcher.rs` | 130 (130 / 0) | **light**, grep 1/1: `AppHandle` and `Emitter` (`git:head-changed`); `Manager` only in a dead helper | Watches `.git/HEAD`, worktrees included (resolved with `git rev-parse --absolute-git-dir`), with a 200 ms debounce (`notify-debouncer-mini`). Emits `git:head-changed {folder, key}`. | `fleetify-desktop` | move | Use the event sink. `_ensure_manager_in_scope` is dead (`#[allow(dead_code)]`): **drop** it. The module doc says the event goes "to the main window", but the code broadcasts with `app.emit`. `shutdown()` is part of the exit sequence. No tests. |
| `integrations_cache.rs` | 153 (105 / 48) | **none**, grep 0/0 | In-process cache of the slow `gh` CLI probe, and of the GitHub auth method (30 s TTL), for Settings → Integrations. Primed at boot. | `fleetify-desktop` | move | 3 tests. |
| `keychain.rs` | 58 (58 / 0) | **none**, grep 0/0 | `SecretStore`: keychain entries named `<prefix><id>`, one per account; shared by the router and provider secrets. | `fleetify-desktop` | move | No tests. |
| `lifecycle.rs` | 506 (229 / 277) | **heavy**, grep 3/3. `Window` (`hide`, `is_fullscreen`, `show`, `unminimize`, `set_focus`); `CloseRequestApi::prevent_close`; `RunEvent::{Exit, Reopen}`; `AppHandle::{get_window, show, hide, exit}`; `app.path().app_data_dir()`; `tauri::async_runtime::block_on` | How the main window closes and reopens, and how the app quits. While `keepRunningOnClose` is on, a close hides the window on Windows (only once the tray icon is up) and on macOS. A second launch, the tray or the Dock reopens it. `on_exit()` runs at `RunEvent::Exit`: it drops the HEAD watchers, kills piped PTYs, closes the backend's headless browser (waiting at most 10 s) and marks the shutdown clean. | UI layer | rewrite | Split three ways. `on_exit()` and `close_shared_browser()` are UI-independent: they go to **`fleetify-host`** as `Host::shutdown`. `Platform`, `keep_running_from`, `can_keep_running` and `close_action` are pure policy: they go to **`fleetify-viewmodel`**. The Tauri handlers stay. 12 tests; several walk `src-tauri/src` (a `prevent_exit` ban, the old notice key) or read `lifecycle.rs`. |
| `logging.rs` | 755 (627 / 128) | **light**, grep 1/1: `AppHandle`, only for the fallback `app.path().app_log_dir()` | Sets up tracing: human-readable stderr, plus daily-rotated NDJSON files in a per-OS log dir (`%LOCALAPPDATA%\Fleetify\logs`, `~/Library/Logs/Fleetify`, `$XDG_STATE_HOME/fleetify/logs`). Adds a secret-redaction layer, a crash flag (`shutdown.flag`), a 30-day janitor, a panic hook and a boot banner. `write_renderer_event` backs the `app_log` command. | `fleetify-desktop` | move | Replace the `AppHandle` with an optional fallback dir, and hand the returned `WorkerGuard` to the host. The banner uses `env!("CARGO_PKG_VERSION")`. 9 tests. |
| `migration.rs` + `migration/` | 462 (224 / 238) | **light**, grep 2/2: `app.path().app_data_dir()` | One-shot boot migration that moves plaintext `apiKeys` in `fleet.config.json` into the keychain. Idempotent. The directory holds only `tests.rs` (238). | `fleetify-desktop` | move | Take the data dir as an argument; `migrate_api_keys_in` already does. 8 tests. |
| `mod.rs` | 113 (36 / 77) | **none**, grep 0/0 | Declares the shell modules. Holds two invariant tests that walk `src-tauri/src`: `no_local_token_server` (bans the port `8770` and `bearer::`) and `no_lookup_needs_a_window_with_a_single_webview` (bans `get_webview_window(`). | `src-tauri` (stays) | stay | The walks cover `src-tauri/src` only. Once `auth` and the rest move, `no_local_token_server` stops covering them, and copying it into the new crates is a test change. 2 tests. |
| `providers_link.rs` | 233 (118 / 115) | **none**, grep 0/0 | Keychain glue for API-provider keys (`Fleetify-Provider-<id>` / `<sub>`), with an in-process presence cache. | `fleetify-desktop` | move | 8 tests. |
| `providers_setup.rs` | 403 (321 / 82) | **light**, grep 4/4: `app.path().app_data_dir()`, `app.try_state::<ApiToken>()` | Pushes provider keys from config and keychain to the backend (`POST /api/internal/providers/reload`, header `X-Fleet-Internal: shell_secret()`). `ensure_backend_user` calls `GET /api/auth/me`. `warm_providers_at_boot` also posts to `/warm-health`. Nothing is sent until `bound_port()` is set. | `fleetify-host` | move | Inject the data dir and the `ApiToken`. In one process the host could call the backend directly instead of over loopback HTTP (open question). 3 tests. |
| `pty.rs` | 745 (605 / 140) | **light**, grep 1/1: `AppHandle` and `Emitter` (`pty:data:<id>`, `pty:exit:<id>`) | PTY bridge on portable-pty: spawn (allow-listed shells), piped spawns killed by process group, write / resize / kill, a 256 KB output buffer, finished-output TTL. | `fleetify-desktop` | move | Use the event sink, and add a Rust-side exit subscription: today `ipc/providers.rs` listens for `pty:exit:<id>` on the Tauri bus. 7 tests; `every_pty_the_shell_starts_gets_the_default_child_environment` `include_str!`s `ipc/github.rs`, which stays, so that test must be split on a move. |
| `routers_link.rs` | 83 (28 / 55) | **none**, grep 0/0 | Keychain glue for router secrets (`Fleetify-Router-<id>` / `<sub>`). | `fleetify-desktop` | move | 3 tests. |
| `routing_setup.rs` | 305 (229 / 76) | **light**, grep 2/2: `app.path().app_data_dir()` in `reload_backend` | Builds `RoutingSetup` (keys for Not Diamond, Weave, LiteLLM) from config and keychain for `ServeOptions`. Re-pushes it (`/api/internal/routing/reload`) after router changes. Also `test_on_backend`. | `fleetify-host` | move | `build`, `connected_external` and `needs_user_id` already take a `&Path`. 4 tests. |
| `startup_window.rs` | 2,236 (787 / 1,449) | **heavy**, grep 47/9. `WebviewWindow` (`navigate`, `show`, `hide`, `set_focus`); `PageLoadEvent` / `PageLoadPayload`; `tauri::http::Response` for the custom scheme; `CapabilityBuilder` + `Manager::add_capability`; `tauri::Config` / `FrontendDist`; a `tauri_plugin_dialog` message box; `AppHandle::exit`. Its tests use `tauri::runtime_authority!`, the ACL and the vendored runtime. | The main window's startup. The window starts hidden on the `fleetify-startup://` placeholder. It loads the app once the backend is bound and the URL answers, and shows after the page loads, or shows the placeholder after 15 s. A start failure shows an error dialog, then quits. Also the navigation guard, the app origin, and its runtime IPC capability (`app-origin`). | UI layer | rewrite | Native UIs show a loading view and an error view driven by `BackendStart`. Pure parts that can be lifted: `next_step`, `backend_start_seen` and the `*_failure_message` builders (to `fleetify-viewmodel`); `app_origin` (to `fleetify-host`). The capability grant has no native counterpart. 63 tests in 8 groups: backend start, failed grant, start reports, page load, placeholder guard, IPC from the app origin, postMessage IPC from frames (WebKitGTK), Browser panel gets no IPC. They stay with the vendor patch. |
| `telemetry.rs` | 215 (77 / 138) | **none** in production, grep 1/0 (`tauri::async_runtime::block_on` in its tests only) | The telemetry gates as the shell drives them. Provides the Settings card data (`telemetry_config_now`) and the user's cloud-sync switch for this session. `finish_cloud_sync_restore` ends the boot restore without undoing a choice the user made since launch. | `fleetify-host` | move | Swap the test helper's `block_on` for tokio's. 5 tests. |
| `tray.rs` | 403 (299 / 104) | **heavy** (Windows only), grep 8/5: `TrayIconBuilder`, `MenuBuilder` / `MenuItem`, `TrayIconEvent`, `tauri::image::Image`, `AppHandle`; plus a `winreg` / `windows-sys` registry change wait | The Windows notification-area icon: Open Fleetify / Quit Fleetify menu, and a left click opens the window. Its mark follows the taskbar theme (`SystemUsesLightTheme`). `ready()` feeds the close policy. Not built on macOS or Linux. | UI layer | rewrite | `tray_icon_png` and the registry theme watch are pure and reusable. 7 tests. |
| `ui_files.rs` | 362 (152 / 210) | **light**, grep 35/7: `tauri::AssetResolver<R>` in `served_ui` only, but its data source is Tauri's asset embedding (`frontendDist`) | Hands the React UI embedded in the release binary to the backend (`ServeOptions.ui`). A release build with no embedded files is a start failure. | `src-tauri` (stays) | stay | Native apps serve no React UI (`ui: None`). `UiFilesMissing` is used by `backend_ready::StartFailure` (see that row). 11 tests, which read `tauri.conf.json` and `build.rs`. |
| `updater.rs` | 1,098 (514 / 584) | **heavy**, grep 23/11. `tauri_plugin_updater::{Update, UpdaterExt}` (`updater_builder`, `check`, `download`, `install`); `AppHandle::request_restart`; `Emitter` (`fleet:updater-status`); `tauri::State` (3 commands); `Manager::{state, try_state}`; `tauri::async_runtime::{spawn, spawn_blocking}`; `app_data_dir` | In-app updates, release builds only. Checks 10 s after launch, then every 6 h while `updatesAuto` is on. Downloads in the background, checking the signature, and installs on "Restart to update". Includes the `UpdateStatus` state machine with throttled progress, and the Linux `set_system_cert_env` (sets CA paths before any thread starts). | `fleetify-desktop` (logic) | move | Split. The state machine moves to `fleetify-desktop` behind an `UpdateBackend` trait (check / download / install / restart): `UpdateStatus`, `UpdaterState` (made generic over the update type), `try_begin_check`, `settle_install`, `Throttle`, `auto_updates_enabled`, the schedule. The plugin implementation and the 3 commands stay in `src-tauri`; §1.2 lists native backends. 22 tests: the plugin-config and lockfile tests (`include_str!("../../tauri.conf.json")`, `Cargo.lock`) stay with the plugin. `the_updater_asks_fleetify_dev_then_github` expects 2 endpoints, but `tauri.conf.json` has `[]` (open question 1). |
| `voice/` | 1,585 (1,288 / 297) | **light**, grep 2/2: `AppHandle` + `Manager::state::<DownloadCancelState>()` (`mod.rs`); `Emitter` (`voice-model-progress`, `models.rs`) | Voice dictation. Native mic capture with cpal, encoded to 16 kHz mono WAV. Transcription through four engines: auto, local, broker, byok. On-device whisper.cpp behind the `local-whisper` feature. A pinned GGML model catalog with verified downloads into `fleetify_home()/models/whisper`. BYOK keys in the keychain (`Fleetify-Voice` / `<provider>`). Submodules: `mod.rs` 450 (dispatch and engines), `capture.rs` 264, `engine_local.rs` 125, `models.rs` 449, `models/tests.rs` 297. | `fleetify-desktop` | move | Replace the Tauri-managed `VoiceCaptureState` / `DownloadCancelState` (`.manage()` at `lib.rs:302-307`) with fields of a voice service, and use the event sink for progress. Carries the default feature `local-whisper` (whisper-rs, needs cmake and a C++ toolchain). A native macOS bundle needs `NSMicrophoneUsageDescription` and the `audio-input` entitlement too. 17 tests. |
| `window_size.rs` | 146 (75 / 71) | **light**, grep 3/3: `tauri::Monitor`, `tauri::LogicalPosition` in `centered_on` | The main window's size on launch: the last size, read from `fleetify_home()/window-size.json` and accepted only between 400 and 8000. Also the top-left that centers the window on a monitor, computed from the target size. | `fleetify-viewmodel` | move | Replace `tauri::Monitor` with plain monitor geometry. Open question: is file I/O allowed in `fleetify-viewmodel`? SwiftUI may prefer AppKit frame autosave, in which case only GPUI uses this module. 3 tests. |

#### 1.1b The command layer: `shell/ipc/` (all **stay**)

These files are the Tauri commands behind `window.fleetify` / `window.electronAPI`. The commands table (§2) has one row per command; this table is per file. "Calls into" names the moved code each file wraps. Where a file holds more than wrappers, the Notes say so, because the native apps need that logic too.

| File | Lines (prod / test) | Cmds | Tauri APIs (production code) | Calls into | Status | Notes |
|---|---|---|---|---|---|---|
| `ipc/mod.rs` | 23 (23 / 0) | 0 | none | — | stay | List of modules only. |
| `ipc/account.rs` | 34 (34 / 0) | 6 | attribute only | `account_devices` | stay | Thin. |
| `ipc/auth.rs` | 133 (74 / 59) | 6 | `AppHandle`, `tauri::State<ApiToken>`, `tauri::async_runtime::spawn` | `auth`, `providers_setup`, `routing_setup`, `github_link` | stay | `identity_changed()` is host orchestration: extract it to `fleetify-host`. It runs after a sign-in, a sign-out, or a saved sign-in the server refused: clear the clone token, then `ensure_backend_user`, providers reload, routing reload, `push_clone_token`. `backend_api_token` returns the managed `ApiToken`. 3 tests; one reads its own source. |
| `ipc/diagnostics.rs` | 275 (221 / 54) | 4 | `tauri_plugin_dialog` save dialog, `AppHandle` | `logging`, `feedback` | stay | Extract `build_system_info` and `write_diagnostics_zip` (logs plus system info, zipped) to `fleetify-desktop`. The save dialog belongs to the UI. 1 test. |
| `ipc/fs.rs` | 135 (92 / 43) | 2 | attribute only | — | stay | `scaffold_plugin_impl` is plain logic: extract it. 1 test. |
| `ipc/git.rs` | 289 (289 / 0) | 28 | `AppHandle`: `git_create_pr` reads attribution via `app_data_dir`; `git_watch_head` passes the emitter | `git`, `git_host`, `config`, `head_watcher`, `integrations_cache` | stay | Thin wrappers. |
| `ipc/git_ai.rs` | 604 (243 / 361) | 6 | attribute only | `git_ai`, `git` | stay | `git_apply_recovery` and `git_apply_preflight_fix` hold dispatch logic (an allow-list of actions). 7 tests. |
| `ipc/github.rs` | 492 (452 / 40) | 12 | `AppHandle`, `Emitter` (`gh-auth-event`, 5 calls) | `github_link`, `git`, `integrations_cache`, `pty::apply_child_env_defaults` | stay | Holds the `gh auth login` device-flow runner: its own portable-pty child in `GH_AUTH_CHILD`, `parse_device_code`, `parse_verification_url`, `strip_ansi`. Extract it to `fleetify-desktop` with an event sink. 3 tests. |
| `ipc/installers.rs` | 410 (388 / 22) | 3 | attribute only | — | stay | Install recipes for agents (`NPM_PROVIDER_PKG`, `SCRIPT_PROVIDER_INSTALLERS`, `with_pipefail`), the Python check, the Ollama install. `docs/AGENTS.md` points here. Extract. 1 test. |
| `ipc/ollama.rs` | 624 (523 / 101) | 7 | `AppHandle`, `app_data_dir` (3 calls), `Emitter` (`ollama-pull-progress`, 7 calls) | `auth`, `config`, `providers_link`, `providers_setup` | stay | Streaming NDJSON pulls, a cancel registry (`OLLAMA_PULL_CANCELS`), resolving the target server and its key. Extract. 6 tests. |
| `ipc/providers.rs` | 770 (757 / 13) | 16 | `AppHandle` (13 uses), `app_data_dir` (9 calls), `Listener::once("pty:exit:<id>")` | `auth`, `config`, `providers_link`, `providers_setup`, `pty` | stay | The largest command file: key CRUD, the catalog, connection tests, agent CLI sign-ins (`agent_login_default` / `agent_login_submit`, per-account environments). Uses the Tauri event bus internally: `forget_refusal_on_clean_exit` waits for a PTY exit, then calls `cli_auth::note_signed_in`. Extract. 1 test. |
| `ipc/pty.rs` | 63 (63 / 0) | 5 | `AppHandle` (the emitter for `pty::spawn`) | `pty` | stay | Thin. |
| `ipc/routers.rs` | 281 (281 / 0) | 7 | `AppHandle`, `app_data_dir` (5 calls) | `auth`, `config`, `routers_link`, `routing_setup` | stay | Each command changes config and keychain, then reloads the backend. Extract. |
| `ipc/settings.rs` | 118 (118 / 0) | 5 | `AppHandle`, `app_data_dir` (5 calls) | `config`, `telemetry`, the backend's PostHog gate | stay | Mostly thin. |
| `ipc/system.rs` | 422 (274 / 148) | 8 | `tauri_plugin_dialog` (`pick_file`, `pick_folder`), `AppHandle` | `fleetify_backend::open_external`, `arboard` | stay | UI-independent, extract: reveal in the file manager per OS (`explorer.exe /select`, `open -R`, `dbus-send` to `org.freedesktop.FileManager1.ShowItems` with an `xdg-open` fallback), editor detection and launch (`EDITOR_CANDIDATES`), the clipboard. The dialogs belong to the UI. 10 tests. |
| `ipc/voice.rs` | 97 (97 / 0) | 9 | `AppHandle`, `state::<VoiceCaptureState>`, `state::<DownloadCancelState>` | `voice` | stay | Thin. |
| `ipc/window.rs` | 164 (143 / 21) | 7 | `AppHandle`, `get_window`, `Window::{start_dragging, minimize, maximize, unmaximize, close, set_size, current_monitor, set_position, center, set_icon}`, `tauri::image::Image`, `LogicalSize` | `lifecycle`, `startup_window`, `tray`, `window_size` | stay | Window controls, plus the light/dark taskbar icon swap. Native UIs do these with their own window APIs. 1 test. |

The 143 commands: 131 here, 9 in `browser_embed.rs`, 3 in `updater.rs`. They match `APP_COMMANDS` and `permissions/app-commands.toml`; `build.rs` fails the build on any difference.

#### 1.1c Seams to cut before the moves

**1. Events.** 11 event names travel over Tauri's event bus. The moved code needs an injected sink instead, for example `trait EventSink { fn emit(&self, name: &str, payload: serde_json::Value); }`.

| Event | Emitted by | Listened to by |
|---|---|---|
| `fleet:auth-event` | `auth.rs` | preload (`window.fleetify.onAuthEvent`) |
| `fleet:updater-status` | `updater.rs` | preload (`window.fleetify.onUpdaterStatus`) |
| `github-link-changed`, `github-link-browser-fallback` | `github_link.rs` | preload (`onLinkChanged`, `onBrowserFallback`) |
| `gh-auth-event` | `ipc/github.rs` | preload (`onGhAuthEvent`) |
| `git:head-changed` | `head_watcher.rs` | preload (`onHeadChanged`) |
| `pty:data:<id>`, `pty:exit:<id>` | `pty.rs` | preload (`onPtyData`, `onPtyExit`); **Rust**: `ipc/providers.rs` (`app.once`) |
| `ollama-pull-progress` | `ipc/ollama.rs` | preload (`onOllamaPullProgress`) |
| `voice-model-progress` | `voice/models.rs` | preload (`onModelProgress`) |
| `browser-embed:url` | `browser_embed.rs` (`on_page_load`) | `browser-view.tsx`; **Rust**: `navigate_embedded_page` (`app.once`) |
| `browser-embed:pick`, `browser-embed:meta`, `browser-embed:read` | `browser_embed.rs` (the panel's navigation handler) | `browser-view.tsx` (pick, meta); **Rust**: `read_embedded_page` (`app.once`, read) |

**2. Paths.** These are the locations the moved code depends on:

- **`app.path().app_data_dir()`:** 33 production call sites: `lib.rs` 4, `ipc/providers.rs` 9, `ipc/routers.rs` 5, `ipc/settings.rs` 5, `ipc/ollama.rs` 3, and one each in `ipc/git.rs`, `github_link.rs`, `lifecycle.rs`, `migration.rs`, `providers_setup.rs`, `routing_setup.rs`, `updater.rs`. It resolves to `dirs::data_dir()/com.fleetify.app`, which holds `fleet.config.json` and `device-id`.
- **Fallback log dir:** `app.path().app_log_dir()`, used by `logging`.
- **`fleetify_core::fleetify_home()`:** already Tauri-free. Holds `window-size.json` and the Whisper models.

**3. Managed state.** `app.manage()` / `State<>` hold:

- `ApiToken`, used by `backend_api_token` and `providers_setup`.
- `UpdaterState`.
- `VoiceCaptureState`, `DownloadCancelState`.
- The logging `WorkerGuard`.

All of these become fields of a host-owned struct.

**4. Runtime.** There are 15 non-test `tauri::async_runtime::{spawn, block_on, spawn_blocking}` calls:

- 10 in `lib.rs`.
- 1 each in `account_devices.rs`, `lifecycle.rs` and `ipc/auth.rs`.
- 2 in `updater.rs`.

Other shell code calls `tokio::spawn` / `tokio::task::spawn_blocking` directly (`auth.rs`, `git/repo.rs`, `voice/`, `providers_setup.rs` and others). That only needs a tokio runtime context: Tauri's today, the host's later.

**5. Process globals.** Many moving modules keep state in `OnceLock` / `static`: auth tokens and handle, the tracked backend, `LOG_DIR`, `DEVICE_ID`, the PTY registries, the HEAD watchers, the `gh` caches. That holds up only with one host per process.

**6. Tests pinned to the current layout.** CLAUDE.md says existing tests must not be modified without explicit instruction. These tests read source files by relative path or walk `src-tauri/src`, so a move breaks or weakens them:

- `lib.rs`: `the_startup_clone_token_push_runs_in_its_own_task_after_the_bind`, and the other 6 lib.rs-text tests.
- `backend_ready.rs`: both source-walk tests.
- `pty.rs`: the `ipc/github.rs` include.
- `mod.rs`: both walks.
- `updater.rs`: config and lockfile tests.

---

### 1.2 Tauri plugins and platform features

Locked versions, from `Cargo.lock`:

- `tauri`: 2.11.2
- `tauri-runtime-wry`: 2.11.2 (vendored)
- `tauri-plugin-dialog`: 2.7.1, which pulls in `tauri-plugin-fs` 2.5.1 and `rfd` 0.16.0
- `tauri-plugin-single-instance`: 2.4.5
- `tauri-plugin-updater`: 2.12.0
- `tauri-plugin-macos-fps`: 0.1.0

The tauri features are `macos-private-api`, `image-png` and `unstable`, plus `tray-icon` on Windows.

Equivalents marked *(verify)* are suggestions not checked against code in this repository. The GPUI ones in particular need checking against whichever GPUI source is chosen.

| Plugin / feature | Used for | Where | macOS (SwiftUI / AppKit) equivalent | Windows / Linux (GPUI or Rust crate) equivalent | Notes |
|---|---|---|---|---|---|
| `tauri-plugin-single-instance` 2.4.5 | A second launch focuses the running window and exits before it opens a window or binds the backend port. | `Cargo.toml`; `lib.rs:132-139` (registered first, release builds only); `lib.rs:949-959` (`single_instance_can_start`); callback `lifecycle::open_main_window` | LaunchServices keeps one instance per `.app` and reactivates it. Handle `applicationShouldHandleReopen(_:hasVisibleWindows:)`. A second copy started from the CLI is not blocked, so a host-side lock is still useful. | No GPUI facility found *(verify)*. Own lock plus IPC: a named mutex or local socket on Windows; a D-Bus name or a socket in `$XDG_RUNTIME_DIR` on Linux. Crates such as `single-instance` or `interprocess` *(verify)*. | Keyed on the identifier: the D-Bus name `com.fleetify.app.SingleInstance` is tested. Debug builds skip it so `dev:tauri:wt` can run beside `dev:tauri`. On Linux, a `zbus::Address::session()` guard avoids the plugin's panic without a session bus; remove it at plugin ≥ 2.5.4, which needs tauri 2.12. Must happen **before** `fleetify-host` binds the port. |
| `tauri-plugin-dialog` 2.7.1 | File picker with title and filters (`dialog_open_file`), folder picker (`dialog_open_folder`), save-as for the diagnostics zip (`logs_export`), the error message box when the start fails | `lib.rs:140`; `ipc/system.rs` (`dialog_open_file`, `dialog_open_folder`); `ipc/diagnostics.rs` (`logs_export`); `startup_window.rs:614-639`; capability `dialog:allow-open` | `NSOpenPanel` / `NSSavePanel` / `NSAlert`. SwiftUI `.fileImporter`, `.fileExporter`, `.alert`. | `rfd` directly (already in the lockfile). GPUI `prompt_for_paths` / `prompt_for_new_path` / `Window::prompt` *(verify)*. | No renderer code calls the plugin's JS API (grep of `ui/src`), so `dialog:allow-open` looks unused (open question 3). |
| `tauri-plugin-updater` 2.12.0 (`~2.12`, no default features; `rustls-tls`, `system-proxy`) | Background check and download with minisign signature verification, install on restart, passive install on Windows | `lib.rs:143` (plugin), `lib.rs:439-440` (state and auto updates), `lib.rs:78-79` (`set_system_cert_env`); `shell/updater.rs`; `tauri.conf.json` `plugins.updater`; `tauri.release.conf.json` `createUpdaterArtifacts` | Sparkle 2: appcast feed with EdDSA keys, not the current minisign key or `latest.json`. Alternatively a Rust updater in `fleetify-desktop` that checks the same minisign signature and replaces the `.app`, as the plugin does. | A crate that reads the same `latest.json` and minisign format, for example `cargo-packager-updater`, or Velopack *(verify)*. NSIS passive installer on Windows; AppImage self-replace; deb / rpm through the package manager. | `endpoints: []` in this repository: builds from it get no updates (commit `4b13d40`). Pinned to `~2.12` because 2.13 needs tauri 2.12, which would drop the vendored runtime. `requireSignedVersion: true`. The Linux certificate-variable workaround exists because of this plugin. |
| `tauri-plugin-macos-fps` 0.1.0 (macOS only) | Lifts WKWebView's ~60 Hz cap on macOS 13–15 through WebKit's private `_features` API; does nothing on macOS 26+. Not App Store safe. | `Cargo.toml` (macOS target); `lib.rs:153-154`; `tauri.conf.json` `plugins.macos-fps.enabled` | Not needed for SwiftUI / AppKit / Metal drawing, which renders at the display rate (`CAMetalDisplayLink` / `MTKView` with ProMotion frame-rate ranges). Needed only if a native app keeps an animated WKWebView. | n/a | |
| Tray icon (tauri feature `tray-icon`, Windows only) | Notification-area icon with Open / Quit, left click opens. Its mark follows the taskbar theme via a `winreg` / `RegNotifyChangeKeyValue` wait. `tray::ready()` gates "keep running on close". | `Cargo.toml` (Windows target: `tray-icon`, `winreg`, `windows-sys`); `lib.rs:585-586`; `shell/tray.rs` | None today: the Dock does the job (`RunEvent::Reopen`). Optional `MenuBarExtra` (SwiftUI, macOS 13+) or `NSStatusItem`. | `tray-icon` + `muda`, the crates Tauri wraps. No GPUI tray API found *(verify)*. Keep the registry theme watch. Linux: not built today (needs libayatana-appindicator at runtime). | |
| Window chrome | **macOS:** `TitleBarStyle::Overlay`, `hidden_title(true)`, traffic lights at (14, 24). **Windows / Linux:** `decorations(false)`; the renderer draws its own title bar; preload turns `mousedown` on `.drag-region` into `window_start_dragging`. Plus `window_minimize` / `window_maximize` / `window_close` and recentering on `window_set_size`. | `lib.rs:546-553`; `preload.js:19-28`; `shell/ipc/window.rs`; `shell/window_size.rs` | `titlebarAppearsTransparent`, `titleVisibility = .hidden`, `.fullSizeContentView` (SwiftUI `.windowStyle(.hiddenTitleBar)`). Moving the traffic lights needs AppKit (the `standardWindowButton` frames). | GPUI `TitlebarOptions { appears_transparent, .. }`, client-side decorations, `Window::start_window_move()` for drag areas *(verify)*. | The drag emulation exists because WebView2 ignores `-webkit-app-region`. `GDK_BACKEND=x11` is forced on Linux so the window can be positioned. |
| Window open animation, Dock icon, taskbar icon | **macOS:** `NSWindow.setAnimationBehavior(.documentWindow)` (objc2-app-kit), and a Dock icon set at runtime from `icons/icon.png` (avoids the adaptive rounded-rect background). **Windows:** light/dark taskbar icon swap (`window_set_taskbar_icon`). | `lib.rs:561-580`; `ipc/window.rs` (`window_set_taskbar_icon`) | `NSWindow.animationBehavior`, `NSApp.applicationIconImage`. | Per-window icon through Win32 (`WM_SETICON`); GPUI API unknown *(verify)*. | |
| Close-to-hide, reopen, quit | Close hides the window (Windows with the tray, macOS) while `keepRunningOnClose` is on. macOS Dock reopen. Shutdown at `RunEvent::Exit`. | `lib.rs:917-931`; `shell/lifecycle.rs` | `applicationShouldTerminateAfterLastWindowClosed` returns `false`; `windowShouldClose` hides (`orderOut`, or `NSApp.hide` in full screen); `applicationShouldHandleReopen` shows; `applicationWillTerminate` runs the host shutdown. | GPUI window-should-close and app-quit hooks *(verify)*. On Linux, closing quits. | The shutdown steps move to `fleetify-host` (§1.1a, `lifecycle`). |
| macOS menu bar (implicit) | No `.menu()` is set, so tauri 2.11.2 installs `Menu::default` on macOS (`app.rs:2236-2241`): App (About, Services, Hide, Hide Others, Quit), File (Close Window), Edit (Undo, Redo, Cut, Copy, Paste, Select All), View (Full Screen), Window (Minimize, Zoom, Close), Help (empty). | Not set anywhere in the app (implicit). | SwiftUI's default command groups, customised with `CommandGroup`; or the AppKit main `NSMenu`. The Edit menu supplies Cmd+C / V / X / A / Z in text views. | Windows / Linux: no app menu today (Tauri's default menu is macOS-only). GPUI on macOS, for development, needs `set_menus` and key bindings. | |
| Main window boot | Window built hidden on the custom scheme `fleetify-startup://` (placeholder page, 15 s). Page-load and navigation hooks. Error dialog and quit on a failed start. | `lib.rs:310-313`, `lib.rs:493-555`, `lib.rs:871-878`; `shell/startup_window.rs` | A loading view and an error alert bound to the host's `BackendStart`; `NSApp.terminate`. | A GPUI view on the same state; a GPUI prompt or `rfd::MessageDialog`. | The placeholder and white-flash avoidance only exist because of the webview. |
| JS bridge | `initialization_script(PRELOAD)` + `withGlobalTauri`; 143 commands; the event bus | `lib.rs:26`, `lib.rs:526`, `lib.rs:156-301`; `preload.js`; `tauri.conf.json` `app.withGlobalTauri` | None needed: the UI calls `fleetify-viewmodel` / `fleetify-desktop` in-process (FFI) and the backend through `fleetify-client`. | Same: in-process calls; events become Rust callbacks / streams (GPUI entities and subscriptions). | |
| IPC ACL | Build-time app manifest (`tauri_build::AppManifest::commands`), `capabilities/default.json`, the runtime capability `app-origin` for the release origin | `build.rs`; `app_commands.rs`; `permissions/app-commands.toml`; `capabilities/default.json`; `startup_window.rs:678-786`; `lib.rs:452-472` | None. The trust boundary becomes the in-process API plus the backend's access guard: host check, Origin check, `X-Fleetify-Token`. | Same. | Two of the three vendor patches harden this ACL (§1.4). |
| Child webview (tauri `unstable`) | The Browser panel: `Window::add_child` with a separate data store and user agent; runs `SELECT_JS` only; messages back through intercepted navigations | `Cargo.toml` (tauri `unstable`); `browser_embed.rs:688-811`; root `Cargo.toml` `[patch.crates-io]` | `WKWebView` in an `NSViewRepresentable`. A separate `WKWebsiteDataStore` (`init(forIdentifier:)` is macOS 14+, earlier needs a fallback). `WKUserScript` for `SELECT_JS`, `WKNavigationDelegate` for the sentinel protocol, **no** `WKScriptMessageHandler`. | GPUI has no webview. **Windows:** a WebView2 child HWND (wry or `webview2-com`) *(verify)*. **Linux:** a wry child outside a GTK tree is the raw X11 child-window path that patch v1 abandoned (keyboard focus, cursor, `BadWindow` crashes); Wayland support unknown. **High risk.** | The Wayland and X11 problems are documented in `FLEETIFY_PATCH.md`. |
| Asset embedding | `frontendDist` (`../dist`) embedded by `generate_context!`, read through `app.asset_resolver()`, served by the backend with its own CSP (`csp: null` in Tauri) | `tauri.conf.json` `build`; `build.rs`; `shell/ui_files.rs`; `lib.rs:606-607` | Not needed (`ServeOptions.ui = None`). | Not needed. | |
| `macos-private-api` / `macOSPrivateApi: true` | No call site in `src-tauri` needs it (no transparent windows). Added with macos-fps in `14e7ce2`. | `Cargo.toml`; `tauri.conf.json` | n/a | n/a | Open question 2. |
| `image-png` | `Image::from_bytes` for the Dock icon, tray marks and taskbar icons | `lib.rs:577`; `tray.rs`; `ipc/window.rs:132` | `NSImage` | GPUI image APIs; `tray-icon` takes RGBA, so decode with `png` / `image`. | |
| `disable_drag_drop_handler()` | Keeps HTML5 drag and drop working in WebView2 (session reorder, composer file drop) | `lib.rs:525` | n/a. Native drag and drop: SwiftUI `.onDrop` / `.dropDestination`. | GPUI drag and drop handlers. | |
| Linux GTK / WebKitGTK environment | Loopback hosts added to `NO_PROXY` / `no_proxy`; `GDK_BACKEND=x11`; a non-fatal `XSetErrorHandler` | `lib.rs:64-72`, `lib.rs:96-102`, `lib.rs:320-355` | n/a | A GPUI-only build needs neither `GDK_BACKEND` nor the X error handler, unless WebKitGTK is embedded. | The `NO_PROXY` change is inherited by agent processes (open question 9). |
| WebView2 cache cap | `--disk-cache-size=157286400` (150 MB) appended to `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` | `lib.rs:110-122` | n/a | Only if WebView2 is embedded. | |
| Path resolver | `app_data_dir` = `dirs::data_dir()/com.fleetify.app`; `app_log_dir` as a fallback | 33 `app_data_dir()` call sites (§1.1c); `logging.rs:130` | Compute the same path in Rust. The app is not sandboxed today (no `app-sandbox` entitlement); a sandboxed app would resolve to a container path. | Same `dirs` call. | Open question 4. |
| Managed state and async runtime | `.manage()`, `State<>`, `try_state`, `tauri::async_runtime` | §1.1c | Host-owned struct and tokio runtime. | Same. The legacy app could share the host's runtime via `tauri::async_runtime::set` *(verify)*. | |
| Deep links / URL schemes / file associations | **None**: no deep-link plugin, no URL scheme in `Info.plist` or `tauri.conf.json`. Sign-in uses a loopback redirect (`http://127.0.0.1:<random>/callback`). | `auth.rs` | Keep the same loopback flow; it is plain Rust. | Same. | |
| Microphone | `NSMicrophoneUsageDescription` (`Info.plist`), `com.apple.security.device.audio-input` (`Entitlements.plist`); capture with cpal | `Info.plist`; `Entitlements.plist`; `voice/capture.rs` | Same `Info.plist` key and entitlement; cpal still works. | cpal (WASAPI / ALSA / PulseAudio). | |
| Platform crates outside Tauri | `keyring` (apple-native, windows-native, linux-native-sync-persistent), `arboard`, `portable-pty`, `notify`, `cpal`, `whisper-rs`, `tiny_http`, `zip`, `which`, `libc` (`killpg`) | `src-tauri/Cargo.toml` | Reused as they are in `fleetify-desktop`. | Same. | `x11-dl`, `zbus` and `objc2-app-kit` serve only Tauri-specific code. |

---

### 1.3 Startup sequence (`src-tauri/src/lib.rs`)

**UI-independent?**

- **yes:** can live in `fleetify-host`.
- **no:** stays Tauri- or platform-specific.
- **partly:** explained in the Notes.

Line numbers are from `lib.rs` at `9790702`.

| # | Step | Code | UI-independent? | Notes |
|---|---|---|---|---|
| | **A. `run(intelligence)`, before the builder (still single-threaded)** | | | |
| 1 | Linux: add the loopback hosts to `NO_PROXY` and `no_proxy` | `lib.rs:64-72`, `fleetify_core::loopback::no_proxy_with_loopback` | partly | Exists because WebKitGTK sends the app's own page loads through `http_proxy`, so it must run before the first webview starts. Agent and sidecar processes inherit it, so dropping it changes their environment. |
| 2 | Linux: `shell::updater::set_system_cert_env()` | `lib.rs:78-79`; `updater.rs` | yes | Sets `SSL_CERT_FILE` / `SSL_CERT_DIR` to this system's CA paths when unset: otherwise the updater plugin sets Debian's, and child processes inherit them. Must come before any thread exists (test `the_certificate_variables_are_set_before_the_app_starts_a_thread`). In the host: before the tokio runtime is built. |
| 3 | Linux: `GDK_BACKEND=x11` unless already set | `lib.rs:96-102` | no | GTK. Native Wayland ignores client-side window positioning. |
| 4 | Windows: append `--disk-cache-size=157286400` to `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` | `lib.rs:110-122` | no | WebView2. |
| | **B. Builder** | | | |
| 5 | Single-instance plugin, if release build and `single_instance_can_start()`. Callback: `lifecycle::open_main_window`. | `lib.rs:132-139`, `lib.rs:949-959` | no | Registered first so a second launch exits before the other plugins, `setup()` and the backend bind (tests `a_release_build_registers_…`, `a_second_launch_opens_…`). |
| 6 | `tauri_plugin_dialog::init()` | `lib.rs:140` | no | |
| 7 | `tauri_plugin_updater::Builder::new().build()` | `lib.rs:143` | no | |
| 8 | macOS: `tauri_plugin_macos_fps::init()` | `lib.rs:153-154` | no | |
| 9 | `invoke_handler(generate_handler![…])`: 143 commands | `lib.rs:156-301` | no | See the commands table. `build.rs` checks this block against `APP_COMMANDS`. |
| 10 | `.manage(VoiceCaptureState)`, `.manage(DownloadCancelState)` | `lib.rs:302-307` | yes | These become fields of the voice service. |
| 11 | `register_uri_scheme_protocol("fleetify-startup", placeholder_response)` | `lib.rs:310-313` | no | The startup placeholder page. |
| | **C. `setup()`** (main thread; Tauri's tokio runtime is reached through `tauri::async_runtime`) | | | |
| 12 | Linux: non-fatal X error handler (`XSetErrorHandler`) | `lib.rs:320-355` | no | GDK otherwise aborts on async X errors; goes with patch v2. |
| 13 | `boot_start = Instant::now()` | `lib.rs:359` | yes | Used for `backend_bind_ms` and `cold_start_ms`. |
| 14 | `logging::init(app.handle())`, then `app.manage(guard)` | `lib.rs:365-367` | yes | The `AppHandle` is used only for the fallback log dir. Also installs the panic hook, crash flag, janitor and banner. The host must keep the `WorkerGuard` alive. |
| 15 | Warn when single instance is off | `lib.rs:370-375` | no | |
| 16 | `auth::set_app_handle(app.handle().clone())` | `lib.rs:378` | yes | With an event sink in place of the handle. It is the emitter for `fleet:auth-event`. |
| 17 | `config::sweep_stale_temp_files(dir)`, then `cloud_open_at_launch = config::startup_cloud_decision(dir)`, where `dir` is `app_data_dir` | `lib.rs:389-396` | yes | Must run before anything reads or writes `fleet.config.json`, including step 18 and the UI. Needs the identifier-based data dir. |
| 18 | Spawn `migration::migrate_api_keys_to_keychain` | `lib.rs:403-406` | yes | Async, so a slow keychain doesn't block startup. |
| 19 | `release = !cfg!(debug_assertions)`; `backend = backend_ready::port_from_env(FLEETIFY_BACKEND_PORT)`; `vite = vite_port()` (`VITE_PORT`, default 3000) | `lib.rs:413-417` | backend port: yes; Vite port: no | This is the only read of `FLEETIFY_BACKEND_PORT` (test `only_lib_rs_reads_the_backend_port_from_the_environment`). The Vite port only matters for the debug webview. |
| 20 | `watch::channel(BackendStart::Pending)`; `backend_ready::track(backend, rx)` | `lib.rs:424-426` | yes | Must run before anything could send a secret. |
| 21 | `ApiToken::generate()`; `app.manage(token.clone())` | `lib.rs:432-433` | yes | Read by `backend_api_token` and `providers_setup::ensure_backend_user`. The host should own it and give it to `fleetify-client`. |
| 22 | `app.manage(UpdaterState::new(release))`; `updater::spawn_auto_updates` | `lib.rs:439-440` | logic yes; plugin no | First check 10 s after launch, then every 6 h. |
| 23 | IPC grant: `startup_window::local_app_url(app.config(), tauri::is_dev())`, then `runtime_remote_origin(release, backend, vite, local)`, then `grant_app_origin` (`add_capability`) | `lib.rs:452-472` | no | The result is moved into the backend task: a failed grant keeps the backend from starting (step 29a). |
| 24 | `app_url = app_origin(release, backend, vite)`; `app_page_loaded = Notify`; `window_size::startup_window_size((760, 740))` | `lib.rs:488-492` | no | Release: `http://127.0.0.1:<backend>`. Debug: `http://localhost:<vite>`. |
| 25 | Build the main window | `lib.rs:493-555` | no | `WebviewWindowBuilder::new(app, "main", fleetify-startup://localhost/)`, then: `on_page_load(signal_app_page_loaded)`, `on_navigation(guard_main_navigation)`, title "Fleetify", `inner_size`, `visible(false)`, `disable_drag_drop_handler()`, `initialization_script(PRELOAD)`. Centered on the primary monitor, else `center()`. macOS: overlay title bar; others: `decorations(false)`. Then `build()`. Test: `the_main_window_has_the_navigation_guard`. |
| 26 | macOS: `NSWindow` animation behavior `DocumentWindow`; Dock icon from `icons/icon.png` | `lib.rs:561-580` | no | |
| 27 | Windows: `tray::create(app.handle())` | `lib.rs:585-586` | no | |
| 28 | Backend inputs: `addr = 127.0.0.1:<backend>`; `ui_files = served_ui(release, tauri::is_dev(), app.asset_resolver())`; `app_data_dir`; `app_origin` | `lib.rs:599-610` | partly | `served_ui` needs Tauri's asset resolver; a native host passes `ui: None`. |
| 29 | Spawn the **backend task** | `lib.rs:611-738` | yes; only the inputs from steps 23 and 28 are Tauri-specific | See the sub-steps below this table. |
| 30 | `set_embedded_reader` / `set_embedded_navigator`: closures calling `browser_embed::read_embedded_page` / `navigate_embedded_page` | `lib.rs:744-755` | no | The agent's `read_page` and `navigate` act on the visible Browser panel. The host API should accept optional hooks from the UI. |
| 31 | Spawn the **warm-up task** | `lib.rs:765-851` | yes | See the sub-steps below this table. |
| 32 | Spawn `integrations_cache::prime_gh_cli()` | `lib.rs:858-860` | yes | Does not depend on the backend. |
| 33 | Spawn `startup_window::load_app_when_ready(main_window, app_url, app_page_loaded, backend_start_rx, backend, boot_start)` | `lib.rs:871-878` | no | Polls the URL every 150 ms after `Bound`, then loads and reveals. Shows the placeholder after 15 s. On failure: dialog, then `exit(1)`. |
| 34 | `if !auth::is_no_auth()` (always true in release builds) | `lib.rs:882-913` | yes | See the sub-steps below this table. |
| 35 | `Ok(())` | `lib.rs:915` | — | |
| | **D. Events and run loop** | | | |
| 36 | `on_window_event`: `CloseRequested` goes to `lifecycle::on_close_requested` | `lib.rs:917-924` | no | Hide or close (test `close_requests_go_to_the_lifecycle_handler`). |
| 37 | `.build(tauri::generate_context!())` | `lib.rs:925-926` | no | Embeds the config, the ACL and the `frontendDist` assets. |
| 38 | `.run(lifecycle::on_run_event)` | `lib.rs:931` | Exit sequence: yes; Reopen: no | `RunEvent::Exit` runs `on_exit()`: HEAD watchers, piped PTYs, headless browser (at most 10 s), clean-shutdown flag. macOS `Reopen` runs `open_main_window`. Test: `the_app_runs_with_the_lifecycle_run_event_handler`. |

**Step 29, the backend task:**

- **a.** If the grant failed, send `Failed(Permissions)` and stop.
- **b.** If there are no UI files, send `Failed(UiFilesMissing)` and stop.
- **c.** Build the `RoutingSetup`. If a connected router needs the user id, fetch `auth::get_user_id()` with a 5 s timeout, then call `routing_setup::build(dir, uid)`. `routers_unresolved` is set when fewer keys resolved than routers are connected. With no data dir, use `RoutingSetup::default()`.
- **d.** Build `ServeOptions { ui, routing_setup, api_token, app_origins: vec![app_origin], intelligence }`.
- **e.** Call `fleetify_backend::serve(addr, opts)`.
  - On `Ok`: `mem::forget(handle)`, log `backend_bind_ms`, send `Bound`. If routers were unresolved, spawn a retry (60 × 3 s, user id with a 5 s timeout) that calls `routing_setup::reload_backend` once every key resolves and `bound_port()` is set.
  - On `Err`: send `Failed(Backend)`.
  - `serve` itself (`crates/fleetify-backend/src/boot.rs:66`) installs the intelligence, loads `.env` in debug builds, preloads the TLS roots, migrates `~/.fleet`, opens the DBs, and so on.

**Step 31, the warm-up task:**

- **a.** If `telemetry.posthog_enabled` is set in the config, call `posthog::set_enabled(true)`.
- **b.** If `cloud_open_at_launch`, call `telemetry::set_cloud_enabled(true)`. Both gates open early because the UI reads them on load.
- **c.** Wait for `wait_until_bound`. Then spawn `github_link::push_clone_token()` in its own task (test `the_startup_clone_token_push_runs_in_its_own_task_after_the_bind`). Then `wait_for_backend(health_url, 20, 200 ms)`; when it answers, call `providers_setup::warm_providers_at_boot`, otherwise log a warning.
- **d.** Call `telemetry::finish_cloud_sync_restore(saved_on)`, where `saved_on = cloud_open_at_launch && saved_cloud_choice == Some(true)`.

**Step 34, signed-in services** (skipped under `FLEETIFY_NOAUTH`):

- **a.** Spawn `account_devices::run_report_loop()`: report now, then every 15 min.
- **b.** `telemetry::set_signed_out_hook`, which spawns `account_devices::on_remote_sign_out()` when the socket closes with code 4401.
- **c.** Build a `BearerSource` from `auth::get_access_token(false)`, taking the `token` field.
- **d.** `cloud_auth::set_bearer_source(source.clone())`.
- **e.** Spawn `telemetry::run_ws_client_loop(source)`.

**Notes for M2 (moving the backend startup into `fleetify-host`)**

- **Inputs the host needs from its caller:**
  - the data dir (identifier-based) and the fallback log dir
  - an event sink
  - `Arc<dyn FleetIntelligence>`
  - an optional `UiAssets`
  - extra app origins (Vite in debug builds)
  - an optional pre-start gate (Tauri's grant result)
  - optional Browser-panel hooks
  - whether this is a release build
  - the app version
- **Outputs:** the `ApiToken`, the port, a `watch::Receiver<BackendStart>`, `bound_port()`, and a shutdown entry point (`on_exit`). The `ServerHandle` is leaked today (`mem::forget`); the host could keep it for a graceful stop.
- **Ordering constraints to keep:**
  1. Certificate variables (step 2) before the runtime.
  2. The single-instance check before the bind.
  3. The config sweep and cloud decision (17) before any config access.
  4. `track` (20) before any secret is sent.
  5. The telemetry gates opened early (31a/b).
  6. `push_clone_token` after the bind, in its own task (31c).
  7. The provider warm-up only after the health check.
- **Runtime:** every task spawns on `tauri::async_runtime`. If the host builds its own runtime, the legacy app has to share it with Tauri, or commands and host tasks will run on two runtimes.
- **Tests M2 will touch:**
  - `lib.rs`: `the_startup_clone_token_push_runs_in_its_own_task_after_the_bind` greps `lib.rs` for the spawn and for `wait_until_bound(warm_up_start)`.
  - `backend_ready.rs`: both source-walk tests.

  CLAUDE.md requires explicit approval before changing them.

---

### 1.4 Other `src-tauri` files

#### `src/main.rs` (12 lines)

- `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`: no console window in Windows release builds.
- `main()` calls `fleetify_app_lib::run(Arc::new(BasicIntelligence))`. Another build passes its own `FleetIntelligence`.
- Native: each app has its own entry point (Swift `@main` / GPUI `main`) that boots `fleetify-host` with the intelligence.

#### `src/lib.rs` (1,259 lines: 960 production, 299 test; 10 tests) — top-level items

- `#![warn(clippy::undocumented_unsafe_blocks)]`.
- `mod shell;` and `#[cfg(test)] mod app_commands;` (`build.rs` `include!`s the latter for tauri-build).
- `PRELOAD = include_str!("preload.js")` (line 26).
- `STARTUP_SIZE = (760.0, 740.0)` (line 31). It must match `ONBOARDING_SIZE` in `ui/src/App.tsx`, per the comment.
- `vite_port()` (lines 36-44): `VITE_PORT`, default 3000.
- `mobile_main()` (lines 48-54): `#[cfg(mobile)]`, `#[tauri::mobile_entry_point]`, `BasicIntelligence`. No mobile target is configured: `crate-type = ["cdylib", "rlib"]` keeps `cdylib` "for forward mobile compat", and `icons/android` and `icons/ios` are tracked.
- `pub fn run(intelligence)` (lines 59-932): §1.3.
- `single_instance_can_start()` (lines 949-959): `zbus::Address::session().is_ok()` on Linux, `true` elsewhere.
- `mod tests` (lines 961-1259), 10 tests, all reading `lib.rs` source, `Cargo.lock` or `tauri.conf.json`:
  - `a_release_build_registers_the_single_instance_plugin_before_any_other`
  - `the_certificate_variables_are_set_before_the_app_starts_a_thread`
  - `the_startup_clone_token_push_runs_in_its_own_task_after_the_bind`
  - `the_main_window_has_the_navigation_guard`
  - `a_second_launch_opens_the_main_window_as_the_tray_and_the_dock_do`
  - `close_requests_go_to_the_lifecycle_handler`
  - `the_app_runs_with_the_lifecycle_run_event_handler`
  - `the_app_and_the_single_instance_plugin_use_the_same_zbus`
  - `single_instance_is_off_when_zbus_cant_read_the_session_bus_address` (Linux)
  - `the_single_instance_dbus_name_built_from_the_identifier_is_valid` (Linux)

#### `build.rs` (44 lines)

- `include!("src/app_commands.rs")`. Panics, failing the build, when the `generate_handler!` block in `lib.rs` and `APP_COMMANDS` differ.
- In non-dev builds (`!tauri_build::is_dev()`) it requires `../dist/index.html`, panicking with "the UI isn't built: run npm run build before tauri build".
- `tauri_build::try_build(Attributes::new().app_manifest(AppManifest::new().commands(APP_COMMANDS)))` generates `permissions/autogenerated/*.toml` (an `allow-` and a `deny-` per command; gitignored) and the ACL that `generate_context!` compiles in.
- Native: nothing to carry over.

#### `src/app_commands.rs` (291 lines; 3 tests)

- `APP_COMMANDS`: the 143 command names, in `lib.rs` order. This is the app's ACL manifest.
- `registered_commands(lib_rs)` parses the single `generate_handler![…]` block.
- `manifest_drift` reports duplicates and differences in both directions.
- Shared by `build.rs` (through `include!`) and by the tests.
- Per-command detail belongs in the commands table.

#### `src/preload.js` (694 lines)

- Injected into the main webview as an initialization script (`lib.rs:526`). Relies on `withGlobalTauri` (`window.__TAURI__`).
- Turns a left `mousedown` on `.drag-region` (unless the nearest marked ancestor is `.no-drag`) into `window_start_dragging`, because WebView2 ignores `-webkit-app-region`.
- `window.fleetify` covers auth (`signIn`, `signOut`, `userinfo`, `getAccessToken`, `getState`, `getApiToken`, `onAuthEvent`), `sendFeedback`, `detectEditors`, `openInEditor`, and the updater (`updaterStatus`, `updaterCheck`, `updaterRestart`, `onUpdaterStatus`).
- `window.electronAPI` is a `Proxy` over the remaining commands, under Electron-era names (`getConfig`, `setConfig`, `ptySpawn`, …). Unknown methods resolve to `undefined`, and unknown `on*` methods return a no-op unsubscribe.
- It invokes 134 distinct commands from 135 literal `invoke("…")` calls. The other 9 (`browser_embed_*`, `browser_url_app_ports`) are called from `ui/src/components/workspace/views/browser-view.tsx` through `window.__TAURI__.core.invoke`.
- It listens to 10 event names:
  - `fleet:auth-event`
  - `fleet:updater-status`
  - `gh-auth-event`
  - `git:head-changed`
  - `ollama-pull-progress`
  - `github-link-changed`
  - `github-link-browser-fallback`
  - `voice-model-progress`
  - `pty:data:<id>`
  - `pty:exit:<id>`
- Native: not carried over. It is still the clearest list of what the renderer expects from the shell, for the view models to replace with in-process calls.

#### Capabilities and permissions

- **`capabilities/default.json`** (7 lines): identifier `default`, `webviews: ["main"]`, permissions `core:default`, `core:event:default`, `dialog:allow-open`, `app-commands`. Covers only what Tauri treats as local origins (`devUrl` in dev mode, its custom schemes) and never the Browser panel's webview.
- **Runtime capability `app-origin`** (`startup_window::runtime_capability`, granted at `lib.rs:452-472`): the same 4 permissions, with `remote` set to the app origin and `local(false)`, for the `main` webview only. The app origin is `http://127.0.0.1:<backend port>` in release builds; debug builds get the grant only when Vite is not the local `devUrl`. A failed grant stops the start (`StartFailure::Permissions`).
- **`permissions/app-commands.toml`** (154 lines): the set `app-commands` with 143 `allow-*` entries. A test keeps it equal to `APP_COMMANDS`.
- **Generated, gitignored:** `permissions/autogenerated/` (143 files) and `gen/schemas/`.
- **Native:** no IPC ACL. `fleetify-client` must send `X-Fleetify-Token`. A native client sends no `Origin` header, which the backend's guard accepts (`crates/fleetify-backend/src/access.rs`, rule 2). So `app_origins` can be empty for native builds.

#### `tauri.conf.json` (92 lines), overlay and plists

- **Identity:** identifier `com.fleetify.app`, productName `Fleetify`, version `0.4.0` (the workspace version is also 0.4.0).
- **Build:**
  - `frontendDist`: `../dist`
  - `devUrl`: `http://localhost:3000`
  - `beforeDevCommand`: `npm run build:sidecars && npm run dev`
  - `beforeBuildCommand`: `npm run build:sidecars:release && npm run build`
- **App:** `withGlobalTauri: true`, `macOSPrivateApi: true`, `windows: []` (the main window is built in `setup()`), `security.csp: null` (the backend sets the CSP on the UI it serves).
- **Plugins:**
  - `macos-fps.enabled: true`.
  - `updater`:
    - `pubkey`: a base64 minisign public key, key id `44C694713A20D751`. It lives inline in `tauri.conf.json` and the plugin reads it at startup; tests decode it.
    - `endpoints`: `[]`
    - `requireSignedVersion`: `true`
    - `windows.installMode`: `passive`
- **Bundle:**
  - **Targets:** `nsis` (Windows); `app` and `dmg` (macOS); `deb`, `rpm` and `appimage` (Linux).
  - **`externalBin`:** the 4 MCP sidecars, `binaries/fleet-{memory,dispatch,reveng,browser}-mcp`. `scripts/build-sidecars.mjs` stages each as `<bin>-<target triple>`, and Tauri strips the triple.
  - **Resources:** `LICENSE`, `NOTICE` and 3 licence texts, all under `legal/`.
  - **Icons:** 32, 128 and 128@2x PNGs, `.icns`, `.ico`.
  - **Metadata:** publisher, copyright, license `FSL-1.1-ALv2`, category `DeveloperTool`, short and long descriptions.
  - **Windows:** `wix.language: en-US`, inert because `msi` is not a target. NSIS uses `lzma` compression and `installMode: currentUser`.
  - **macOS:** `minimumSystemVersion: "11.0"`, `hardenedRuntime: true`, `entitlements: Entitlements.plist`.
  - **Linux:** deb `section: devel`, `depends: libwebkit2gtk-4.1-0 (>= 2.40)`. No rpm- or AppImage-specific settings.
- **`tauri.release.conf.json`** (11 lines): merged with `--config` by the release workflow, which no longer lives in this repository (commit `4b13d40`). Sets `createUpdaterArtifacts: true`, adds the `../THIRD-PARTY-NOTICES` resource, and sets `beforeBuildCommand: npm run build` (the workflow stages the release sidecars itself).
- **`Info.plist`:** `NSMicrophoneUsageDescription`. **`Entitlements.plist`:** `com.apple.security.device.audio-input`, and nothing else (a test checks that).
- **What native bundles must carry over:**
  - The identifier: it sets the data dir and the D-Bus name.
  - The 4 sidecars next to the executable. Release builds look only in `current_exe().parent()` (`fleetify-backend/src/services/mcp/registry.rs`, `sidecar_path`); for a SwiftUI app that is `Contents/MacOS/`.
  - The legal resources.
  - The microphone usage string and entitlement.
  - Hardened runtime.

#### `vendor/tauri-runtime-wry` (summary of `FLEETIFY_PATCH.md`, 284 lines)

A verbatim copy of `tauri-runtime-wry` 2.11.2 with three marked changes in `src/lib.rs` (5,710 lines), applied through `[patch.crates-io]` in the root `Cargo.toml`. The copy must stay the same version that `tauri` pulls in. That is why `tauri-plugin-updater` is pinned to `~2.12` and `tauri-plugin-single-instance` stays on 2.4.5: their next versions need tauri 2.12.

1. **`FLEETIFY PATCH v2`: positioned child webviews on Linux (functional).**
   - **Problem:** upstream packs `add_child` webviews into the window's vertical `gtk::Box`, so the Browser panel stacks full-width under the content and `set_bounds` does nothing.
   - **Fix:** the window's own content webview is built into a `GtkOverlay`. Genuine children go into a pass-through `GtkFixed` layer (`fleet_embed_fixed_layer`). `fleet_sync_fixed_child` mirrors `SetBounds` / `SetSize` / `SetPosition` into it, and `WebviewMessage::Close` destroys the GTK widget explicitly, so no zombie webview is left. Everything stays inside GDK's tracking.
   - **Removed v1:** a raw X11 child through wry's `build_as_child`. It broke keyboard focus, cursor updates and stability (fatal `BadWindow`).
   - **Companion:** the non-fatal X error handler in `setup()`.
2. **`FLEETIFY PATCH postmessage-ipc` (security, WebKitGTK).**
   - **Problem:** wry tags every postMessage with the *main frame's* URL. Tauri takes that URL as the origin and checks only the invoke key, and pages can read that key from Tauri's injected scripts. So a frame inside the app's page (a cross-origin iframe such as the Preview pane) could call any command the page may call, including `pty_spawn`.
   - **Fix:** `postmessage_ipc_request` rewrites the URI of every postMessage IPC request on WebKitGTK to `http://postmessage-ipc.invalid/`. No capability matches that origin, so requests are refused with an error rather than dropped. The app's own IPC keeps working over `ipc://`.
   - macOS (which reports the sending frame) and WebView2 (where frames can't post) are not affected.
3. **`FLEETIFY PATCH ipc-free-webview` (security).** The webview labelled `browser-embed` gets:
   - no IPC handler;
   - none of Tauri's initialization scripts: only scripts that start with `/* fleetify:browser-embed */` survive, which here means `SELECT_JS`;
   - no `ipc` scheme on macOS and Windows. On Linux the scheme is per web context and shared, but the panel's requests carry no invoke key.

   The panel reports back only by navigating to `https://fleet.internal/…`, which the app intercepts and cancels.

**Security properties that must survive in a non-Tauri webview:**

- **(a) No bridge into a webview that shows untrusted content** (the Browser panel, and the Preview pane if it remains a webview):
  - no script message handler (`WKScriptMessageHandler` on macOS, `WebMessageReceived` / host objects on WebView2);
  - no injected bridge script and no secret token;
  - communication back only through intercepted, cancelled navigations;
  - a separate data store, and the backend's browser URL policy (`fleetify_backend::services::browser_url::{check_open, check_page_navigation}`, which also refuses the app's own loopback ports).
- **(b) Per-frame authorization in any privileged webview** kept by a native UI (a hybrid screen, for example). Check each message's sending frame and origin, for example `WKScriptMessage.frameInfo.isMainFrame` and `securityOrigin`. Never authorize from the main frame's URL or a shared key alone.

`FLEETIFY_PATCH.md` says `BROWSER_EMBED_LABEL` lives in `src-tauri/src/shell/ipc/mod.rs`. It is in `shell/browser_embed.rs:17`: doc drift.

---

### Open questions

1. **Updater endpoints.** `tauri.conf.json` has `"endpoints": []` since `4b13d40`, whose message says builds from this repository "have no automatic updates". `updater.rs::tests::the_updater_asks_fleetify_dev_then_github` still asserts two endpoints: `https://fleetify.dev/api/desktop/update/…` and GitHub's `releases/latest/download/latest.json`. It should fail at HEAD (not run here). CI's test step is advisory (`continue-on-error: true` in `.github/workflows/ci.yml`). Which endpoints will native builds use?
2. **`macos-private-api` / `macOSPrivateApi: true`.** Added in `14e7ce2` together with macos-fps. No call site in `src-tauri` needs it. Is it still required?
3. **`dialog:allow-open`** is granted in `capabilities/default.json`, but no renderer code uses the dialog plugin's JS API. Is the grant unused?
4. **Data and identity parity.** `fleet.config.json` and `device-id` live in `dirs::data_dir()/com.fleetify.app`. Logs live in `logging::friendly_log_dir`. Keychain items use the services `Fleetify`, `Fleetify-GitHub`, `Fleetify-Provider-*`, `Fleetify-Router-*` and `Fleetify-Voice`. Should native apps keep the identifier `com.fleetify.app` and share all of this with the legacy app? On macOS, can a differently signed app read keychain items created by the Tauri build without a prompt? (Verify.)
5. **Browser panel on GPUI.** GPUI has no webview, and on Linux a wry child outside a GTK tree has the problems patch v1 documented. Is the Browser panel in scope for the Windows / Linux app?
6. **Logic in `ipc/`.** 10 files, 3,305 production lines including their wrappers, hold more than wrappers: `providers`, `ollama`, `github`, `installers`, `routers`, `system`, `diagnostics`, `fs`, `git_ai`, and `auth::identity_changed`. Should they be extracted before M3, or with each feature?
7. **Loopback HTTP inside one process.** `providers_setup` and `routing_setup` send keys to the backend over HTTP (`/api/internal/*` with the shell secret). Should `fleetify-host` call the backend directly instead?
8. **Tests pinned to the current layout** (§1.1c point 6, §1.3 M2 notes). Who approves adapting them? CLAUDE.md forbids changing tests without explicit instruction.
9. **Linux process environment.** `NO_PROXY` loopback (step 1) and `SSL_CERT_*` (step 2) exist for WebKitGTK and the updater plugin, but agent processes inherit both. Should `fleetify-host` keep them for parity?
10. **App version.** Four call sites use `env!("CARGO_PKG_VERSION")`: `logging` banner, `github_pr` User-Agent, `account_devices` `appVersion`, `ipc/diagnostics`. After the move, should the host pass in the bundle version?
11. **Crate boundaries.** Nothing from the shell maps to `fleetify-content`; confirm that. Is file I/O allowed in `fleetify-viewmodel` (`window_size`, the `lifecycle` policy)?
12. **Single instance in native builds.** It must be checked before `fleetify-host` binds the backend port. Does the host own it, or each UI?

## 2. Tauri commands and the preload API

### Legend

**Paths.** Handler and "Calls into" paths are under `src-tauri/src/shell/` (`ipc/git.rs` = `src-tauri/src/shell/ipc/git.rs`, `shell::git::commit` = the function in `shell/git/`). Renderer paths are under `ui/src/` with `components/` left out (`git/branch-strip.tsx` = `ui/src/components/git/branch-strip.tsx`); `lib/`, `hooks/`, `stores/`, `services/` and the top-level files keep their folder. No folder under `components/` shares a name with a top-level folder, so this is unambiguous.

**Reach notation.** `A → B, C` means B and C reach the command through A: a typed wrapper (`lib/git-api.ts`, `lib/providers-api.ts`, `lib/routers-api.ts`, `lib/github-link-api.ts`, `lib/voice-api.ts`, `lib/account-devices-api.ts`), a helper (`lib/links.ts`, `lib/clipboard.ts`, `lib/log.ts`, `lib/api-token.ts`, `lib/api/scan.ts`, `lib/api/repos.ts`, `settings/general/_config.ts`), or a hook/store that re-exposes it. "(direct)" marks a call to `window.electronAPI…` that skips an existing wrapper.

**Status.**

- `move`: native UIs need the operation. Its logic goes to the Target module, and the native viewmodels call it there. While the webview app still ships, its Tauri command shrinks to a one-line forwarder. That applies to every `move` row and isn't repeated per row.
- `stay`: the logic moves, but native UIs have no counterpart call because they get the same thing in-process. The Tauri command stays in `src-tauri` as a thin wrapper, for the webview only. Target says so.
- `rewrite`: welded to Tauri window, webview or plugin types. Each native UI re-implements it (Target `UI layer`), or it needs a replacement that doesn't depend on Tauri.
- `drop`: native apps don't need it. Either it exists only because the UI is a webview, or nothing calls it at this commit.

---

### 2.1 Count check

| Check | Result |
|---|---|
| Entries in `APP_COMMANDS` (`src-tauri/src/app_commands.rs`) | **143**, no duplicates |
| Paths in `generate_handler!` (`src-tauri/src/lib.rs`, one block) | **143**, the same names in the same order |
| Difference between them | **None**. `build.rs` `include!`s `app_commands.rs` and fails the build on drift (`manifest_drift`). A unit test runs the same check. `lib.rs` compiles `mod app_commands` only under `#[cfg(test)]`. |
| `allow-*` entries in `permissions/app-commands.toml` | 143, the same set. `capabilities/default.json` grants them to the `main` webview only. |
| Commands compiled only on some platforms | **None at registration**. The parser in `app_commands.rs` rejects `#[cfg]` inside the handler block, and no `#[tauri::command]` fn is cfg-gated. Platform or feature differences exist only inside bodies (next row). |
| Body-level `#[cfg]`/`cfg!`/feature branches | `shell_show_item_in_folder` (`#[cfg]` per OS: `explorer /select`, `open -R`, D-Bus `FileManager1` with an xdg-open fallback, generic fallback). `gh_auth_login_launch`, `shell_install_provider` and `shell_install_ollama` (`cfg!(windows)` / macOS runtime branches). `browser_embed_devtools` (`#[cfg(any(debug_assertions, feature = "devtools"))]`, a no-op otherwise). `voice_list_models` and `voice_download_model` (cargo feature `local-whisper`, on by default; without it they answer `supported:false` / `LOCAL_UNAVAILABLE`). `updater_restart` (`#[cfg(windows)] mark_clean_shutdown`, because the Windows installer exits the process). `window_can_keep_running` (per-OS policy, plus a tray icon that exists only on Windows). |
| The planning document's "145 commands" | **Wrong for commands: there are 143.** No commit in history had 145 (`APP_COMMANDS` went 134, 137, 138, 139, 140, 141, then 137 when 4 commands moved out in `4b13d40`, then 143 when 6 `account_*` were added in `903e867`). **145 is the number of preload API members**: 14 on `window.fleetify` plus 131 leaves on `window.electronAPI` (see §2.3). |
| How the 145 members map to commands | 11 members are event listeners. 134 members invoke **133 distinct commands** (`github.beginOAuth` and `github.addInstallation` both call `github_begin_oauth`). Preload's `mousedown` drag handler invokes 1 more (`window_start_dragging`). That makes **134 commands reachable through preload**. The other **9** (8 `browser_embed_*` plus `browser_url_app_ports`) are invoked only by `workspace/views/browser-view.tsx` through `window.__TAURI__.core.invoke`, which also invokes `shell_open_external` directly. |
| Commands with no caller in `ui/src` | 6: `auth_userinfo`, `gh_auth_login_launch`, `github_refresh_link`, `providers_get_account_key_preview`, `providers_set_ollama_cloud_base_url`, `voice_transcribe`. That leaves 137 in use. |
| Return types | 134 return untyped `serde_json::Value` envelopes (`{ok, error, code}`, `{success, …}`). 2 return `String`, 2 `Option<String>`, 1 `bool`, 1 `Vec<u16>`, and 3 return `Result<…, String>` (the updater commands). |
| Sync (non-async) commands | 8, which Tauri runs on the main thread: `backend_api_token`, `app_log`, `logs_open_folder`, `voice_list_devices`, `voice_set_byok_key`, `voice_has_byok_key`, `voice_cancel_download`, `browser_url_app_ports`. Keychain and cpal calls run there too. |

Commands per handler module, as registered:

| Module | Commands | Module | Commands |
|---|---|---|---|
| `ipc/git.rs` | 28 | `ipc/routers.rs` | 7 |
| `ipc/providers.rs` | 16 | `ipc/ollama.rs` | 7 |
| `ipc/github.rs` | 12 | `ipc/account.rs` | 6 |
| `shell/browser_embed.rs` | 9 | `ipc/auth.rs` | 6 |
| `ipc/voice.rs` | 9 | `ipc/git_ai.rs` | 6 |
| `ipc/system.rs` | 8 | `ipc/settings.rs` | 5 |
| `ipc/window.rs` | 7 | `ipc/pty.rs` | 5 |
| `ipc/diagnostics.rs` | 4 | `ipc/installers.rs` | 3 |
| `shell/updater.rs` | 3 | `ipc/fs.rs` | 2 |

**Status totals (§2.2):** move 112, stay 2, rewrite 20, drop 9.

---

### 2.2 Commands

Every command appears exactly once below. Groups: auth (6), settings/telemetry (5), system/shell (6), window (7), browser_embed (9), fs/dialog (4), git (28), git_ai (6), github (12), pty (5), voice (9), installers (3), providers (16), ollama (7), routers (7), account (6), diagnostics (4), updater (3). Total 143.

#### 2.2.1 auth (6)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `auth_sign_in` | `ipc/auth.rs::auth_sign_in` | Browser sign-in (OAuth2 code + PKCE) against the Fleetify IdP. Answers `{ok,user,expiresAt}` or `{ok:false,error,kind}`, then re-pushes per-user state to the backend in the background. | `shell::auth::sign_in` (loopback redirect, `fleetify_backend::open_external::open_url`, token exchange, refresh token saved to keychain service `Fleetify`, `account_devices::spawn_report`), `auth::userinfo`, then `identity_changed` (`clone::set_github_token(None)`, `providers_setup::ensure_backend_user` + `reload_backend`, `routing_setup::reload_backend`, `github_link::push_clone_token`) | `fleetify-desktop::auth::sign_in`; the after-sign-in push goes to `fleetify-host::identity::on_identity_changed` | onboarding/welcome-screen.tsx | move |
| `auth_sign_out` | `ipc/auth.rs::auth_sign_out` | Sign out, then clear the provider keys, router keys and clone token the backend holds | `shell::auth::sign_out` (deletes the keychain entry, emits `fleet:auth-event` signed-out/user), `identity_changed` | `fleetify-desktop::auth::sign_out` + `fleetify-host::identity::on_identity_changed` | App.tsx, lib/api/client.ts | move |
| `auth_userinfo` | `ipc/auth.rs::auth_userinfo` | OIDC userinfo of the signed-in user, or `null` | `shell::auth::userinfo` (GET `<issuer>/api/auth/oauth2/userinfo`) | drop. Nothing calls it; `auth::userinfo` stays inside `fleetify-desktop::auth`, where `sign_in` and `get_state` use it. | — | drop |
| `auth_get_access_token` | `ipc/auth.rs::auth_get_access_token` | Returns the OIDC access token `{token,expiresAt}`, refreshing it when stale or on `force`, or `null`. The token crosses IPC. | `shell::auth::get_access_token` (`refresh_if_needed`, which emits `refreshed` or `signed-out`) | Logic: `fleetify-desktop::auth::get_access_token`, which `fleetify-client` takes in-process as its bearer source. **Tauri cmd stays as a thin wrapper** for the webview's `apiFetch` and sockets. | lib/api/client.ts, lib/api/sockets.ts, services/ws/attach.ts | stay |
| `auth_get_state` | `ipc/auth.rs::auth_get_state` | Session state `{signedIn,user?,noAuth?,transient?}`. When the IdP refuses the saved refresh token, it also runs `identity_changed`. | `shell::auth::get_state`, `identity_changed` | `fleetify-desktop::auth::get_state` (+ `fleetify-host::identity`); viewmodel session store | App.tsx, lib/api/client.ts | move |
| `backend_api_token` | `ipc/auth.rs::backend_api_token` (sync) | This run's backend API token, sent as the `X-Fleetify-Token` header or the `api_token` query parameter | `tauri::State<fleetify_backend::access::ApiToken>`, generated in `lib.rs` setup | Logic: `fleetify-host` generates the `ApiToken` and hands it to the backend and to `fleetify-client` in-process. **Tauri cmd stays as a thin wrapper** for the webview. | lib/api-token.ts → lib/api/client.ts, lib/api/sockets.ts, layout/app-shell.tsx, workspace/views/browser-view.tsx | stay |

#### 2.2.2 settings/telemetry (5)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `config_get` | `ipc/settings.rs::config_get` | The whole `fleet.config.json` (renderer prefs), or `{}` without a data dir | `shell::config::load_config_from(app_data_dir)` | `fleetify-desktop::config::load` (config dir injected); settings viewmodel | App.tsx, chat/chat-view.tsx, agent/new-agent-dialog.tsx, fleet/fleet-island-panel.tsx, layout/app-shell.tsx, onboarding/first-launch-tour.tsx, onboarding/onboarding-chat.tsx, settings/providers-section.tsx, settings/general/_config.ts (→ window/startup/attribution/updates/notifications cards), lib/bypass-permissions.ts, stores/app-store.ts, stores/discovered-models-store.ts | move |
| `config_set` | `ipc/settings.rs::config_set` | Replace `fleet.config.json` but keep the file's `telemetry` section; answers `{ok,error?}` | `shell::config::replace_config_keeping_telemetry` | `fleetify-desktop::config::replace_keeping_telemetry`. Native should patch through `config::update_config` instead of replacing the whole file. | App.tsx, onboarding/first-launch-tour.tsx, onboarding/onboarding-chat.tsx, settings/providers-section.tsx, stores/discovered-models-store.ts, settings/general/_config.ts (`saveConfigPatch`/`useConfigCard` → general cards, fleet/fleet-island-panel.tsx, lib/bypass-permissions.ts) | move |
| `telemetry_get_config` | `ipc/settings.rs::telemetry_get_config` | `{distinct_id, posthog_enabled, cloud_enabled, cloud_choice}`: the live backend gates plus the saved dashboard choice | `fleetify_backend::services::telemetry::device_id::get_or_create`, `shell::telemetry::telemetry_config_now` (`posthog::is_enabled`, `telemetry::cloud_enabled`, `config::saved_cloud_choice`) | `fleetify-desktop::telemetry::config_now` (gates read from the in-process backend through `fleetify-host`) | App.tsx (→ lib/posthog.ts `initPostHog`), onboarding/dashboard-sync-question.ts, settings/general/privacy-card.tsx | move |
| `telemetry_set_posthog_enabled` | `ipc/settings.rs::telemetry_set_posthog_enabled` | Save the product-analytics choice and flip the backend's PostHog gate live. Answers `{ok:false}` when the save fails; the gate flips anyway. | `config::persist_posthog_choice`, `fleetify_backend::services::telemetry::posthog::set_enabled` | `fleetify-desktop::telemetry::set_posthog_enabled` (gate through `fleetify-host`) | onboarding/onboarding-chat.tsx, settings/general/privacy-card.tsx | move |
| `telemetry_set_cloud_enabled` | `ipc/settings.rs::telemetry_set_cloud_enabled` | Save the dashboard-sync choice and set the cloud gate. Turning it off purges the queue and drops the socket. | `config::persist_cloud_choice`, `shell::telemetry::set_cloud_sync_by_user` → `telemetry::set_cloud_enabled` | `fleetify-desktop::telemetry::set_cloud_enabled` (gate through `fleetify-host`) | onboarding/onboarding-chat.tsx, onboarding/dashboard-sync-notice.tsx, settings/general/privacy-card.tsx | move |

#### 2.2.3 system/shell (6)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `shell_open_external` | `ipc/system.rs::shell_open_external` | Open a web or mail link in the system browser; anything else is refused | `fleetify_backend::open_external::open_url` | `fleetify-desktop::os::open_url` (the policy lives in `fleetify_backend::open_external` today) | lib/links.ts (`openExternalUrl`/`openLink` → 31 files, incl. lib/link-guard.ts, the global click guard from main.tsx; markdown-link.tsx `followLink`; git/branch-strip.tsx; git/pr-dialog.tsx), workspace/views/browser-view.tsx (direct `__TAURI__` invoke) | move |
| `shell_show_item_in_folder` | `ipc/system.rs::shell_show_item_in_folder` | Reveal a file, selected, in the OS file manager | `open_external::path_to_reveal`, `reveal_in_file_manager` (`explorer /select`, `open -R`, D-Bus `FileManager1.ShowItems` with an xdg-open fallback) | `fleetify-desktop::os::reveal` | settings-page.tsx, library-page.tsx, workspace/panes/file-view.tsx, marketplace/publish/PublishView.tsx, chat/chat-view.tsx | move |
| `shell_open_path` | `ipc/system.rs::shell_open_path` | Open a local folder or document file with its default app; anything else is refused | `fleetify_backend::open_external::open_ui_path` | `fleetify-desktop::os::open_path` | library-page.tsx, layout/open-in-menu.tsx | move |
| `detect_editors` | `ipc/system.rs::detect_editors` | Editors found on PATH (VS Code, Insiders, Cursor, Visual Studio, Sublime, IntelliJ) | `which::which` over `EDITOR_CANDIDATES` | `fleetify-desktop::editors::detect` | layout/open-in-menu.tsx | move |
| `open_in_editor` | `ipc/system.rs::open_in_editor` | Open a project folder in the chosen editor | `editor_bin`, `open_external::path_to_reveal`, spawn through `fleetify_core::process::command` | `fleetify-desktop::editors::open` | layout/open-in-menu.tsx | move |
| `clipboard_write` | `ipc/system.rs::clipboard_write` | Put text on the OS clipboard | `arboard::Clipboard::set_text` | UI layer (NSPasteboard / GPUI clipboard). It exists because `navigator.clipboard` fails while the webview is unfocused. | onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx, settings/agents/agent-card.tsx, lib/clipboard.ts (`copyText` → settings-page.tsx, settings/integrations/github-integration-tile.tsx, cli-login/command-sign-in.tsx, cli-login/cli-login-panel.tsx, chat/auth-required-card.tsx) | rewrite |

#### 2.2.4 window (7)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `window_start_dragging` | `ipc/window.rs::window_start_dragging` | Start an OS move-drag of the main window | `tauri::Window::start_dragging` (main window looked up with `get_window`) | UI layer (native drag regions / title bar) | preload's `document` `mousedown` handler, on any `.drag-region` not under `.no-drag` (the class is used in 15 files, e.g. layout/windows-title-bar.tsx, layout/sidebar-shell.tsx, onboarding/welcome-screen.tsx) | rewrite |
| `window_minimize` | `ipc/window.rs::window_minimize` | Minimize the main window | `Window::minimize` | UI layer | layout/window-controls.tsx (in-app title bar, Windows and Linux) | rewrite |
| `window_maximize` | `ipc/window.rs::window_maximize` | Toggle maximize | `Window::is_maximized` / `maximize` / `unmaximize` | UI layer | layout/window-controls.tsx | rewrite |
| `window_close` | `ipc/window.rs::window_close` | Close the main window; the close handler hides it instead when "keep running" applies | `Window::close` → `lifecycle::on_close_requested` (`close_action`) | UI layer. The close-to-tray policy (`lifecycle::close_action`, `keep_running_from`) is pure and can be shared. | layout/window-controls.tsx | rewrite |
| `window_set_size` | `ipc/window.rs::window_set_size` | Resize in logical px, save the size for the next launch, and optionally re-center on the current monitor | `Window::set_size`, `window_size::window_size_json` → `<fleetify_home>/window-size.json`, `window_size::centered_on(tauri::Monitor)`, `Window::set_position` | UI layer (native frame restore; the size-file helpers could stay in `fleetify-desktop`) | App.tsx (onboarding 760×740 ↔ main 1500×960) | rewrite |
| `window_set_taskbar_icon` | `ipc/window.rs::window_set_taskbar_icon` | Swap the window/taskbar icon for the light or dark system theme. The renderer detects the theme with `matchMedia`. | `Window::set_icon` with PNGs embedded at compile time | UI layer | App.tsx | rewrite |
| `window_can_keep_running` | `ipc/window.rs::window_can_keep_running` | Whether closing the window keeps the app running here: on Windows while the tray icon exists, on macOS always, on Linux never | `lifecycle::can_keep_running(PLATFORM, tray::ready())` | UI layer (tray and Dock are per platform; the pure policy fn could live in `fleetify-viewmodel`) | settings/general/window-card.tsx | rewrite |

#### 2.2.5 browser_embed (9)

All 9 are invoked only by `workspace/views/browser-view.tsx`, through `window.__TAURI__.core.invoke`. Preload doesn't wrap them.

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `browser_embed_create` | `shell/browser_embed.rs::browser_embed_create` | Create the Browser panel's native child webview at a logical rect (or reuse it: navigate and reposition) | `embed_url` (`fleetify_backend::services::browser_url::check_open`), `new_panel` (`WebviewBuilder` with a persistent `data_store_identifier`, a Safari UA, the `SELECT_JS` init script, the `on_navigation` sentinel handler and `on_page_load`), `Window::add_child`. Emits `browser-embed:url/pick/meta/read`. | UI layer: WKWebView in SwiftUI; GPUI has no web view (needs wry/WebView2 or a separate window). The pure parts can be shared: `SELECT_JS`, `panel_navigation`, `pick_ends_selection`, `apply_select`. | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_navigate` | `shell/browser_embed.rs::browser_embed_navigate` | Navigate the panel after a URL policy check | `embed_url`, `Webview::navigate` | UI layer | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_set_bounds` | `shell/browser_embed.rs::browser_embed_set_bounds` | Glue the panel to its DOM slot rect. Pushed every frame while resizing; 1×1 "hides" it under DOM popovers. | `Webview::set_bounds` | UI layer (native layout makes it moot) | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_set_select` | `shell/browser_embed.rs::browser_embed_set_select` | Arm or disarm element-select in a mode (ask, copy:css/xpath/component/html/text) | `apply_select` (`SELECT_ARMED`), `Webview::eval` | UI layer (+ the shared JS) | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_nav` | `shell/browser_embed.rs::browser_embed_nav` | Back, forward or reload | `Webview::eval(history.back() / history.forward() / location.reload())` | UI layer | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_devtools` | `shell/browser_embed.rs::browser_embed_devtools` | Open the panel's devtools (debug builds or the `devtools` feature only) | `Webview::open_devtools` (cfg-gated) | UI layer | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_clear_data` | `shell/browser_embed.rs::browser_embed_clear_data` | Clear the panel's cookies, cache and storage | `Webview::clear_all_browsing_data` | UI layer | workspace/views/browser-view.tsx | rewrite |
| `browser_embed_close` | `shell/browser_embed.rs::browser_embed_close` | Disarm Select and close the panel | `panel_closing`, `Webview::close` | UI layer | workspace/views/browser-view.tsx | rewrite |
| `browser_url_app_ports` | `shell/browser_embed.rs::browser_url_app_ports` (sync) | The app's own loopback ports, which the URL policy refuses | `fleetify_backend::services::browser_url::app_ports` | drop. It feeds the renderer's TypeScript copy of the policy (lib/browser-url.ts); native code calls `browser_url::check_open` in-process. | workspace/views/browser-view.tsx | drop |

#### 2.2.6 fs/dialog (4)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `fs_get_project_root` | `ipc/fs.rs::fs_get_project_root` | The process's current directory (Electron-era `PROJECT_ROOT`) | `std::env::current_dir` | drop. A GUI app's cwd is arbitrary (`/` when started from Finder). The viewmodel should default to `defaultFolder` or home. | agent/new-agent-dialog.tsx, workflows/WorkflowsPage.tsx, git/branch-strip.tsx | drop |
| `fs_scaffold_plugin` | `ipc/fs.rs::fs_scaffold_plugin` | Create `<parent>/<slug>/` and write the plugin's scaffold files; kebab-case slug, path traversal refused | `scaffold_plugin_impl` | `fleetify-desktop::plugins::scaffold` (pure filesystem code; a backend plugin route would also do) | marketplace/publish/PublishView.tsx | move |
| `dialog_open_folder` | `ipc/system.rs::dialog_open_folder` | Native folder picker; answers a path or `null` | `tauri_plugin_dialog` `pick_folder` | UI layer (NSOpenPanel / GPUI `prompt_for_paths`) | agent/new-agent-dialog.tsx, chat/session-toolbar.tsx, chat/chat-view.tsx, chat/spawn-form-card.tsx, library/hook-form.tsx, library/rule-form.tsx, settings/general/startup-card.tsx, studio/StudioComposer.tsx, workflows/WorkflowsPage.tsx, marketplace/publish/PublishView.tsx | rewrite |
| `dialog_open_file` | `ipc/system.rs::dialog_open_file` | Native file picker with default dir, extension filter and title; answers a path or `null` | `tauri_plugin_dialog` `pick_file` | UI layer | chat/session-toolbar.tsx | rewrite |

#### 2.2.7 git (28)

All handlers are thin wrappers in `ipc/git.rs`. The logic lives in `shell::git` (`repo.rs`, `rounds.rs`, `tools.rs`, `pr_create*.rs`, `pr_status.rs`), `shell::git_host` (gh-vs-REST routing), `shell::github_pr` (REST) and `shell::head_watcher`. None of it uses Tauri types, except the head watcher's event.

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `git_get_context` | `ipc/git.rs::git_get_context` | Branch, detected base, +/- against the base, base-behind count, origin https URL | `shell::git::get_context` | `fleetify-desktop::git::get_context` | agent/new-agent-dialog.tsx, git/branch-strip.tsx, hooks/use-keyboard-shortcuts.ts | move |
| `git_working_diff` | `ipc/git.rs::git_working_diff` | Branch plus uncommitted +/- (a cheap poll) | `git::working_diff` | `fleetify-desktop::git::working_diff` | hooks/use-session-git-context.ts (→ fleet/card-controls.tsx, fleet/fleet-tools.tsx, layout/session-hover-preview.tsx, layout/session-preview-card.tsx) | move |
| `git_has_gh_cli` | `ipc/git.rs::git_has_gh_cli` | gh CLI version, authed and login probe, cached; `refresh` skips the cache | `integrations_cache::{get,set}_gh_cli`, `git::has_gh_cli` | `fleetify-desktop::git::has_gh_cli` (+ the integrations cache) | lib/git-api.ts → git/pr-dialog.tsx, git/branch-strip.tsx; hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | move |
| `git_has_git` | `ipc/git.rs::git_has_git` | Whether git is installed (version, path) | `git::has_git` | `fleetify-desktop::git::has_git` | agent/new-agent-dialog.tsx, chat/session-toolbar.tsx | move |
| `git_list_branches` | `ipc/git.rs::git_list_branches` | Current, local and remote branches | `git::list_branches` | `fleetify-desktop::git::list_branches` | git/branch-picker-menu.tsx, chat/session-toolbar.tsx | move |
| `git_set_base_branch` | `ipc/git.rs::git_set_base_branch` | Pin a branch as the clone's base (`git config fleetify.baseBranch`), carving it if it doesn't exist | `git::set_base_branch` | `fleetify-desktop::git::set_base_branch` | git/branch-picker-menu.tsx (direct; the `lib/git-api.ts` wrapper is unused) | move |
| `git_checkout` | `ipc/git.rs::git_checkout` | Switch branch, optionally forced | `git::checkout` | `fleetify-desktop::git::checkout` | git/branch-picker-menu.tsx, chat/session-toolbar.tsx | move |
| `git_commit` | `ipc/git.rs::git_commit` | `git add .` plus a commit with the repo's hooks (the user's Commit & push) | `git::commit` | `fleetify-desktop::git::commit` | lib/git-api.ts → hooks/use-keyboard-shortcuts.ts, fleet/card-controls.tsx | move |
| `git_snapshot` | `ipc/git.rs::git_snapshot` | Named stash of a session's worktree before the session is deleted | `git::snapshot` (refuses a main checkout or a terminal-linked folder) | `fleetify-desktop::git::snapshot` | lib/git-api.ts → layout/sidebar.tsx | move |
| `git_push` | `ipc/git.rs::git_push` | The push of Commit & push, with the user's hooks and credentials | `git::push` | `fleetify-desktop::git::push` | lib/git-api.ts → hooks/use-keyboard-shortcuts.ts, fleet/card-controls.tsx | move |
| `git_ensure_repo` | `ipc/git.rs::git_ensure_repo` | `git init` when needed; set a local user.name/email when missing | `git::ensure_repo` (`fleetify_backend::services::worktree::ensure_git_repo`) | `fleetify-desktop::git::ensure_repo` | chat/session-toolbar.tsx | move |
| `git_pull_latest` | `ipc/git.rs::git_pull_latest` | Fetch origin/<base> and fast-forward | `git::pull_latest` | `fleetify-desktop::git::pull_latest` | lib/git-api.ts → hooks/use-keyboard-shortcuts.ts | move |
| `git_diff_summary` | `ipc/git.rs::git_diff_summary` | Files, log and stat against origin/<base> (seeds the PR body) | `git::diff_summary` | `fleetify-desktop::git::diff_summary` | lib/git-api.ts → git/branch-strip.tsx | move |
| `git_open_pr` | `ipc/git.rs::git_open_pr` | Open the PR page, or /pulls, in the browser | `git::open_pr` (`gh pr view`, `open_external::open_url`) | `fleetify-desktop::git::open_pr` | lib/git-api.ts → hooks/use-keyboard-shortcuts.ts, git/pr-dialog.tsx, git/branch-strip.tsx | move |
| `git_create_pr` | `ipc/git.rs::git_create_pr` | Create a PR through gh, else through the OAuth link (`method` forces one). It inits, branches, auto-commits with an AI message, adds origin (creating a GitHub repo if missing), pushes, and writes an AI summary when the body is empty. Honours the Attribution setting. | `config::git_attribution_from(load_config_from(app_data_dir))`, `git::create_pr` (`create_pr_via_gh` / `github_pr::create_pr_via_link`, `git_ai`) | `fleetify-desktop::git::create_pr` (the attribution flag is passed in from config) | lib/git-api.ts → git/branch-strip.tsx, git/pr-dialog.tsx, git/recovery-dialog.tsx | move |
| `git_get_pr_status` | `ipc/git.rs::git_get_pr_status` | PR state plus checks, through gh or REST depending on the auth method | `git_host::host_get_pr_status` (`git::get_pr_status` / `github_pr::get_pr_status_rest`) | `fleetify-desktop::git_host::get_pr_status` | lib/git-api.ts (`prStatus`) → git/branch-strip.tsx, hooks/use-pr-status.ts, hooks/use-keyboard-shortcuts.ts | move |
| `git_list_prs` | `ipc/git.rs::git_list_prs` | The repo's open PRs | `git_host::host_list_prs` | `fleetify-desktop::git_host::list_prs` | lib/git-api.ts (`prList`) → stores/pr-store.ts; git/branch-picker-menu.tsx (direct) | move |
| `git_merge_pr` | `ipc/git.rs::git_merge_pr` | Merge a PR (merge, squash or rebase) | `git_host::host_merge_pr` | `fleetify-desktop::git_host::merge_pr` | lib/git-api.ts → git/branch-strip.tsx, hooks/use-keyboard-shortcuts.ts | move |
| `git_rerun_check_job` | `ipc/git.rs::git_rerun_check_job` | Re-run one Actions job | `git_host::host_rerun_check_job` | `fleetify-desktop::git_host::rerun_check_job` | lib/git-api.ts (`rerunCheck`) → git/branch-strip.tsx | move |
| `git_rerun_failed_checks` | `ipc/git.rs::git_rerun_failed_checks` | Re-run the failed jobs of the given workflow runs | `git_host::host_rerun_failed_checks` | `fleetify-desktop::git_host::rerun_failed_checks` | lib/git-api.ts → git/branch-strip.tsx | move |
| `git_delete_remote_branch` | `ipc/git.rs::git_delete_remote_branch` | Delete a remote branch (idempotent) | `git_host::host_delete_remote_branch` | `fleetify-desktop::git_host::delete_remote_branch` | lib/git-api.ts → git/branch-strip.tsx | move |
| `git_pr_ready` | `ipc/git.rs::git_pr_ready` | Mark a draft PR ready for review | `git_host::host_pr_ready` | `fleetify-desktop::git_host::pr_ready` | lib/git-api.ts (`markPRReady`) → git/branch-strip.tsx | move |
| `git_sync_main` | `ipc/git.rs::git_sync_main` | Refresh the local base without leaving the current branch: fetch, check out the base, fast-forward, switch back | `git::sync_main` | `fleetify-desktop::git::sync_main` | lib/git-api.ts → git/branch-strip.tsx | move |
| `git_fetch_base` | `ipc/git.rs::git_fetch_base` | Fetch origin/<base> only (for the base-behind indicator) | `git::fetch_base` | `fleetify-desktop::git::fetch_base` | git/branch-strip.tsx | move |
| `git_carve_next_round` | `ipc/git.rs::git_carve_next_round` | Recreate the session branch on a freshly fetched origin/<base> | `git::carve_next_round` | `fleetify-desktop::git::carve_next_round` | lib/git-api.ts → git/branch-strip.tsx; git/branch-picker-menu.tsx (direct) | move |
| `git_preflight_check` | `ipc/git.rs::git_preflight_check` | Detect what would block Create PR: nested repos, a rebase in progress, detached HEAD, tracked build output | `git::preflight_check` | `fleetify-desktop::git::preflight_check` | lib/git-api.ts → git/branch-strip.tsx | move |
| `git_watch_head` | `ipc/git.rs::git_watch_head` | Watch `<gitdir>/HEAD` and emit `git:head-changed {folder,key}` on each change | `shell::head_watcher::watch` (notify-debouncer-mini, 200 ms) | `fleetify-desktop::git::head_watcher::watch` (a callback or stream instead of the event) | git/branch-strip.tsx | move |
| `git_unwatch_head` | `ipc/git.rs::git_unwatch_head` | Stop a HEAD watcher | `head_watcher::unwatch` | `fleetify-desktop::git::head_watcher::unwatch` | git/branch-strip.tsx | move |

#### 2.2.8 git_ai (6)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `git_generate_commit_message` | `ipc/git_ai.rs::git_generate_commit_message` | One-line commit message for the pending changes, from a one-shot run of the session's agent CLI | `shell::git_ai::generate_commit_message` (`claude --print` / `codex exec` in the helper cwd, diff on stdin; `fleetify_backend::services::{codex_toml, cli_sessions::spawned}`) | `fleetify-desktop::git_ai::commit_message` | lib/git-api.ts → fleet/card-controls.tsx | move |
| `git_generate_pr_summary` | `ipc/git_ai.rs::git_generate_pr_summary` | PR title and body from the diff against the base | `git_ai::generate_pr_summary` | `fleetify-desktop::git_ai::pr_summary` | lib/git-api.ts → git/pr-dialog.tsx, git/branch-strip.tsx | move |
| `git_review_diff` | `ipc/git_ai.rs::git_review_diff` | A markdown review of the diff | `git_ai::review_diff` | `fleetify-desktop::git_ai::review` | lib/git-api.ts → git/review-dialog.tsx | move |
| `git_diagnose_failure` | `ipc/git_ai.rs::git_diagnose_failure` | Diagnose a failed git/gh command and pick a recovery from a whitelist | `git_ai::diagnose_failure` | `fleetify-desktop::git_ai::diagnose` | lib/git-api.ts → git/recovery-dialog.tsx | move |
| `git_apply_recovery` | `ipc/git_ai.rs::git_apply_recovery` | Run a vetted recovery: pull-rebase, force-with-lease, set-upstream or a vetted custom command | `git_ai::{recovery_context, plan_recovery}`, `git::{run_network, run_as, run}` | `fleetify-desktop::git_ai::recovery::apply` | lib/git-api.ts → git/recovery-dialog.tsx | move |
| `git_apply_preflight_fix` | `ipc/git_ai.rs::git_apply_preflight_fix` | Apply a preflight fix: nest-ignore (`.gitignore` plus `git rm --cached`) or abort-rebase | `std::fs`, `git::run` / `run_as` | `fleetify-desktop::git::preflight::apply_fix` | lib/git-api.ts → git/preflight-dialog.tsx | move |

#### 2.2.9 github (12)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `shell_check_github_auth` | `ipc/github.rs::shell_check_github_auth` | Whether the `gh` CLI is signed in; answers `{ok, login}` | `git::run("gh", ["auth","status"])`, `gh api user --jq .login`. Uses bare `gh` from PATH, not `git::resolve_gh()`. | `fleetify-desktop::github::gh_status` (overlaps `git_has_gh_cli`, which already returns authed + login) | onboarding/onboarding-chat.tsx (it reads `res.username`, which the command never sends; see §2.5.5) | move |
| `gh_auth_login_launch` | `ipc/github.rs::gh_auth_login_launch` | Open a terminal window running `gh auth login --web` | spawns `cmd /c start …`, an `osascript` Terminal script, or `x-terminal-emulator` / `xterm` | drop (no caller; `gh_auth_login_capture` replaced it) | — | drop |
| `gh_auth_login_capture` | `ipc/github.rs::gh_auth_login_capture` | Run `gh auth login --web` in a hidden PTY, surface the device code and URL, auto-press Enter, resolve the login | `portable_pty`, `git::resolve_gh`, `pty::apply_child_env_defaults`, `strip_ansi` / `parse_device_code` / `parse_verification_url`, `gh api user`, `integrations_cache::invalidate_*`. Emits `gh-auth-event`. | `fleetify-desktop::github::gh_login::start` (progress through a callback) | hooks/use-github-identity.ts (→ settings/integrations/github-integration-tile.tsx), onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | move |
| `gh_auth_login_cancel` | `ipc/github.rs::gh_auth_login_cancel` | Kill the running `gh auth login` child | `GH_AUTH_CHILD` slot, `kill()` | `fleetify-desktop::github::gh_login::cancel` | hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | move |
| `github_get_link` | `ipc/github.rs::github_get_link` | The Fleetify-cloud GitHub link with its tokens stripped, or `null` | `github_link::get_link` (keychain `Fleetify-GitHub` / OIDC `sub`), `public_link` | `fleetify-desktop::github::link::get` | lib/github-link-api.ts → hooks/use-github-identity.ts, git/branch-strip.tsx, git/pr-dialog.tsx | move |
| `github_begin_oauth` | `ipc/github.rs::github_begin_oauth` | Link GitHub through the Fleetify cloud (`mode` connect or install) and wait for it to finish | `github_link::begin_oauth` (cloud `/api/integrations/github/link/begin` + poll, opens the browser, device-id file in the app data dir; emits `github-link-changed` / `github-link-browser-fallback`), `push_clone_token`, `integrations_cache::invalidate_auth_method` | `fleetify-desktop::github::link::begin_oauth` (the clone-token push goes through `fleetify-host`) | lib/github-link-api.ts (`beginOAuth`, `addInstallation`) → hooks/use-github-identity.ts, git/branch-strip.tsx, git/pr-dialog.tsx; onboarding/onboarding-chat.tsx (direct) | move |
| `github_cancel_oauth` | `ipc/github.rs::github_cancel_oauth` | Abort the link attempt in flight; its promise resolves `ABORTED` | `github_link::cancel_oauth` | `fleetify-desktop::github::link::cancel` | lib/github-link-api.ts → hooks/use-github-identity.ts; onboarding/onboarding-chat.tsx (direct) | move |
| `github_refresh_link` | `ipc/github.rs::github_refresh_link` | Refresh the link's GitHub token | `github_link::refresh_link` (cloud `/link/refresh`), `push_clone_token`, invalidate the cache | drop. Nothing calls it; `refresh_link` stays inside `fleetify-desktop::github::link`, where `oauth_list_repos` uses it. | — | drop |
| `github_disconnect` | `ipc/github.rs::github_disconnect` | Remove the link from the keychain and clear the backend clone token | `github_link::disconnect`, `push_clone_token`, invalidate the cache | `fleetify-desktop::github::link::disconnect` | lib/github-link-api.ts → hooks/use-github-identity.ts, git/pr-dialog.tsx | move |
| `github_open_installation` | `ipc/github.rs::github_open_installation` | Open the GitHub App's installation page | `github_link::open_installation` (`open_external::open_url`) | `fleetify-desktop::github::link::open_installation` | lib/github-link-api.ts → git/pr-dialog.tsx | move |
| `github_list_repos` | `ipc/github.rs::github_list_repos` | The user's repos: `gh api user/repos` first, OAuth REST as fallback, else `NOT_CONNECTED` | `github_link::list_repos` (`git::gh_repo_list`, `oauth_list_repos`) | `fleetify-desktop::github::list_repos`. The gh half duplicates backend `GET /api/git/repos`; the whole thing could go through `fleetify-client`. | lib/api/repos.ts (`listReposResolved`) → chat/git-source-tab.tsx | move |
| `github_list_installations` | `ipc/github.rs::github_list_installations` | Installed accounts and orgs, synced from the cloud; falls back to the cached link | `github_link::list_installations` (cloud `/link/installations?sync=1`) | `fleetify-desktop::github::link::list_installations` | lib/github-link-api.ts → hooks/use-github-identity.ts | move |

#### 2.2.10 pty (5)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `pty_spawn` | `ipc/pty.rs::pty_spawn` | Start an interactive shell (allowed shells only) in a PTY at cols×rows; answers `{ok,id}` | `shell::pty::spawn` → `spawn_argv` (portable-pty; the reader thread emits `pty:data:<id>`, the exit watcher emits `pty:exit:<id>`) | `fleetify-desktop::pty::spawn` (output and exit through a callback or channel) | workspace/xterm-shell.tsx | move |
| `pty_write` | `ipc/pty.rs::pty_write` | Write input to a PTY, or to a piped login's stdin | `pty::write` | `fleetify-desktop::pty::write` | workspace/xterm-shell.tsx | move |
| `pty_resize` | `ipc/pty.rs::pty_resize` | Resize a PTY | `pty::resize` | `fleetify-desktop::pty::resize` | workspace/xterm-shell.tsx | move |
| `pty_kill` | `ipc/pty.rs::pty_kill` | Kill a PTY or piped child | `pty::kill` | `fleetify-desktop::pty::kill` | workspace/xterm-shell.tsx, stores/cli-login-store.ts | move |
| `pty_buffer` | `ipc/pty.rs::pty_buffer` | All output so far (a 256 KiB tail). After the child exits on its own, its last output and exit code stay readable for 120 s. | `pty::snapshot` | `fleetify-desktop::pty::snapshot`. The early-output half works around the webview's async `listen()` race; sign-in flows still need the after-exit record. | stores/cli-login-store.ts | move |

#### 2.2.11 voice (9)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `voice_list_devices` | `ipc/voice.rs::voice_list_devices` (sync) | Input devices (id, name, is_default) | `voice::capture::list_devices` (cpal) | `fleetify-desktop::voice::capture::list_devices` | lib/voice-api.ts → chat/chat-input.tsx | move |
| `voice_start_recording` | `ipc/voice.rs::voice_start_recording` | Start native mic capture on a device | `voice::capture::start`, stored in `tauri::State<VoiceCaptureState>` | `fleetify-desktop::voice::Recorder::start` (the service owns the recording instead of Tauri state) | lib/voice-api.ts → hooks/use-voice-dictation.ts | move |
| `voice_stop_recording` | `ipc/voice.rs::voice_stop_recording` | Stop, encode a WAV and transcribe it with engine auto, local, broker or byok | `capture::stop_and_encode`, `voice::transcribe_bytes` (broker `<issuer>/api/integrations/voice/transcribe`, BYOK Groq/OpenAI, local whisper) | `fleetify-desktop::voice::Recorder::stop_and_transcribe` | lib/voice-api.ts → hooks/use-voice-dictation.ts | move |
| `voice_transcribe` | `ipc/voice.rs::voice_transcribe` | Legacy: transcribe a base64 WAV sent over IPC | `voice::transcribe` | drop (no caller; left over from webview `getUserMedia` capture) | — (only the lib/voice-api.ts wrapper exists) | drop |
| `voice_set_byok_key` | `ipc/voice.rs::voice_set_byok_key` (sync) | Save or clear a BYOK key (keychain `Fleetify-Voice`) | `voice::set_byok_key` | `fleetify-desktop::voice::set_byok_key` | lib/voice-api.ts → settings/voice/voice-section.tsx | move |
| `voice_has_byok_key` | `ipc/voice.rs::voice_has_byok_key` (sync) | Whether a BYOK key is saved | `voice::has_byok_key` | `fleetify-desktop::voice::has_byok_key` | lib/voice-api.ts → settings/voice/voice-section.tsx | move |
| `voice_list_models` | `ipc/voice.rs::voice_list_models` | Local Whisper models and their download state (`supported:false` without `local-whisper`) | `voice::list_models` → `models::list` (on `spawn_blocking`; hashes the files) | `fleetify-desktop::voice::models::list` | lib/voice-api.ts → hooks/use-voice-dictation.ts, settings/voice/voice-section.tsx | move |
| `voice_download_model` | `ipc/voice.rs::voice_download_model` | Download a pinned Whisper model, with progress events | `voice::download_model` → `models::download` (emits `voice-model-progress`; `tauri::State<DownloadCancelState>`) | `fleetify-desktop::voice::models::download` (a progress callback and cancel token) | lib/voice-api.ts → settings/voice/voice-section.tsx | move |
| `voice_cancel_download` | `ipc/voice.rs::voice_cancel_download` (sync) | Cancel the download in progress | `voice::cancel_download` (the `DownloadCancelState` flag) | `fleetify-desktop::voice::models::cancel` | lib/voice-api.ts → settings/voice/voice-section.tsx | move |

#### 2.2.12 installers (3)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `shell_install_provider` | `ipc/installers.rs::shell_install_provider` | Install an agent CLI by tool key: `npm install --global`, `pip install --user` (antigravity-sdk), or the vendor's install script (PowerShell `irm … iex`, or a `curl … bash` pipe; only the table-driven scripts run with pipefail) | `fleetify_core::process::tokio_command` with `NPM_PROVIDER_PKG`, `NPM_IGNORE_SCRIPTS`, `SCRIPT_PROVIDER_INSTALLERS` and per-tool branches | `fleetify-desktop::installers::install_agent` | onboarding/onboarding-chat.tsx, settings/agents-section.tsx | move |
| `shell_check_python_runtime` | `ipc/installers.rs::shell_check_python_runtime` | Whether Python is installed, with its version and path | `fleetify_backend::services::python_runtime::locate_python`, `python --version` (3 s timeout) | `fleetify-desktop::installers::python_runtime` | lib/api/scan.ts → onboarding/onboarding-chat.tsx, settings/agents/agent-card.tsx | move |
| `shell_install_ollama` | `ipc/installers.rs::shell_install_ollama` | Run Ollama's official installer; on failure, open ollama.com/download | `install.ps1` / `install.sh`, `open_external::open_url` | `fleetify-desktop::installers::install_ollama` (its result contract needs fixing; see §2.5.5) | hooks/use-provider-health.ts (→ settings/models-section.tsx), onboarding/onboarding-chat.tsx | move |

#### 2.2.13 providers (16)

Commands that change keys or what the backend dispatches with end in `providers_setup::reload_backend`: it reads config plus keychain and POSTs `{provider_id: key}` to the in-process backend at `/api/internal/providers/reload`, with the shell secret in `X-Fleet-Internal`. `providers_set_default` and `providers_set_enabled_models` don't reload. Keychain access goes through `shell::providers_link`.

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `providers_list_catalog` | `ipc/providers.rs::providers_list_catalog` | Every catalog provider as a tile: spec, connected, has_key, enabled_models, is_default, capabilities | `fleetify_backend::providers::CATALOG`, `config::providers_from`, `providers_link::has_secret`, `providers::capabilities::tile_capabilities` | `fleetify-desktop::providers::catalog_tiles` (overlaps backend `GET /api/providers/catalog`) | lib/providers-api.ts → hooks/use-providers-config.ts, stores/app-store.ts, layout/app-shell.tsx, chat/chat-view.tsx, onboarding/onboarding-chat.tsx | move |
| `providers_set_key` | `ipc/providers.rs::providers_set_key` | Save a provider API key for the signed-in user, mark the provider connected, reload the backend's keys | `providers_link::store_secret`, `config::update_config`, `reload_backend`, `telemetry::emitters::emit_provider_connected` | `fleetify-desktop::providers::set_key`, then the key reload in `fleetify-host` | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/provider-card.tsx, settings/models/cloudflare-config-card.tsx), settings/agents/agent-card.tsx, settings/models/ollama-config-card.tsx, chat/cli-login-card.tsx, onboarding/onboarding-chat.tsx | move |
| `providers_get_key_preview` | `ipc/providers.rs::providers_get_key_preview` | Masked preview of the saved key (`sk-•••1234`) | `providers_link::read_secret`, `routers::mask_secret` | `fleetify-desktop::providers::key_preview` | lib/providers-api.ts → settings/models/provider-card.tsx, settings/models/ollama-config-card.tsx, onboarding/onboarding-chat.tsx | move |
| `providers_delete_key` | `ipc/providers.rs::providers_delete_key` | Delete the key, mark the provider disconnected, reload | `providers_link::delete_secret`, `config::update_config`, `reload_backend`, `emit_provider_disconnected` | `fleetify-desktop::providers::delete_key` + the host reload | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/provider-card.tsx, settings/models/cloudflare-config-card.tsx) | move |
| `providers_set_enabled` | `ipc/providers.rs::providers_set_enabled` | Show or hide a provider in Fleet (a config override), reload, send telemetry | `config::update_config`, `reload_backend`, the telemetry emitters | `fleetify-desktop::providers::set_enabled` + the host reload | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/provider-card.tsx, settings/models/cloudflare-config-card.tsx, settings/agents/agent-card.tsx) | move |
| `providers_set_default` | `ipc/providers.rs::providers_set_default` | Set `defaultProvider`, plus `defaultModel`, in config | `config::update_config` | `fleetify-desktop::providers::set_default` | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/provider-card.tsx, settings/agents/agent-card.tsx), onboarding/onboarding-chat.tsx | move |
| `providers_set_connected_bulk` | `ipc/providers.rs::providers_set_connected_bulk` | Onboarding: write the connected map, and the agent shortlist, in one save and one reload | `config::update_config`, `reload_backend` | `fleetify-desktop::providers::set_connected_bulk` + the host reload | lib/providers-api.ts → onboarding/onboarding-chat.tsx | move |
| `providers_test_connection` | `ipc/providers.rs::providers_test_connection` | Probe `<base>/models` (Cloudflare token verify; `/api/tags` for ollama-cloud) with a draft key, or the saved key when the draft is empty; answers latency and model count | `fleetify_core::tls::http_client_builder`, `providers_link::read_secret`, `providers_health::is_key_rejection_body`, `emit_provider_test_connection` | `fleetify-desktop::providers::test_connection`, or better folded into the backend's `services::providers_health` and reached through `fleetify-client` | lib/providers-api.ts → hooks/use-providers-config.ts, hooks/use-provider-health.ts, settings/models/provider-card.tsx, onboarding/onboarding-chat.tsx | move |
| `providers_set_enabled_models` | `ipc/providers.rs::providers_set_enabled_models` | Save a provider's list of enabled models | `config::update_config` | `fleetify-desktop::providers::set_enabled_models` | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/model-picker-checklist.tsx, settings/models/ollama-config-card.tsx) | move |
| `providers_set_cloudflare_account_id` | `ipc/providers.rs::providers_set_cloudflare_account_id` | Save the Workers AI account id, reload | `config::update_config`, `reload_backend` | `fleetify-desktop::providers::set_cloudflare_account_id` + the host reload | lib/providers-api.ts → hooks/use-providers-config.ts (→ settings/models/cloudflare-config-card.tsx), onboarding/onboarding-chat.tsx | move |
| `providers_set_account_key` | `ipc/providers.rs::providers_set_account_key` | Save a key for a named account of an HTTP provider, reload | `providers_link::store_secret(id, account_id)`, `reload_backend` | `fleetify-desktop::providers::accounts::set_key` + the host reload | lib/providers-api.ts → settings/shared/accounts-manager.tsx | move |
| `providers_get_account_key_preview` | `ipc/providers.rs::providers_get_account_key_preview` | Masked preview of an account's key | `providers_link::read_secret`, `mask_secret` | drop (no caller) | — | drop |
| `providers_delete_account_key` | `ipc/providers.rs::providers_delete_account_key` | Delete an account's key (after REST `DELETE /accounts` removed the row), reload | `providers_link::delete_secret`, `reload_backend` | `fleetify-desktop::providers::accounts::delete_key` + the host reload | lib/providers-api.ts → settings/shared/accounts-manager.tsx | move |
| `agent_login_default` | `ipc/providers.rs::agent_login_default` | Start a CLI agent's own sign-in out of sight, for an account (a PTY for agy, piped otherwise); answers `pty_id` | `providers::find_agent`, `cli_auth::{login_spec, resolve_bin}`, `services::accounts::login_target`, `pty::spawn_argv` / `spawn_piped`. For the System account, `app.once("pty:exit:<id>")` → `cli_auth::note_signed_in`. | `fleetify-desktop::providers::agent_login::start` (the exit hook becomes a direct callback) | lib/providers-api.ts → stores/cli-login-store.ts | move |
| `agent_login_submit` | `ipc/providers.rs::agent_login_submit` | Send a pasted code to the running sign-in | `pty::submit_line` | `fleetify-desktop::providers::agent_login::submit` | lib/providers-api.ts → stores/cli-login-store.ts | move |
| `agent_add_provider_key` | `ipc/providers.rs::agent_add_provider_key` | Run `hermes auth add <provider> --api-key …` for an account (60 s timeout) | `cli_auth::hermes_key_argv`, `services::accounts::login_target`, `tokio_command`, `cli_auth::note_signed_in` | `fleetify-desktop::providers::agent_login::add_provider_key` | lib/providers-api.ts → cli-login/provider-key-form.tsx | move |

#### 2.2.14 ollama (7)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `providers_ollama_probe` | `ipc/ollama.rs::providers_ollama_probe` | GET `<base>/api/tags`: is it running, and which models. The saved key goes only to the configured origin. | `resolve_ollama_target` (config, then `$OLLAMA_HOST`, then loopback), `ollama_key`, `fleetify_core::tls::client_builder_for` | `fleetify-desktop::ollama::probe` | lib/providers-api.ts → settings/models/ollama-config-card.tsx, onboarding/onboarding-chat.tsx | move |
| `providers_ollama_ps` | `ipc/ollama.rs::providers_ollama_ps` | GET `<base>/api/ps`: the models loaded in memory | same helpers, `ollama_ps_models` | `fleetify-desktop::ollama::ps` | lib/providers-api.ts → settings/models/ollama-config-card.tsx | move |
| `providers_ollama_pull` | `ipc/ollama.rs::providers_ollama_pull` | POST `/api/pull` and stream its NDJSON progress as `ollama-pull-progress` | `OllamaPullProgress`, `drain_ndjson`, `OLLAMA_PULL_CANCELS`, `app.emit` | `fleetify-desktop::ollama::pull` (a progress callback and cancel token) | lib/providers-api.ts → settings/models/ollama-model-browser.tsx | move |
| `providers_ollama_pull_cancel` | `ipc/ollama.rs::providers_ollama_pull_cancel` | Cancel a pull in flight | the `OLLAMA_PULL_CANCELS` flag | `fleetify-desktop::ollama::cancel_pull` | lib/providers-api.ts → settings/models/ollama-model-browser.tsx | move |
| `providers_ollama_delete` | `ipc/ollama.rs::providers_ollama_delete` | DELETE `/api/delete` for a model | reqwest with the same target and key rules | `fleetify-desktop::ollama::delete` | lib/providers-api.ts → settings/models/ollama-model-browser.tsx | move |
| `providers_set_ollama_base_url` | `ipc/ollama.rs::providers_set_ollama_base_url` | Save `providers.ollama_base_url`, reload | `config::update_config`, `providers_setup::reload_backend` | `fleetify-desktop::providers::set_ollama_base_url` + the host reload | lib/providers-api.ts → onboarding/onboarding-chat.tsx (hooks/use-providers-config.ts also exposes it, but nothing uses that) | move |
| `providers_set_ollama_cloud_base_url` | `ipc/ollama.rs::providers_set_ollama_cloud_base_url` | Save `providers.ollama_cloud_base_url`, reload | `config::update_config`, `reload_backend` | drop. Nothing calls it, though backend dispatch and `providers_test_connection` still read the key. | — | drop |

#### 2.2.15 routers (7)

Mutations end in `routing_setup::reload_backend`: config plus keychain → POST `/api/internal/routing/reload` with the shell secret. Keys go through `shell::routers_link`.

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `routers_list_routers` | `ipc/routers.rs::routers_list_routers` | Router tiles from a hard-coded catalog of 10, with connected and active state, plus the master toggle | the static list, `config::routing_from` | `fleetify-desktop::routers::list`. Better: the backend orchestrator's registries through `fleetify-client` (the code's own `TODO(v1.1)`). | lib/routers-api.ts → hooks/use-router-config.ts (→ settings/routers-section.tsx, settings/routers/master-toggle.tsx, settings/routers/routing-chip.tsx, settings/routers/routers-status-bar.tsx, agent/new-agent-dialog.tsx) | move |
| `routers_connect` | `ipc/routers.rs::routers_connect` | Save a router key in the keychain plus its metadata, reload routing | `routers_link::store_secret`, `config::update_config`, `routing_setup::reload_backend` | `fleetify-desktop::routers::connect`, then the routing reload in `fleetify-host` | lib/routers-api.ts → settings/routers/router-card.tsx | move |
| `routers_disconnect` | `ipc/routers.rs::routers_disconnect` | Delete the key, remove the router from config, reset active roles, reload | `routers_link::delete_secret`, `config::update_config`, `reload_backend` | `fleetify-desktop::routers::disconnect` + the host reload | lib/routers-api.ts → settings/routers/router-card.tsx | move |
| `routers_set_active` | `ipc/routers.rs::routers_set_active` | Set the active decision router or proxy gateway, reload | `config::update_config`, `reload_backend` | `fleetify-desktop::routers::set_active` + the host reload | lib/routers-api.ts → hooks/use-router-config.ts, settings/routers-section.tsx, settings/routers/role-switch.tsx | move |
| `routers_set_master_toggle` | `ipc/routers.rs::routers_set_master_toggle` | Turn routing on or off, reload | `config::update_config`, `reload_backend` | `fleetify-desktop::routers::set_enabled` + the host reload | lib/routers-api.ts → hooks/use-router-config.ts (→ settings/routers/master-toggle.tsx) | move |
| `routers_test_router` | `ipc/routers.rs::routers_test_router` | Check that a key is stored, then have the backend health-check the router with it | `routers_link::read_secret`, `routing_setup::test_on_backend` (POST `/api/internal/routing/test`) | `fleetify-desktop::routers::test` (the backend call goes in-process through `fleetify-host`) | lib/routers-api.ts → settings/routers/router-card.tsx | move |
| `routers_get_key_preview` | `ipc/routers.rs::routers_get_key_preview` | Masked preview of a router's key | `routers_link::read_secret`, `mask_secret` | `fleetify-desktop::routers::key_preview` | lib/routers-api.ts → settings/routers/router-card.tsx | move |

#### 2.2.16 account (6)

These call the Fleetify cloud (`<issuer>/api/devices…`, with the OIDC bearer), not the local backend.

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `account_devices_list` | `ipc/account.rs::account_devices_list` | The account's devices and browser sessions, plus this install's device id | `account_devices::list` (GET `/api/devices`, `telemetry::get_or_create`) | `fleetify-desktop::account::devices::list` | lib/account-devices-api.ts → layout/other-devices-section.tsx, settings/account/devices-card.tsx | move |
| `account_device_rename` | `ipc/account.rs::account_device_rename` | Rename a device | `account_devices::rename` (PATCH `/api/devices/{id}`) | `fleetify-desktop::account::devices::rename` | lib/account-devices-api.ts → settings/account/devices-card.tsx | move |
| `account_device_hide` | `ipc/account.rs::account_device_hide` | Hide a signed-out device | `account_devices::hide` (DELETE `/api/devices/{id}`) | `fleetify-desktop::account::devices::hide` | lib/account-devices-api.ts → settings/account/devices-card.tsx | move |
| `account_device_sign_out` | `ipc/account.rs::account_device_sign_out` | Sign a device out | `account_devices::sign_out_device` (POST `/api/devices/{id}/sign-out`) | `fleetify-desktop::account::devices::sign_out_device` | lib/account-devices-api.ts → settings/account/devices-card.tsx | move |
| `account_session_sign_out` | `ipc/account.rs::account_session_sign_out` | Sign a browser session out | `account_devices::sign_out_browser` (POST `/api/devices/sessions/{id}/sign-out`) | `fleetify-desktop::account::devices::sign_out_session` | lib/account-devices-api.ts → settings/account/devices-card.tsx | move |
| `account_sign_out_all` | `ipc/account.rs::account_sign_out_all` | Sign out everywhere, this app included | `account_devices::sign_out_all` (POST `/api/devices/sign-out-all`, then `auth::sign_out_and_forget`) | `fleetify-desktop::account::devices::sign_out_all` | lib/account-devices-api.ts → settings/account/devices-card.tsx | move |

#### 2.2.17 diagnostics (4)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `app_log` | `ipc/diagnostics.rs::app_log` (sync) | Write one renderer log event into the app's tracing log | `logging::write_renderer_event` (redaction) | drop (native code logs through `tracing` directly) | lib/log.ts → main.tsx (`installGlobalErrorCapture`), app-error-boundary.tsx, services/ws/send.ts | drop |
| `logs_export` | `ipc/diagnostics.rs::logs_export` | Show a Save dialog (default ~/Downloads), then zip `system-info.json` and `fleetify.log.*` | `tauri_plugin_dialog` `save_file`, `write_diagnostics_zip`, `build_system_info` | `fleetify-desktop::diagnostics::write_bundle(path)`; the Save dialog moves to the UI layer | settings-page.tsx | move |
| `logs_open_folder` | `ipc/diagnostics.rs::logs_open_folder` (sync) | Open the log directory | `logging::logs_dir`, `open_external::open_path` | `fleetify-desktop::diagnostics::open_logs_folder` | settings-page.tsx | move |
| `feedback_send` | `ipc/diagnostics.rs::feedback_send` | Send feedback (comment, email, images) as multipart to `<issuer>/api/feedback` with the bearer | `feedback::send_feedback` | `fleetify-desktop::feedback::send` | feedback-modal.tsx | move |

#### 2.2.18 updater (3)

| Command | Handler | What it does | Calls into | Target | Used by | Status |
|---|---|---|---|---|---|---|
| `updater_status` | `shell/updater.rs::updater_status` | The current update status | `tauri::State<UpdaterState>::status` | `fleetify-desktop::updater::UpdaterState::status` (the state machine is Tauri-free) | stores/update-store.ts (→ settings/general/updates-card.tsx, layout/update-ready-banner.tsx, App.tsx) | move |
| `updater_check` | `shell/updater.rs::updater_check` | Check the endpoints now; download and verify a newer version. Answers the status it ends on and emits `fleet:updater-status`. | `check_and_download` → `tauri_plugin_updater` (`updater_builder().check()`, `Update::download`), `publish` | rewrite. `fleetify-desktop::updater` keeps the status, throttle and schedule; check, download and signature need a non-Tauri updater (e.g. Sparkle on macOS, or our own minisign-verified download on Windows/Linux). | stores/update-store.ts | rewrite |
| `updater_restart` | `shell/updater.rs::updater_restart` | Install the downloaded update and restart into it | `UpdaterState::take_ready`, `Update::install`, `settle_install`, `logging::mark_clean_shutdown`, `AppHandle::request_restart` | rewrite: a per-platform installer, plus relaunch in the UI layer | stores/update-store.ts | rewrite |

---

### 2.3 Preload API

`src-tauri/src/preload.js` is injected into the main webview only (`initialization_script(PRELOAD)` in `lib.rs`). It uses the Tauri global `window.__TAURI__` (`withGlobalTauri: true`). It defines `window.fleetify` (a plain object, 14 members), `window.electronAPI` (a `Proxy`; 72 top-level members plus the nested plain objects `routers` 7, `providers` 25, `account` 6, `github` 11, `voice` 10, for 131 leaves), and a `document` `mousedown` listener. Types: `window.fleetify` in `lib/api/preload.ts`; part of `window.electronAPI` in `vite-env.d.ts`; the nested namespaces in their wrappers (`lib/providers-api.ts`, `lib/routers-api.ts`, `lib/github-link-api.ts`, `lib/voice-api.ts`, `lib/account-devices-api.ts`), plus `lib/git-api.ts` for the git members.

**Caller count rule:** distinct non-test files under `ui/src` that call the member, either directly or through a 1:1 wrapper method. The six `lib/*-api.ts` wrappers are not counted; helpers with logic of their own (e.g. `lib/links.ts`) and hooks/stores are.

#### 2.3.1 `window.fleetify` (14)

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `signIn()` | invoke | `auth_sign_in` | 1: onboarding/welcome-screen.tsx | |
| `signOut()` | invoke | `auth_sign_out` | 2: App.tsx, lib/api/client.ts | client.ts signs out when a request still gets 401 after a forced token refresh, unless the IdP is just unreachable |
| `userinfo()` | invoke | `auth_userinfo` | 0 | typed only |
| `getAccessToken({force})` | invoke | `auth_get_access_token` | 3: lib/api/client.ts, lib/api/sockets.ts, services/ws/attach.ts | the OIDC access token crosses IPC and is the bearer for backend HTTP/WS |
| `getState()` | invoke | `auth_get_state` | 2: App.tsx, lib/api/client.ts | |
| `getApiToken()` | invoke | `backend_api_token` | 1: lib/api-token.ts | memoised; consumed by apiFetch/backendFetch/`withApiTokenQuery` (lib/api/client.ts, lib/api/sockets.ts, layout/app-shell.tsx, workspace/views/browser-view.tsx) |
| `onAuthEvent(cb)` | event listener | `fleet:auth-event` | 1: App.tsx | handled by lib/auth-events.ts; `refreshed` is ignored |
| `sendFeedback(body)` | invoke | `feedback_send` | 1: feedback-modal.tsx | |
| `detectEditors()` | invoke | `detect_editors` | 1: layout/open-in-menu.tsx | |
| `openInEditor(id, path)` | invoke | `open_in_editor` | 1: layout/open-in-menu.tsx | |
| `updaterStatus()` | invoke | `updater_status` | 1: stores/update-store.ts | |
| `updaterCheck()` | invoke | `updater_check` | 1: stores/update-store.ts | |
| `updaterRestart()` | invoke | `updater_restart` | 1: stores/update-store.ts | rejects with the shell's message |
| `onUpdaterStatus(cb)` | event listener | `fleet:updater-status` | 1: stores/update-store.ts | the only preload listener that handles an unsubscribe before `listen()` resolves |

#### 2.3.2 `window.electronAPI` top level (72)

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `getConfig()` | invoke | `config_get` | 12: App.tsx, chat/chat-view.tsx, settings/general/_config.ts | also agent/new-agent-dialog.tsx, fleet/fleet-island-panel.tsx, layout/app-shell.tsx, onboarding/first-launch-tour.tsx, onboarding/onboarding-chat.tsx, settings/providers-section.tsx, lib/bypass-permissions.ts, stores/app-store.ts, stores/discovered-models-store.ts |
| `setConfig(cfg)` | invoke | `config_set` | 6: App.tsx, settings/general/_config.ts, onboarding/onboarding-chat.tsx | replaces the whole file; each caller does its own read-modify-write, and only `_config.ts` serialises its saves |
| `telemetryGetConfig()` | invoke | `telemetry_get_config` | 3: App.tsx, onboarding/dashboard-sync-question.ts, settings/general/privacy-card.tsx | |
| `telemetrySetPosthogEnabled(on)` | invoke | `telemetry_set_posthog_enabled` | 2: onboarding/onboarding-chat.tsx, settings/general/privacy-card.tsx | wrapped in lib/privacy-choice.ts `sendPrivacyChoice` |
| `telemetrySetCloudEnabled(on)` | invoke | `telemetry_set_cloud_enabled` | 3: onboarding/onboarding-chat.tsx, onboarding/dashboard-sync-notice.tsx, settings/general/privacy-card.tsx | |
| `openExternal(url)` | invoke | `shell_open_external` | 1: lib/links.ts | 31 files reach it through `openExternalUrl`/`openLink`/`followLink`, incl. lib/link-guard.ts (global click guard). browser-view.tsx invokes the command directly. |
| `showItemInFolder(p)` | invoke | `shell_show_item_in_folder` | 5: settings-page.tsx, library-page.tsx, workspace/panes/file-view.tsx | also marketplace/publish/PublishView.tsx, chat/chat-view.tsx |
| `openPath(p)` | invoke | `shell_open_path` | 2: library-page.tsx, layout/open-in-menu.tsx | |
| `writeText(t)` | invoke | `clipboard_write` | 4: lib/clipboard.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | also settings/agents/agent-card.tsx; `copyText` adds 5 files. Many other copy buttons use `navigator.clipboard` directly. |
| `minimizeWindow()` | invoke | `window_minimize` | 1: layout/window-controls.tsx | |
| `maximizeWindow()` | invoke | `window_maximize` | 1: layout/window-controls.tsx | |
| `closeWindow()` | invoke | `window_close` | 1: layout/window-controls.tsx | |
| `setWindowSize(w, h, opts)` | invoke | `window_set_size` | 1: App.tsx | `center` is forwarded, `animate` is dropped |
| `setTaskbarIcon(variant)` | invoke | `window_set_taskbar_icon` | 1: App.tsx | |
| `windowCanKeepRunning()` | invoke | `window_can_keep_running` | 1: settings/general/window-card.tsx | |
| `getProjectRoot()` | invoke | `fs_get_project_root` | 3: agent/new-agent-dialog.tsx, workflows/WorkflowsPage.tsx, git/branch-strip.tsx | |
| `scaffoldPlugin(opts)` | invoke | `fs_scaffold_plugin` | 1: marketplace/publish/PublishView.tsx | |
| `openFolderDialog()` | invoke | `dialog_open_folder` | 10: agent/new-agent-dialog.tsx, chat/session-toolbar.tsx, chat/chat-view.tsx | also chat/spawn-form-card.tsx, library/hook-form.tsx, library/rule-form.tsx, settings/general/startup-card.tsx, studio/StudioComposer.tsx, workflows/WorkflowsPage.tsx, marketplace/publish/PublishView.tsx |
| `openFileDialog(opts)` | invoke | `dialog_open_file` | 1: chat/session-toolbar.tsx | |
| `checkGithubAuth()` | invoke | `shell_check_github_auth` | 1: onboarding/onboarding-chat.tsx | reads `username`, but the command answers `login` |
| `ghAuthLoginLaunch()` | invoke | `gh_auth_login_launch` | 0 | typed only |
| `ghAuthLoginCapture()` | invoke | `gh_auth_login_capture` | 3: hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | |
| `ghAuthLoginCancel()` | invoke | `gh_auth_login_cancel` | 3: same 3 files | |
| `onGhAuthEvent(cb)` | event listener | `gh-auth-event` | 3: same 3 files | |
| `installProvider(key)` | invoke | `shell_install_provider` | 2: onboarding/onboarding-chat.tsx, settings/agents-section.tsx | the command answers `out`; the type says `output` |
| `checkPythonRuntime()` | invoke | `shell_check_python_runtime` | 1: lib/api/scan.ts | → onboarding/onboarding-chat.tsx, settings/agents/agent-card.tsx |
| `installOllama()` | invoke | `shell_install_ollama` | 2: hooks/use-provider-health.ts, onboarding/onboarding-chat.tsx | reads `success`/`openedBrowser`, but the command answers `ok`/`error` |
| `generateCommitMessage(folder, opts)` | invoke | `git_generate_commit_message` | 1: fleet/card-controls.tsx | through lib/git-api.ts |
| `generatePRSummary(folder, opts)` | invoke | `git_generate_pr_summary` | 2: git/pr-dialog.tsx, git/branch-strip.tsx | lib/git-api.ts |
| `reviewDiff(folder, opts)` | invoke | `git_review_diff` | 1: git/review-dialog.tsx | lib/git-api.ts |
| `diagnoseFailure(folder, opts)` | invoke | `git_diagnose_failure` | 1: git/recovery-dialog.tsx | lib/git-api.ts |
| `applyRecovery(folder, opts)` | invoke | `git_apply_recovery` | 1: git/recovery-dialog.tsx | lib/git-api.ts; `action` defaults to `"manual"`, which the command refuses |
| `applyPreflightFix(folder, opts)` | invoke | `git_apply_preflight_fix` | 1: git/preflight-dialog.tsx | lib/git-api.ts |
| `watchHead(folder, key)` | invoke | `git_watch_head` | 1: git/branch-strip.tsx | |
| `unwatchHead(key)` | invoke | `git_unwatch_head` | 1: git/branch-strip.tsx | |
| `onHeadChanged(cb)` | event listener | `git:head-changed` | 1: git/branch-strip.tsx | calls `window.__TAURI__.event.listen` without the `ev()` guard |
| `getGitContext(folder)` | invoke | `git_get_context` | 3: agent/new-agent-dialog.tsx, git/branch-strip.tsx, hooks/use-keyboard-shortcuts.ts | |
| `fetchBase(folder, base)` | invoke | `git_fetch_base` | 1: git/branch-strip.tsx | |
| `getWorkingDiff(folder)` | invoke | `git_working_diff` | 1: hooks/use-session-git-context.ts | the hook has 4 consumers |
| `hasGhCli({refresh})` | invoke | `git_has_gh_cli` | 5: hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | also git/pr-dialog.tsx and git/branch-strip.tsx, through lib/git-api.ts |
| `hasGit()` | invoke | `git_has_git` | 2: agent/new-agent-dialog.tsx, chat/session-toolbar.tsx | |
| `appLog(level, target, msg, fields)` | invoke | `app_log` | 1: lib/log.ts | → main.tsx, app-error-boundary.tsx, services/ws/send.ts |
| `logsExport()` | invoke | `logs_export` | 1: settings-page.tsx | |
| `logsOpenFolder()` | invoke | `logs_open_folder` | 1: settings-page.tsx | |
| `listGitBranches(folder)` | invoke | `git_list_branches` | 2: git/branch-picker-menu.tsx, chat/session-toolbar.tsx | |
| `setBaseBranch(folder, branch)` | invoke | `git_set_base_branch` | 1: git/branch-picker-menu.tsx | the lib/git-api.ts wrapper is unused |
| `gitCheckout(folder, branch, force)` | invoke | `git_checkout` | 2: git/branch-picker-menu.tsx, chat/session-toolbar.tsx | |
| `gitCommit(folder, msg)` | invoke | `git_commit` | 2: hooks/use-keyboard-shortcuts.ts, fleet/card-controls.tsx | lib/git-api.ts |
| `gitSnapshot(folder, msg)` | invoke | `git_snapshot` | 1: layout/sidebar.tsx | through a dynamic `import("@/lib/git-api")` |
| `gitPush(folder)` | invoke | `git_push` | 2: hooks/use-keyboard-shortcuts.ts, fleet/card-controls.tsx | lib/git-api.ts |
| `gitEnsureRepo(folder, opts)` | invoke | `git_ensure_repo` | 1: chat/session-toolbar.tsx | |
| `gitPullLatest(folder, base)` | invoke | `git_pull_latest` | 1: hooks/use-keyboard-shortcuts.ts | lib/git-api.ts |
| `gitDiffSummary(folder, base)` | invoke | `git_diff_summary` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `openPR(folder, n)` | invoke | `git_open_pr` | 3: hooks/use-keyboard-shortcuts.ts, git/pr-dialog.tsx, git/branch-strip.tsx | lib/git-api.ts |
| `createPR(folder, opts)` | invoke | `git_create_pr` | 3: git/branch-strip.tsx, git/pr-dialog.tsx, git/recovery-dialog.tsx | lib/git-api.ts |
| `getPRStatus(folder, n, method, stored)` | invoke | `git_get_pr_status` | 3: git/branch-strip.tsx, hooks/use-pr-status.ts, hooks/use-keyboard-shortcuts.ts | lib/git-api.ts `prStatus` (passes the method remembered in localStorage) |
| `listPRs(folder, limit, …)` | invoke | `git_list_prs` | 2: stores/pr-store.ts, git/branch-picker-menu.tsx | |
| `mergePR(folder, n, method, …)` | invoke | `git_merge_pr` | 2: git/branch-strip.tsx, hooks/use-keyboard-shortcuts.ts | lib/git-api.ts |
| `deleteRemoteBranch(folder, branch, …)` | invoke | `git_delete_remote_branch` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `markPRReady(folder, n, …)` | invoke | `git_pr_ready` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `rerunCheckJob(folder, jobId, …)` | invoke | `git_rerun_check_job` | 1: git/branch-strip.tsx | lib/git-api.ts `rerunCheck` |
| `rerunFailedChecks(folder, runIds, …)` | invoke | `git_rerun_failed_checks` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `syncMain(folder, base)` | invoke | `git_sync_main` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `carveNextRound(folder, branch, base)` | invoke | `git_carve_next_round` | 2: git/branch-strip.tsx, git/branch-picker-menu.tsx | |
| `preflightCheck(folder)` | invoke | `git_preflight_check` | 1: git/branch-strip.tsx | lib/git-api.ts |
| `ptySpawn(opts)` | invoke | `pty_spawn` | 1: workspace/xterm-shell.tsx | |
| `ptyWrite(id, data)` | invoke | `pty_write` | 1: workspace/xterm-shell.tsx | |
| `ptyResize(id, cols, rows)` | invoke | `pty_resize` | 1: workspace/xterm-shell.tsx | |
| `ptyKill(id)` | invoke | `pty_kill` | 2: workspace/xterm-shell.tsx, stores/cli-login-store.ts | |
| `ptyBuffer(id)` | invoke | `pty_buffer` | 1: stores/cli-login-store.ts | |
| `onPtyData(id, cb)` | event listener | `pty:data:<id>` | 1: workspace/xterm-shell.tsx | hands `payload.data` (a string) to `cb` |
| `onPtyExit(id, cb)` | event listener | `pty:exit:<id>` | 2: workspace/xterm-shell.tsx, stores/cli-login-store.ts | |

#### 2.3.3 `window.electronAPI.routers` (7)

Wrapper: `lib/routers-api.ts` (`routers.*`).

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `list()` | invoke | `routers_list_routers` | 1: hooks/use-router-config.ts | the hook is used by settings/routers-section.tsx, settings/routers/master-toggle.tsx, settings/routers/routing-chip.tsx, settings/routers/routers-status-bar.tsx, agent/new-agent-dialog.tsx |
| `connect(id, secret, metadata)` | invoke | `routers_connect` | 1: settings/routers/router-card.tsx | the secret crosses IPC once |
| `disconnect(id)` | invoke | `routers_disconnect` | 1: settings/routers/router-card.tsx | |
| `setActive(category, id)` | invoke | `routers_set_active` | 3: hooks/use-router-config.ts, settings/routers-section.tsx, settings/routers/role-switch.tsx | |
| `setMasterToggle(on)` | invoke | `routers_set_master_toggle` | 1: hooks/use-router-config.ts | → settings/routers/master-toggle.tsx |
| `testRouter(id)` | invoke | `routers_test_router` | 1: settings/routers/router-card.tsx | |
| `getKeyPreview(id)` | invoke | `routers_get_key_preview` | 1: settings/routers/router-card.tsx | |

#### 2.3.4 `window.electronAPI.providers` (25)

Wrapper: `lib/providers-api.ts` (`providers.*`). Several of its methods (`fetchHealth`, `listAccounts`, `createAccount`, `agentAuthStatus`, `ollamaSuggestions`, `cloudflareVerify`, …) go to backend REST instead of IPC.

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `listCatalog()` | invoke | `providers_list_catalog` | 5: hooks/use-providers-config.ts, stores/app-store.ts, layout/app-shell.tsx | also chat/chat-view.tsx, onboarding/onboarding-chat.tsx |
| `setKey(id, key)` | invoke | `providers_set_key` | 5: hooks/use-providers-config.ts, settings/agents/agent-card.tsx, settings/models/ollama-config-card.tsx | also chat/cli-login-card.tsx, onboarding/onboarding-chat.tsx; the hook feeds provider-card and cloudflare-config-card |
| `getKeyPreview(id)` | invoke | `providers_get_key_preview` | 3: settings/models/provider-card.tsx, settings/models/ollama-config-card.tsx, onboarding/onboarding-chat.tsx | |
| `deleteKey(id)` | invoke | `providers_delete_key` | 1: hooks/use-providers-config.ts | → provider-card, cloudflare-config-card |
| `setAccountKey(id, acct, key)` | invoke | `providers_set_account_key` | 1: settings/shared/accounts-manager.tsx | |
| `getAccountKeyPreview(id, acct)` | invoke | `providers_get_account_key_preview` | 0 | wrapper only |
| `deleteAccountKey(id, acct)` | invoke | `providers_delete_account_key` | 1: settings/shared/accounts-manager.tsx | |
| `startAgentLogin(id, acct)` | invoke | `agent_login_default` | 1: stores/cli-login-store.ts | |
| `submitLoginInput(ptyId, text)` | invoke | `agent_login_submit` | 1: stores/cli-login-store.ts | |
| `addProviderKey(id, provider, key, acct)` | invoke | `agent_add_provider_key` | 1: cli-login/provider-key-form.tsx | |
| `setEnabled(id, on)` | invoke | `providers_set_enabled` | 1: hooks/use-providers-config.ts | → provider-card, cloudflare-config-card, agent-card |
| `setDefault(id, model)` | invoke | `providers_set_default` | 2: hooks/use-providers-config.ts, onboarding/onboarding-chat.tsx | |
| `setConnectedBulk(map, agents)` | invoke | `providers_set_connected_bulk` | 1: onboarding/onboarding-chat.tsx | the payload is built in onboarding/provider-selection.ts |
| `testConnection(id, key)` | invoke | `providers_test_connection` | 4: hooks/use-providers-config.ts, hooks/use-provider-health.ts, settings/models/provider-card.tsx | also onboarding/onboarding-chat.tsx; the health hook passes `""`, meaning "use the saved key" |
| `ollamaProbe(baseUrl)` | invoke | `providers_ollama_probe` | 2: settings/models/ollama-config-card.tsx, onboarding/onboarding-chat.tsx | |
| `ollamaPs(baseUrl)` | invoke | `providers_ollama_ps` | 1: settings/models/ollama-config-card.tsx | |
| `ollamaPull(model, baseUrl)` | invoke | `providers_ollama_pull` | 1: settings/models/ollama-model-browser.tsx | the result only acknowledges; progress arrives as events |
| `ollamaPullCancel(model)` | invoke | `providers_ollama_pull_cancel` | 1: settings/models/ollama-model-browser.tsx | |
| `ollamaDelete(model, baseUrl)` | invoke | `providers_ollama_delete` | 1: settings/models/ollama-model-browser.tsx | |
| `onOllamaPullProgress(cb)` | event listener | `ollama-pull-progress` | 1: settings/models/ollama-model-browser.tsx | |
| `setEnabledModels(id, models)` | invoke | `providers_set_enabled_models` | 1: hooks/use-providers-config.ts | → settings/models/model-picker-checklist.tsx, settings/models/ollama-config-card.tsx |
| `setOllamaBaseUrl(url)` | invoke | `providers_set_ollama_base_url` | 2: onboarding/onboarding-chat.tsx, hooks/use-providers-config.ts | the hook's method has no consumer |
| `setOllamaCloudBaseUrl(url)` | invoke | `providers_set_ollama_cloud_base_url` | 0 | wrapper only |
| `setCloudflareAccountId(id)` | invoke | `providers_set_cloudflare_account_id` | 2: hooks/use-providers-config.ts, onboarding/onboarding-chat.tsx | → settings/models/cloudflare-config-card.tsx |
| `onChanged(cb)` | event listener | `providers-config-changed` | 1: hooks/use-providers-config.ts | **never emitted** by any Rust code, so this listener never fires |

#### 2.3.5 `window.electronAPI.account` (6)

Wrapper: `lib/account-devices-api.ts` (`accountDevicesApi.*`, which turns exceptions into `{ok:false}`).

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `listDevices()` | invoke | `account_devices_list` | 2: layout/other-devices-section.tsx, settings/account/devices-card.tsx | `accountDevicesApi.list` |
| `renameDevice(id, name)` | invoke | `account_device_rename` | 1: settings/account/devices-card.tsx | |
| `hideDevice(id)` | invoke | `account_device_hide` | 1: settings/account/devices-card.tsx | |
| `signOutDevice(id)` | invoke | `account_device_sign_out` | 1: settings/account/devices-card.tsx | |
| `signOutBrowser(id)` | invoke | `account_session_sign_out` | 1: settings/account/devices-card.tsx | the preload name differs from the command name |
| `signOutAll()` | invoke | `account_sign_out_all` | 1: settings/account/devices-card.tsx | |

#### 2.3.6 `window.electronAPI.github` (11)

Wrapper: `lib/github-link-api.ts` (`github.*`). The wrapper also forwards `offLinkChanged`/`offBrowserFallback`, which preload doesn't define. `github` is a plain object, not the Proxy, so they would throw if called; nothing calls them.

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `getLink()` | invoke | `github_get_link` | 3: hooks/use-github-identity.ts, git/branch-strip.tsx, git/pr-dialog.tsx | |
| `beginOAuth(mode)` | invoke | `github_begin_oauth` (`mode` defaults to `"connect"`) | 4: hooks/use-github-identity.ts, git/branch-strip.tsx, git/pr-dialog.tsx | also onboarding/onboarding-chat.tsx (direct) |
| `addInstallation()` | invoke | `github_begin_oauth` with `mode:"install"` | 1: hooks/use-github-identity.ts | → settings/integrations/github-integration-tile.tsx |
| `cancelOAuth()` | invoke | `github_cancel_oauth` | 2: hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx | |
| `disconnect()` | invoke | `github_disconnect` | 2: hooks/use-github-identity.ts, git/pr-dialog.tsx | |
| `refreshLink()` | invoke | `github_refresh_link` | 0 | wrapper only |
| `openInstallation()` | invoke | `github_open_installation` | 1: git/pr-dialog.tsx | |
| `listRepos()` | invoke | `github_list_repos` | 1: lib/api/repos.ts | `listReposResolved` → chat/git-source-tab.tsx |
| `listInstallations()` | invoke | `github_list_installations` | 1: hooks/use-github-identity.ts | |
| `onLinkChanged(cb)` | event listener | `github-link-changed` | 3: hooks/use-github-identity.ts, git/pr-dialog.tsx, chat/git-source-tab.tsx | no `ev()` guard |
| `onBrowserFallback(cb)` | event listener | `github-link-browser-fallback` | 1: git/pr-dialog.tsx | no `ev()` guard |

#### 2.3.7 `window.electronAPI.voice` (10)

Wrapper: `lib/voice-api.ts` (`voice.*`).

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `listDevices()` | invoke | `voice_list_devices` | 1: chat/chat-input.tsx | |
| `startRecording(device)` | invoke | `voice_start_recording` | 1: hooks/use-voice-dictation.ts | |
| `stopRecording(engine, lang, model, prompt)` | invoke | `voice_stop_recording` | 1: hooks/use-voice-dictation.ts | audio never crosses IPC |
| `transcribe(b64, engine, lang, model, prompt)` | invoke | `voice_transcribe` | 0 | legacy; wrapper only |
| `setByokKey(provider, key)` | invoke | `voice_set_byok_key` | 1: settings/voice/voice-section.tsx | |
| `hasByokKey(provider)` | invoke | `voice_has_byok_key` | 1: settings/voice/voice-section.tsx | |
| `listModels()` | invoke | `voice_list_models` | 2: hooks/use-voice-dictation.ts, settings/voice/voice-section.tsx | |
| `downloadModel(id)` | invoke | `voice_download_model` | 1: settings/voice/voice-section.tsx | |
| `cancelDownload()` | invoke | `voice_cancel_download` | 1: settings/voice/voice-section.tsx | |
| `onModelProgress(cb)` | event listener | `voice-model-progress` | 2: hooks/use-voice-dictation.ts, settings/voice/voice-section.tsx | no `ev()` guard |

#### 2.3.8 Other globals and behaviour of preload.js

| Member | Kind | Command(s) or event(s) | Callers in ui/src | Notes |
|---|---|---|---|---|
| `document` `mousedown` listener | DOM listener (invoke) | `window_start_dragging` | `.drag-region` class in 15 files | Emulates `-webkit-app-region`, which WebView2 ignores. The nearest of `.no-drag`/`.drag-region` wins; left button only. |
| `window.electronAPI` Proxy `get` trap | fallback (function value) | — | — | An unknown key returns `asyncNoop` (resolves `undefined`); a key starting with `on` returns `evNoop` (a no-op unsubscribe). Calls to missing members never throw. This covers the top level only; the nested namespaces are plain objects. |
| `window.electronAPI.platform` (not defined) | sync value expected | — | 1: lib/utils.ts (`getPlatform`, `isWindowsPlatform`, `isMacPlatform`) | Typed in vite-env.d.ts but never defined. The Proxy returns a function, so `typeof … === "string"` fails and the renderer falls back to user-agent sniffing. |
| `window.electronAPI.setTrafficLightPosition` (not defined) | — | — | 0 | Typed in vite-env.d.ts only. |
| `window.__TAURI__` (Tauri's global, not preload's) | `core.invoke`, `event.listen` | 9 browser commands, `shell_open_external`, `browser-embed:url/meta/pick` | preload.js, workspace/views/browser-view.tsx | browser-view.tsx bypasses preload entirely. |

Unused members: 6 (`fleetify.userinfo`, `ghAuthLoginLaunch`, `providers.getAccountKeyPreview`, `providers.setOllamaCloudBaseUrl`, `github.refreshLink`, `voice.transcribe`). They are the six unused commands of §2.1. `providers.onChanged` has a caller, but its event never fires.

---

### 2.4 Events between Rust and the renderer

Every Rust emit is `Emitter::emit`, a broadcast to every webview; there is no `emit_to`/`emit_filter`. Only the `main` webview can receive them: the Browser panel's webview gets no Tauri IPC (the `ipc-free-webview` patch in `vendor/tauri-runtime-wry`). The renderer emits no events. Rust listens to three app events itself.

| Event | Emitter | Payload | Renderer listener | Rust listener |
|---|---|---|---|---|
| `fleet:auth-event` | `shell/auth.rs::emit_event`, through a global `OnceLock<AppHandle>` set in setup. Called from `save_refresh_token`, `refresh_if_needed`, `sign_out`, `handle_remote_sign_out` and `get_state`. | `{kind:"refreshed", expiresAt}`, or `{kind:"signed-out", reason:"user"/"remote"/"refresh-failed"}`, or `{kind:"keychain-unavailable"}` | `fleetify.onAuthEvent` → App.tsx (lib/auth-events.ts handles signed-out and keychain-unavailable) | — |
| `fleet:updater-status` (`UPDATE_EVENT`) | `shell/updater.rs::publish`, from `check_and_download` (download progress throttled to 4/s) and `updater_restart` | `UpdateStatus`, tagged by `state`: `disabled`/`idle`/`checking`/`upToDate`; `downloading {version, downloaded, total or null}`; `ready {version}`; `installing {version}`; `failed {message}` | `fleetify.onUpdaterStatus` → stores/update-store.ts | — |
| `gh-auth-event` | `ipc/github.rs::gh_auth_login_capture` (the PTY pump thread, plus a final event) | `{phase:"log", line}`, `{phase:"code", code}`, `{phase:"url", url}`, `{phase:"done", ok, login?, error?}` | `electronAPI.onGhAuthEvent` → hooks/use-github-identity.ts, onboarding/onboarding-chat.tsx, git/auth-choice-popover.tsx | — |
| `git:head-changed` | `shell/head_watcher.rs::watch` (notify debouncer callback, 200 ms) | `{folder, key}` | `electronAPI.onHeadChanged` → git/branch-strip.tsx | — |
| `ollama-pull-progress` | `ipc/ollama.rs::providers_ollama_pull` | One per NDJSON line: `{model, status, completed, total, percent}`. Then a single terminal event: `{model, status:"success", percent:100}` or `{model, status:"error", error}`. | `providers.onOllamaPullProgress` → settings/models/ollama-model-browser.tsx | — |
| `github-link-changed` | `shell/github_link.rs::broadcast_link_changed`, from `begin_oauth` (3 sites), `refresh_link`, `disconnect` and `list_installations` | `{link: the link without tokens, or null}` | `github.onLinkChanged` → hooks/use-github-identity.ts, git/pr-dialog.tsx, chat/git-source-tab.tsx | — |
| `github-link-browser-fallback` | `shell/github_link.rs::broadcast_browser_fallback`, from `begin_oauth` when the browser can't be opened | `{url}` | `github.onBrowserFallback` → git/pr-dialog.tsx | — |
| `voice-model-progress` | `shell/voice/models.rs::download` (feature `local-whisper`) | `{id, received, total}`, then `{id, received, total, done:true}` or `{id, cancelled:true}` | `voice.onModelProgress` → hooks/use-voice-dictation.ts, settings/voice/voice-section.tsx | — |
| `pty:data:<id>` | `shell/pty.rs::spawn_argv` reader thread (`pty_spawn`, and agy's login through `agent_login_default`). Piped logins (`spawn_piped`) emit none; they are read through `pty_buffer`. | `{id, data}` | `electronAPI.onPtyData(id)` → workspace/xterm-shell.tsx | — |
| `pty:exit:<id>` | `shell/pty.rs` exit watchers (`spawn_argv` and `spawn_piped`) | `{id, exitCode}` (−1 when a piped child has no code) | `electronAPI.onPtyExit(id)` → workspace/xterm-shell.tsx, stores/cli-login-store.ts | `ipc/providers.rs::forget_refusal_on_clean_exit` (`app.once`; on exit code 0 of a System-account login → `cli_auth::note_signed_in`) |
| `browser-embed:url` | `shell/browser_embed.rs::browser_embed_create`, its `on_page_load` closure | A JSON string: the loaded URL, with any `#__fleet…` fragment cut | workspace/views/browser-view.tsx (direct `__TAURI__.event.listen`) | `shell/browser_embed.rs::navigate_embedded_page` (`app.once`; the backend agent's `navigate` through `set_embedded_navigator`) |
| `browser-embed:pick` | `shell/browser_embed.rs::handle_panel_navigation`. The content script navigates to `https://fleet.internal/pick/<payload>`; this is accepted only while Select is armed. | A percent-encoded JSON string: the picked element (selector, xpath, rect, attrs, styles, component/source), or `{action:"copy"/"dismiss"/"error"}` | workspace/views/browser-view.tsx | — |
| `browser-embed:meta` | the same handler, for `/meta/<payload>` (posted by `SELECT_JS` on every load) | A percent-encoded JSON string `{title, url}` | workspace/views/browser-view.tsx | — |
| `browser-embed:read` | the same handler, for `/read/<b64>` (triggered by `read_embedded_page`'s `Webview::eval`) | URL-safe base64 of JSON `{url, title, text}`, text capped at 30 000 chars | none. It still reaches the main webview, because the emit is a broadcast. | `shell/browser_embed.rs::read_embedded_page` (`app.once`; the backend agent's `read_page` through `set_embedded_reader`) |
| `providers-config-changed` | **none**: no emitter in `src-tauri` or `crates/` | — | `providers.onChanged` → hooks/use-providers-config.ts (refetches when it fires, which never happens) | — |

That is 15 event names: 14 emitted by Rust, plus 1 listened to that nothing emits. Tauri runtime events (`WindowEvent::CloseRequested` → `lifecycle::on_close_requested`, `RunEvent` → `lifecycle::on_run_event`) are not app events and never reach the renderer.

---

### 2.5 Observations

#### 2.5.1 Commands that exist only because the UI is a webview

- **`window_start_dragging`**: WebView2 ignores `-webkit-app-region`, so preload emulates drag regions on `mousedown`. Native windows have real drag regions (UI layer).
- **`browser_embed_*` (8)**: a native web view overlaid on a web UI. It is glued to a DOM rect by `browser_embed_set_bounds`, pushed every frame while resizing, and shrunk to 1×1 under DOM popovers because it always paints above the page. Native UIs embed a web view in their own layout (UI layer). Shareable: `SELECT_JS`, the sentinel-URL message protocol (`panel_navigation`, `pick_ends_selection`) and the URL policy (backend).
- **`browser_url_app_ports`**: exists because the renderer keeps a TypeScript copy of the backend's URL policy (lib/browser-url.ts) and can't see the backend's port from its own origin in debug builds. Drop.
- **`clipboard_write`**: `navigator.clipboard` rejects while the webview is unfocused. UI frameworks have their own clipboard (UI layer).
- **`window_set_taskbar_icon`**: the renderer detects the OS theme with `matchMedia` and asks Rust to swap the icon (UI layer).
- **`backend_api_token`** and **`auth_get_access_token`**: the webview talks to the in-process backend over loopback HTTP/WS, so it needs the per-run token and the OIDC bearer over IPC. Native apps get both in-process. Status `stay`: the wrapper serves the webview only.
- **`app_log`**: forwards the renderer's console and errors into `tracing`. Drop.
- **`fs_get_project_root`**: Electron's `PROJECT_ROOT`, which became the process cwd under Tauri. Drop.
- **`voice_transcribe`**: the base64-WAV path from the webview's `getUserMedia` capture, replaced by native cpal capture. Unused; drop.
- **Partly webview-shaped, kept:** `pty_buffer` recovers output printed before the async `listen()` registered; a native app subscribes before spawning. Its after-exit record is still needed. `config_get`/`config_set` are an untyped whole-file blob API with a read-modify-write in each caller; native should use typed sections and `update_config` patches. `telemetry_get_config.distinct_id` only matters for posthog-js; native UI events would go through the backend's PostHog sink.

#### 2.5.2 Unused at this commit

- **Commands with no caller (6):** `auth_userinfo`, `gh_auth_login_launch`, `github_refresh_link`, `providers_get_account_key_preview`, `providers_set_ollama_cloud_base_url`, `voice_transcribe`. Marked `drop`. The logic behind `auth_userinfo` and `github_refresh_link` is still used internally.
- **Dead wiring:** the `providers-config-changed` listener (no emitter), the `lib/git-api.ts` `git.setBaseBranch` wrapper (unused), and the `offLinkChanged`/`offBrowserFallback` forwarders in `lib/github-link-api.ts` (they would throw, and nothing calls them).

#### 2.5.3 Overlap with backend REST endpoints

- **`github_list_repos`**: its gh half runs exactly the same `gh api user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100` as `GET /api/git/repos` (`routers/sessions/repos.rs::list_user_repos`). The IPC version adds the OAuth fallback.
- **`git_get_context` / `git_working_diff`** vs **`GET /api/fs/git`** (`routers/workspace.rs::git_status`: branch, status lists, log, `diff --stat`): the renderer uses both, the REST one from workspace/panes/fs-api.ts.
- **`dialog_open_folder`** vs **`GET /api/fs/pick`**: the backend route is a stub that answers `{"path":""}`, and its comment says the renderer uses the dialog.
- **`providers_list_catalog`** vs **`GET /api/providers/catalog`** (`catalog_with_capabilities`): the IPC version adds config and keychain state. The REST route has no renderer caller.
- **`providers_test_connection`** mirrors the backend's `services::providers_health` probe (`probe_one`, behind `/api/providers/health` and `/api/providers/warm-health`); the code says so.
- **`routers_list_routers`** hard-codes the router catalog that the backend's `RoutingOrchestrator` registries own. `TODO(v1.1)` in the code asks for `GET /api/routing/registered`; `GET /api/routing/summary` already snapshots the live state.
- **`routers_test_router`** is a keychain check plus `POST /api/internal/routing/test`. Every key-changing `providers_*`/`routers_*` command (and `auth_*` through `identity_changed`) ends in `POST /api/internal/{providers,routing}/reload` with the shell secret, plus `providers_setup::ensure_backend_user`. That is a loopback HTTP hop between two parts of one process; `fleetify-host` can call the backend directly.
- **OS opening already lives in the backend crate:** `shell_open_external`, `shell_open_path`, `logs_open_folder`, `git_open_pr` and `shell_install_ollama` use `fleetify_backend::open_external`, which the backend also uses itself (`/api/mcp/open-config`, engine stream helpers). Deciding where `fleetify-desktop::os` lives (desktop crate, or `fleetify-core`) also decides the backend's dependency.
- **Fleetify-cloud REST** (not the local backend) wrapped by commands: `account_*` (`/api/devices…`), `feedback_send` (`/api/feedback`), the GitHub link (`/api/integrations/github/link/*`), the voice broker (`/api/integrations/voice/transcribe`) and auth (`/api/auth/oauth2/*`). These are candidates for one cloud-client module in `fleetify-desktop`. They are not duplicates.

#### 2.5.4 Commands welded to Tauri types

**Can't move without a behaviour change or a per-platform re-implementation (status `rewrite`):**

- **`browser_embed_*` (8):** `WebviewBuilder` child webview, `Window::add_child`, `Webview::{eval, navigate, set_bounds, clear_all_browsing_data, open_devtools, close}`, `on_navigation`/`on_page_load`, `data_store_identifier` (the persistent profile), and the vendored `tauri-runtime-wry` patches (positioned child webviews on Linux; the IPC-free `browser-embed` label).
  - Not commands, but tied to this panel: `read_embedded_page` and `navigate_embedded_page` feed the backend agent's browser tools (`set_embedded_reader`/`set_embedded_navigator`) through the Tauri event bus (`app.once`). A native UI layer must provide an equivalent reader/navigator hook for the backend.
- **`window_*` (7):** `tauri::Window`, `tauri::Monitor` (`centered_on`), tray readiness (`shell::tray`, Windows-only `tray-icon` feature), and the close handler in `lifecycle`.
- **`dialog_open_folder`, `dialog_open_file`**, and the Save dialog inside `logs_export`: `tauri_plugin_dialog`.
- **`updater_check`, `updater_restart`:** `tauri_plugin_updater` (endpoints and public key in `tauri.conf.json`, minisign check, a Windows installer that exits the process), `AppHandle::request_restart`, `tauri::State<UpdaterState>`.

**Lightly coupled, moving without a behaviour change by injecting a path, an event sink or owned state:**

- **`app.path().app_data_dir()`** is used for `fleet.config.json` by `config_*`, `telemetry_*`, most `providers_*`, `routers_list_routers` and the four mutating `routers_*`, the Ollama base resolution, `git_create_pr` (attribution), the GitHub `device-id` file, and the updater's saved config.
  - **Native apps must resolve the same directory** (Tauri's identifier-derived `com.fleetify.app` folder under the OS data dir) or migrate the file. Otherwise settings and the GitHub device id don't carry over.
  - `window-size.json` lives elsewhere, in `fleetify_core::fleetify_home()` (`~/.fleetify`).
- **`AppHandle::emit`** is used by `pty_spawn`/`agent_login_default` (`pty:*`), `git_watch_head`, `gh_auth_login_capture`, `providers_ollama_pull`, `voice_download_model`, the `github_*` link commands, `auth` (a global `OnceLock<AppHandle>`) and the updater.
- **`app.once` as an internal signal:** `agent_login_default` (the `pty:exit` hook), browser read/navigate.
- **`tauri::State`:** `VoiceCaptureState`, `DownloadCancelState`, `UpdaterState`, `ApiToken`. The shell also keeps process-wide `OnceLock` statics that become service objects in a library: the token cache, `GH_AUTH_CHILD`, `OLLAMA_PULL_CANCELS`, the PTY registries, the HEAD watchers, the integrations cache, `SELECT_ARMED` and the device id.
- **Backend coupling:** shell modules call `fleetify_backend` in-process: `open_external`, `services::{clone, worktree, cli_sessions, accounts, codex_toml, python_runtime, telemetry, browser_url, providers_health, internal_auth, cloud_auth}`, and `providers::{CATALOG, cli_auth, capabilities}`. A Tauri-free `fleetify-desktop` either depends on `fleetify-backend`, or these pieces move to `fleetify-core`. `identity_changed` (clone token, provider and router key pushes, GitHub clone token) spans auth and the backend, so it fits `fleetify-host`.

#### 2.5.5 Contract drift found while mapping

These are live bugs; worth fixing when the API gets types.

- **`shell_install_ollama`** answers `{ok:true}` or `{ok:false, error}`. hooks/use-provider-health.ts and onboarding/onboarding-chat.tsx read `success` and `openedBrowser`. A successful install therefore shows as a failure ("installer failed"), and the browser fallback is never recognised.
- **`shell_check_github_auth`** answers `{ok, login}`, but onboarding/onboarding-chat.tsx reads `res.username`. The "use your existing gh account" shortcut never appears. The command also runs bare `gh` from PATH instead of `git::resolve_gh()`, unlike the other gh commands; a macOS GUI launch can miss Homebrew's path.
- **`electronAPI.platform`** is read by lib/utils.ts but never defined, so platform detection falls back to the user agent (§2.3.8).
- **`providers-config-changed`** is never emitted (§2.4).
- **Typings drift:** `vite-env.d.ts` declares `setTrafficLightPosition`, `github.offLinkChanged`/`offBrowserFallback` and `platform`, none of which exist. Many members are typed `Promise<boolean>` but resolve `{ok, …}` objects (`openExternal`, `showItemInFolder`, `writeText`, `minimize`/`maximize`/`closeWindow`, `setWindowSize`, `pty*`). `installProvider` answers `out` but is typed `output`.
- **Listener races:** every preload `on*` helper except `onUpdaterStatus` keeps its Tauri listener when unsubscribed before `listen()` resolves. `onHeadChanged`, `github.onLinkChanged`/`onBrowserFallback` and `voice.onModelProgress` call `window.__TAURI__.event.listen` without the `ev()` guard, so they throw outside Tauri.

#### 2.5.6 Ambiguities

- **`move` vs `stay`:** the Legend's reading is used. Every `move` command also keeps a forwarder in `src-tauri` while the webview app ships. If INVENTORY.md means "stay = any command whose Tauri wrapper remains during the transition", all 112 `move` rows are also `stay`.
- **Target crate for backend-touching logic:** the telemetry gates, key reloads, clone token and `browser_url` live in the backend. `fleetify-desktop` vs `fleetify-host` depends on whether `fleetify-desktop` may depend on `fleetify-backend` (§2.5.4).
- **Overlapping REST endpoints:** for the rows in §2.5.3, Target names `fleetify-desktop` with `fleetify-client` as the alternative. Choosing REST would also mean changing the webview callers.

## 3. Renderer logic (`ui/src`)

### How it was measured

- **Lines**: `wc -l` per file.
- **Purpose, target, status**: from reading each file. Small files were read whole. Large files were skimmed through their declarations, header comments and key functions. All of `services/ws*`, `stores/chat-store.ts` and the four Fleet modules were read whole.
- **Pure?**: a script built on the TypeScript compiler API (the project's `tsconfig`). It resolves every identifier to its declaration and counts these as impure:
  - React, Zustand, `@tauri-apps/*`, React Query, posthog-js, CodeMirror, xterm and lenis imports;
  - DOM symbols (anything declared in `lib.dom.d.ts`);
  - network symbols (`fetch`, `Response`, `Headers`, `WebSocket`);
  - the preload globals (`window.electronAPI` from `vite-env.d.ts`, `window.fleetify` from `lib/api/preload.ts`, `__TAURI__`).

  Globals that also exist in Node do not count: timers, `console`, `URL`, `TextEncoder`, `crypto.randomUUID`, `AbortController`. Impurity also propagates through runtime (non-`import type`) imports of other `ui/src` modules.
  - `yes`: neither the file nor anything it imports at runtime touches the list above. It can be tested in Node as is, which makes it a candidate for TypeScript↔Rust behaviour-parity tests.
  - `yes†`: the file's own code is pure, but it imports a pure symbol (or a constant) from a module that also does I/O. It is testable as is; the port should split that module.
  - `no — …`: the reason, either direct or through an import.
- **Tests**: a test is noted when a test file under `__tests__` imports the module. Found by an import scan over all 244 renderer test files.

### Legend

**Target** (planned crate):

| Target | Meaning here |
|---|---|
| `client` | Talks to the backend: HTTP wrappers, API modules, the WS protocol, reconnect and resume, command acknowledgements. |
| `viewmodel` | UI state and rules that don't depend on a toolkit: store logic, applying streamed events to state, derived state, selection, filter and sort rules, layout and camera math. |
| `content` | Text and content processing: markdown, highlighting, diffs, terminal output, formatting and cleaning of agent output. |
| `desktop` | OS and shell services reached today through `window.electronAPI` or `window.fleetify` (Tauri IPC): config, git, GitHub, providers and keychain, voice, updater, logging, analytics. |
| `ui-only` | DOM and React specifics that each native UI builds its own way. |

**Status**. How each status was applied:

| Status | Rule applied |
|---|---|
| `move` | The logic ports to Rust function for function, with the same observable behaviour. Only the container changes: a Zustand store becomes a Rust struct, `fetch` becomes a client call, `Map` becomes `HashMap`. Read-only lookups into other stores count as replaceable by an injected interface. |
| `rewrite` | The behaviour is needed natively, but part of the file has no one-to-one native counterpart and must be redesigned. Typical causes: React hook lifecycles; window or document events (focus, visibility); localStorage persistence (needs a settings service); `requestAnimationFrame`-driven behaviour; IPC bridge fallbacks; a module that mixes concerns and must be split across crates; a different engine (Shiki → a Rust highlighter). |
| `stay` | React or DOM glue that each native UI replaces with its toolkit's own idiom. Nothing to share; the file stays in the legacy app. |
| `drop` | Not needed natively at all: webview workarounds, dev-only tools, dead code, types that already exist in Rust, re-export barrels. |

"Rust twin" in Notes means the file says it mirrors existing Rust code in the backend or the shell. A native UI can call or share that code instead of porting the TypeScript.

### 3.1 Files

#### `lib/` (75 files, 7,851 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `lib/account-devices-api.ts` | 124 | Bridge wrapper for Settings → Account → Devices (list, rename, hide, sign out) that answers 'unavailable' without the bridge; label helpers. | desktop | rewrite | no — `window.electronAPI.account` | `failureMessage`, `formatLocation` and `osLabel` are pure (move). |
| `lib/agent-history.ts` | 84 | Markers, stubs and notes for the hidden agent-history and agent-results messages of Fleet's turns. | content | move | yes | Rust twin: `AGENT_HISTORY_MARKER` in routers/chat.rs. |
| `lib/always-allow.ts` | 14 | Whether a permission card offers "Always allow" (the backend decides). | viewmodel | move | yes | Follows bridges/permission.rs. |
| `lib/api-token.ts` | 57 | The per-run backend API token: fetched once over IPC, sent as the `X-Fleetify-Token` header or the `api_token` query parameter. | client | move | no — `window.fleetify.getApiToken`; Headers | Natively the shell hands the token over in-process. Tests: api-token.test.ts. |
| `lib/api.ts` | 21 | Re-exports ./api/* (barrel file). | client | drop | no — re-exports modules that fetch | Becomes the client crate's module tree. 48 test files import or mock it. |
| `lib/auth-events.ts` | 37 | Applies the shell's `fleet:auth-event` payloads to the app store and the analytics identity. | viewmodel | rewrite | no — Zustand (app-store); posthog | The payloads come from src-tauri/src/shell/auth.rs. Tests: auth-events.test.ts. |
| `lib/browser-url.ts` | 125 | Which URLs the Browser panel may open (schemes, link-local and cloud metadata hosts, the app's own origin). | viewmodel | move | no — `window.location.origin` | Copies crates/fleetify-backend/src/services/browser_url.rs rule for rule: reuse the Rust original instead of porting. Tests: browser-url.test.ts (2 files). |
| `lib/bypass-permissions.ts` | 76 | Whether the loud permission modes may be picked (opt-in kept in fleet.config.json), and opening that setting. | viewmodel | rewrite | no — Zustand; `window` CustomEvent; config IPC via _config |  |
| `lib/cached-user.ts` | 22 | Validates the cached signed-in user (JSON) for offline launch. | viewmodel | move | yes | The cache sits in localStorage `fleet:user`; natively it moves to the settings store. Tests: cached-user.test.ts. |
| `lib/capabilities.ts` | 89 | Permission modes, tool matrix and sandbox options of the active provider, from the cached tiles, with HTTP fallbacks. | viewmodel | move | yes | Tests: capabilities.test.ts (321 lines). |
| `lib/changelog.ts` | 86 | Parses a plugin's CHANGELOG.md (Keep a Changelog format) into versions and categories. | content | move | yes | Tests: changelog.test.ts. |
| `lib/cli-login-output.ts` | 120 | Reads a CLI agent's login output: the sign-in URL, a device code, whether it waits for a pasted code. | content | move | yes | Tests: cli-login-output.test.ts. |
| `lib/cli-sessions.ts` | 138 | Rules for terminal-linked sessions, refusal texts, external status cell; the enable switch and mark-viewed calls. | viewmodel | move | no — fetch (3 calls) | Rust twin: `is_terminal_linked` in services/cli_sessions/mod.rs. The 3 HTTP calls go to `client`. Tests: cli-sessions.test.ts. |
| `lib/clipboard.ts` | 54 | Copies text through the preload's `writeText`, then `navigator.clipboard`, then `execCommand`. | desktop | drop | no — `window.electronAPI.writeText`; navigator; `document` | Both toolkits have clipboard APIs; the fallback chain is a webview workaround. Tests: clipboard.test.ts. |
| `lib/connector-providers-api.ts` | 42 | Built-in connector providers: status, connect and disconnect via /api/mcp/providers. | client | move | no — fetch |  |
| `lib/dev-csp.ts` | 52 | Content-Security-Policy for the Vite dev server. | ui-only | drop | yes | Only ui/vite.config.ts imports it. Tests: dev-csp.test.ts. |
| `lib/dev-gallery.ts` | 11 | Switch for the dev-only logo gallery (`#logos`). | ui-only | drop | yes | Its default argument reads `import.meta.env.DEV`. Tests: dev-gallery.test.ts. |
| `lib/dev-server-url.ts` | 59 | Finds a local dev-server URL in raw terminal output (ANSI codes stripped, the last loopback URL wins). | content | move | yes | Tests: dev-server-url.test.ts, plus property tests in url-properties.test.ts. |
| `lib/directives.ts` | 11 | Neutralises double-bracket directives in text an agent controls (⟦ ⟧ lookalikes). | content | move | yes | Rust twin: `neutralize_directives` in services/dispatch.rs. |
| `lib/drop-guard.ts` | 115 | Keeps drops nothing handles from navigating the webview away from the app. | ui-only | drop | no — DOM drag events | A webview-only problem. Tests: drop-guard.test.ts. |
| `lib/effort.ts` | 20 | Reasoning-effort vocabulary and labels. | viewmodel | move | yes | Tests: effort.test.ts. |
| `lib/element-ref.ts` | 255 | Parses elements picked in the Browser pane, shapes composer chips, writes the element context block; select modes. | viewmodel | move | no — `navigator.clipboard` (in `copyTextSafe`) | The pick payload comes from SELECT_JS in src-tauri. `copyTextSafe` moves to the UI's clipboard. Tests: element-ref.test.ts. |
| `lib/exec-target.ts` | 133 | Where a session's agent runs (host, container, remote), path helpers, branch-list normalisation. | viewmodel | move | yes | Rust twin: services/exec_target.rs. Tests: exec-target.test.ts. |
| `lib/export-chat.ts` | 78 | Exports a session's messages as Markdown or JSON and downloads the file. | content | rewrite | no — Blob; object URL; anchor click | The serialisers move to `content`; the download becomes a native save dialog (`desktop`). |
| `lib/feature-flags.ts` | 15 | Build-time flags (`STUDIO_ENABLED = false`). | viewmodel | move | yes | Becomes a Cargo feature or a const. |
| `lib/fleet-ask.ts` | 85 | Parses Fleet's `[[ASK]]` JSON block into a question card and formats the answer. | content | move | yes | No direct test. |
| `lib/fleet-hub.ts` | 19 | "Pick a folder & run here": creates an agent in the folder and sends it the user's goal. | viewmodel | move | no — fetch via lib/api | Tests: fleet-hub.test.ts. |
| `lib/format.ts` | 86 | Display formatters: elapsed time, money, token counts. | content | move | yes | Tests: format.test.ts (332 lines). |
| `lib/git-api.ts` | 318 | Wrapper for the git/PR bridge (branches, PRs, checks, merge, preflight, recovery…) with no-bridge fallbacks; default PR title and body. | desktop | rewrite | no — `window.electronAPI`; localStorage (auth method) | The implementation is Rust (src-tauri). `defaultPRTitle` and `defaultPRBody` are pure (move). 12 test files. |
| `lib/git-log.ts` | 27 | Console logger for the git pipeline. | ui-only | drop | no — `window` check; console only | A debugging aid from the Electron era; native logs go through tracing. |
| `lib/git-url.ts` | 82 | Normalises a typed clone target into a URL git accepts; extracts owner/repo. | viewmodel | move | yes | Tests: git-url.test.ts, plus property tests. |
| `lib/github-link-api.ts` | 97 | Wrapper for the GitHub link (OAuth) bridge, with fixed no-op fallbacks. | desktop | rewrite | no — `window.electronAPI.github` |  |
| `lib/hook-triggers.ts` | 80 | Canonical hook triggers and each provider's native event names. | viewmodel | move | yes | Rust twin: the backend's `hook_triggers` table. Tests: hook-triggers.test.ts. |
| `lib/keyboard-shortcuts.ts` | 118 | Shortcut registry for /help, and key labels per platform. | viewmodel | move | yes† | † The default `platform` argument calls `getPlatform()` (preload, navigator); pass it explicitly. Tests: keyboard-shortcuts.test.ts. |
| `lib/last-used-session.ts` | 22 | The most recently used real session, for new-session defaults. | viewmodel | move | yes |  |
| `lib/library-api.ts` | 246 | Client for /api/library (prompts, skills, commands, hooks, templates), plus `slugify` and the kind tables. | client | move | no — fetch |  |
| `lib/link-guard.ts` | 41 | Capture-phase click guard that keeps links to other sites out of the app window. | ui-only | drop | no — DOM click events | Tests: link-guard.test.ts. |
| `lib/links.ts` | 87 | Where a link may take the user: another site → system browser, fragment → scroll, same app → nothing. | desktop | rewrite | no — DOM `scrollIntoView`; `window.electronAPI.openExternal` | `linkTarget` is pure (move to viewmodel); `openExternalUrl` → `desktop`. Tests: links.test.ts. |
| `lib/log.ts` | 224 | Renderer logger: console mirror, batched shipping to `electronAPI.appLog`, global error capture, `errorType`. | desktop | drop | no — `window` error events; `window.electronAPI.appLog` | Native UIs log in-process through tracing. Keep `errorType` (ws/send uses it for analytics). Tests: log.test.ts. |
| `lib/mcp-api.ts` | 208 | MCP servers client: list, add, update, delete, probe, config path, OAuth, bundles. | client | move | no — fetch |  |
| `lib/mentions.ts` | 34 | Agent names for @mentions (deduplicated, longest first) and matching at a position. | viewmodel | move | yes | Uses `\p{L}`, which the Rust `regex` crate supports. |
| `lib/model-heal.ts` | 62 | Plans replacing a retired selected model with the provider's default, in the session, the composer and Fleet. | viewmodel | move | yes | Tests: model-heal.test.ts. |
| `lib/model-resolution.ts` | 39 | Resolves a saved model against the available ones (ok, healed, unverified, missing). | viewmodel | move | yes | Tests: model-resolution.test.ts. |
| `lib/onboarding-gate.ts` | 29 | Whether the one-time onboarding intro is done. | viewmodel | move | yes | Tests: onboarding-gate.test.ts. |
| `lib/path-scope.ts` | 63 | Whether a path an agent named lies inside the session's folders, judged from the text alone. | viewmodel | move | yes | Tests: path-scope.test.ts. |
| `lib/permission-modes.ts` | 87 | Maps provider-neutral mode intents from slash commands to a provider's modes. | viewmodel | move | yes | Tests: permission-modes.test.ts. |
| `lib/picker-groups.ts` | 772 | Model picker: static CLI model table, context windows, the picker rail, startup defaults, model chip resolution, Hermes healing. | viewmodel | move | yes | About 250 lines are a static `CLI_MODELS` table that duplicates catalog knowledge. 7 test files (picker-groups.test.ts has 764 lines). |
| `lib/plugin-api.ts` | 196 | Client for /api/plugins and /api/marketplace. | client | move | no — fetch |  |
| `lib/plugin-icon.ts` | 9 | Shows a plugin icon only if it is inlined as `data:image`. | viewmodel | move | yes | The Rust side inlines it (services/plugins/icons.rs). |
| `lib/plugin-scaffolder.ts` | 285 | Validates the Publish form and generates the file map of a new plugin repository. | viewmodel | move | yes | No tests. |
| `lib/plugin-update.ts` | 121 | Plugin update info, the safe-update rule (no new MCP servers, hooks or commands), approval conflicts. | viewmodel | move | yes | Tests: plugin-update.test.ts. |
| `lib/posthog.ts` | 264 | Product analytics: loads posthog-js on opt-in, identify and reset, capture, opt-out. | desktop | rewrite | no — posthog-js; navigator; localStorage; `import.meta.env` | The backend already has a Rust PostHog outbox (services/telemetry/posthog); natively, events go there. 8 test files. |
| `lib/privacy-choice.ts` | 41 | Maps the shell's answer to a privacy choice (or its failure) into an outcome for the UI. | viewmodel | move | yes | Takes the send function as a parameter. |
| `lib/product-events.ts` | 87 | Sends product-analytics events from store changes (navigation, model picks, Fleet steering). | viewmodel | rewrite | no — store subscriptions; posthog |  |
| `lib/product-facts.ts` | 97 | What an analytics event may say about a session or tool (category, provider, model only). | viewmodel | rewrite | no — reads the app and fleet stores | The logic is pure once a session snapshot is passed in. |
| `lib/prompts-api.ts` | 45 | /prompts command: lists prompts; pure filtering and argument resolution. | client | move | no — fetch | Tests: prompts-api.test.ts. |
| `lib/providers-api.ts` | 588 | Provider and agent types, the providers bridge wrapper (keys, logins, Ollama…) and HTTP calls for accounts and health. | desktop | rewrite | no — `window.electronAPI.providers`; fetch | Split it: about 25 IPC methods → `desktop`, about 9 HTTP calls → `client`, about 300 lines of shared types → `viewmodel`. 16 test files. |
| `lib/routers-api.ts` | 111 | Wrapper for the routers bridge (list, connect, test, activate, key preview). | desktop | rewrite | no — `window.electronAPI.routers` | Tests: router-card.test.tsx. |
| `lib/semver.ts` | 40 | Minimal semver comparison for plugin versions. | viewmodel | move | yes | Could become the `semver` crate, but check behaviour first: unparseable input compares as "not greater". |
| `lib/session-config-sync.ts` | 46 | Holds a WS send until an in-flight HTTP PATCH of the same session's model or tool has finished. | client | move | yes | Tests: session-config-sync.test.ts. |
| `lib/session-established.ts` | 73 | Durable flag that a session has left the setup phase (kept in localStorage). | viewmodel | rewrite | no — localStorage | Tests: session-established.test.ts. |
| `lib/session-eviction.ts` | 37 | The ids of visible sessions, and the sweep that drops transcripts that are off screen. | viewmodel | rewrite | no — Zustand (app and chat stores) | `visibleSessionIds` is pure. Tests: session-eviction.test.ts. |
| `lib/session-messages.ts` | 30 | Parses stored message rows (content arrives as JSON text) into chat messages. | client | move | yes | The Rust model is models/message.rs. Tests: session-messages.test.ts. |
| `lib/session-pins.ts` | 58 | Pins that keep transcripts in memory for surfaces other than the chat. | viewmodel | rewrite | no — React hooks | Tests: session-pins.test.ts. |
| `lib/session-titles.ts` | 38 | Takes the name an agent gives itself in its intro and renames the session (neutralised). | viewmodel | rewrite | no — fetch; Zustand (app and chat stores) | `introNameFrom` is pure. Tests: session-titles.test.ts. |
| `lib/shiki.ts` | 122 | Shiki singleton, file extension → language map, highlighting to HTML or to per-line HTML. | content | rewrite | yes | Rust needs another highlighter (syntect or tree-sitter-highlight), so compare tokens and colours, not HTML. `langFromPath` moves as is. |
| `lib/sidebar-dnd.ts` | 66 | Plans a session drag-and-drop in the sidebar (same workspace only; pin and unpin). | viewmodel | move | yes | Tests: sidebar-dnd.test.ts. |
| `lib/slash-commands.ts` | 331 | Slash-command registry (Fleet commands and each agent's session commands) and the commands available in a context. | viewmodel | move | yes | Tests: slash-commands.test.ts. |
| `lib/studio-api.ts` | 47 | Studio (image and video generation) client. | client | move | no — fetch | Studio is off (`STUDIO_ENABLED = false`): port it only if Studio ships. Tests: studio-api.test.ts. |
| `lib/studio-tools.ts` | 33 | List of Studio tools (Higgsfield). | viewmodel | move | yes | Studio is off. Tests: studio-tools.test.ts. |
| `lib/themes.ts` | 121 | Colour theme catalogue: id, name, light or dark, swatch colours. | viewmodel | move | yes | The real palettes are in globals.css. One shared token file could feed CSS, SwiftUI and GPUI. |
| `lib/tool-names.ts` | 27 | Friendly display names for raw tool ids (`mcp__server__tool`). | content | move | yes |  |
| `lib/tool-results.ts` | 71 | Attaches the tool results found in user messages to the assistant message that made the calls. | viewmodel | move | yes | Its WeakMap memo is a React render optimisation. Tests: tool-results.test.ts. |
| `lib/utils.ts` | 112 | `cn()` class merge, platform detection, `folderName`, `safeExternalUrl`, `truncateMid`. | content | rewrite | no — `window.electronAPI.platform`; navigator | Split it: `cn` stays in React; `getPlatform` → `cfg!(target_os)`; `safeExternalUrl` (property-tested), `folderName` and `truncateMid` → `content` (move). |
| `lib/voice-api.ts` | 91 | Wrapper for the voice bridge (engines, devices, models, transcription results) with no-op fallbacks. | desktop | rewrite | no — `window.electronAPI.voice` | The implementation is Rust (src-tauri shell/voice). |

#### `lib/api/` (16 files, 1,544 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `lib/api/account.ts` | 37 | Account reads and settings: per-provider auth rows, bulk stats, budget limit, folder picker via /api/fs/pick. | client | move | no — fetch |  |
| `lib/api/catalog.ts` | 145 | Model catalog (/api/models), revalidation against the remote catalog, models discovered per agent or provider. | client | move | no — fetch |  |
| `lib/api/client.ts` | 106 | `apiFetch` (bearer token, one forced refresh, sign-out on a second 401), `backendFetch` (API token only), `errorDetail`, `clearToken`. | client | move | no — fetch; `window.fleetify`; localStorage | The relative `/api` base relies on the webview's origin; natively the client needs the backend URL. The localStorage sweep in `clearToken` only exists in the webview. |
| `lib/api/docker.ts` | 86 | Docker for the Container tab: daemon status, containers, images, folders, compose scaffold, agent probe. | client | move | no — fetch |  |
| `lib/api/enhance.ts` | 52 | Prompt enhancement over HTTP (Fleet's rewrite on send). | client | move | no — fetch | The Enhance button uses the socket path instead (services/ws/enhance.ts). Both are in use. |
| `lib/api/fleet.ts` | 297 | Fleet calls: FLEET.md rules, agent mode, follow-ups, Ask Fleet, plan and delegate, batches, reply analysis, user memory. | client | move | no — fetch | Some builds don't have these Fleet features (gated by server-features). Tests: delegate-fleet.test.ts (imports through lib/api). |
| `lib/api/history.ts` | 40 | Sessions the CLIs recorded themselves (Claude Code, Codex), for import. | client | move | no — fetch |  |
| `lib/api/memory.ts` | 65 | Per-session memory notes: list, add, edit, delete. | client | move | no — fetch |  |
| `lib/api/preload.ts` | 70 | Type declarations of the shell's `window.fleetify` bridge and the updater status. | desktop | drop | yes | Types only. The Rust originals are in src-tauri/src/shell (updater.rs, auth.rs); the desktop crate exposes them directly. |
| `lib/api/repos.ts` | 92 | GitHub repos for the Git tab (listed by the shell: gh CLI first, then OAuth), clone, remote branches, access check. | client | move | no — fetch; `window.electronAPI.github` | The repo list is a `desktop` call; the rest is HTTP. |
| `lib/api/routing.ts` | 59 | The model each routing role uses, and the routing summary. | client | move | no — fetch |  |
| `lib/api/scan.ts` | 67 | Provider scan (which CLI agents and keys are installed and signed in) and the Python runtime check. | client | move | no — fetch; `window.electronAPI.checkPythonRuntime` | The Python check is a `desktop` call. Tests: api-scan-providers.test.ts (imports through lib/api). |
| `lib/api/session-info.ts` | 93 | Session detail card, activity feed, touched files, project file search. | client | move | no — fetch |  |
| `lib/api/sessions.ts` | 241 | Session CRUD and lifecycle (create, spawn, fork, stop, restart, reset, archive), stored messages, rules, worktree next round. | client | move | no — fetch |  |
| `lib/api/sockets.ts` | 39 | Builds the /ws/sessions URL with the access token and API token; also the legacy per-session chat socket. | client | move | no — WebSocket; `window.location`; `window.fleetify` | `createChatWebSocket` is no longer used: drop it. |
| `lib/api/ssh.ts` | 55 | SSH targets for the Remote tab: test, list a remote folder, known hosts. | client | move | no — fetch |  |

#### `lib/features/` (2 files, 183 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `lib/features/personas.ts` | 69 | The ready-made agent roles from GET /api/personas, kept in a store. | viewmodel | rewrite | no — Zustand; fetch | Tests: server-features.test.ts and 2 component tests. |
| `lib/features/server-features.ts` | 114 | Which optional backend features exist (GET /api/features): present unless explicitly false; store and hooks. | viewmodel | rewrite | no — Zustand; fetch | `parseServerFeatures` and `parseFleetPlan` are pure (move). 6 test files. |

#### `stores/` (16 files, 5,671 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `stores/agent-scan-store.ts` | 108 | Store of the CLI agent scan (installed, signed in), refreshed when the window regains focus. | viewmodel | rewrite | no — Zustand; fetch; `window` focus | Tests: agent-scan-store.test.ts. |
| `stores/app-store.ts` | 1268 | App UI state: sessions, active session, workspace views and split panes, sidebar and right panel, composer and draft flows, UI preferences in localStorage. | viewmodel | rewrite | no — Zustand; localStorage; `window.electronAPI.getConfig`; fetch; ws-manager | `openComposer` (~160 lines) holds the provider and model default resolution. 35 test files touch it. |
| `stores/chat-store.ts` | 1598 | Per-session chat state and its reducers: messages, streaming text and thinking, `contentSoFar`, finalisation, prompt cards, process log, sub-agent tasks, dispatch previews, compaction and container pills. | viewmodel | move | no — Zustand | M3. The reducers port one for one. `typeOutAssistantMessage` (a `setInterval` typewriter) is ui-only. |
| `stores/cli-login-store.ts` | 351 | CLI sign-ins in progress, per agent and account: start (hidden PTY), read the output, submit a code, cancel; shared by every surface. | viewmodel | rewrite | no — Zustand; `window.electronAPI` PTY; timers | Tests: cli-login-store.test.ts. |
| `stores/composer-chat-key.ts` | 13 | Fixed chat key for messages shown while composing. | viewmodel | move | yes |  |
| `stores/dev-server-store.ts` | 70 | Dev-server URL per working directory, from the tail of PTY output or a manual loopback URL. | viewmodel | move | no — Zustand | Tests: dev-server-store.test.ts. |
| `stores/discovered-models-store.ts` | 275 | App-wide cache of discovered model catalogs: hydrate, live discovery, remote catalog probe and revalidation, Fleet default reconcile, healing. | viewmodel | rewrite | no — Zustand; fetch; `window.electronAPI` getConfig/setConfig | Tests: discovered-models-store.test.ts. |
| `stores/fleet-store.ts` | 567 | Fleet co-pilot state: per-session and global mode, decision queue, reports, cost caps, auto-chain counter, active batch; saved to localStorage. | viewmodel | rewrite | no — Zustand; localStorage | Tests: fleet-store.test.ts. |
| `stores/library-store.ts` | 58 | Store of the user's library items, on top of library-api. | viewmodel | move | no — Zustand; fetch |  |
| `stores/mcp-store.ts` | 95 | Store of MCP servers on top of mcp-api: fetch, probe, add, edit, remove. | viewmodel | move | no — Zustand; fetch | Sorts with `localeCompare`. |
| `stores/metrics-store.ts` | 130 | Agent performance metrics from GET /api/metrics while the map is open; carries running turns forward between reads. | viewmodel | rewrite | no — React; Zustand; fetch; `document` visibility | `liveNow` is pure. |
| `stores/plugin-store.ts` | 325 | Plugins: installs, sources, catalog query, install, uninstall, scopes, update reviews, the auto-update sweep. | viewmodel | rewrite | no — Zustand; fetch; refreshes mcp-store | `catalogEntryFor`, `installFor` and `updatesFor` are pure. Tests: plugin-update-sweep.test.ts and 4 component tests. |
| `stores/pr-store.ts` | 120 | Open PRs across the repo: reconciled by polling, optimistic create and merge. | viewmodel | rewrite | no — React; Zustand; git IPC; setInterval | `openPrs`, `setPrs`, `upsertPr` and `removePr` are pure (move). Tests: pr-store.test.ts. |
| `stores/theme-store.ts` | 146 | Light, dark or system mode and the colour theme: applied to `<html>`, saved, follows the OS colour scheme. | viewmodel | rewrite | no — Zustand; `document`; matchMedia; localStorage | The mode and theme state go to `viewmodel`; applying it and watching the OS appearance go to each UI. Tests: theme-store.test.ts. |
| `stores/update-store.ts` | 136 | The in-app updater's status from the shell: init, follow its events, check now, restart to update. | desktop | rewrite | no — Zustand; `window.fleetify` updater | Tests: update-store.test.ts. |
| `stores/usage-store.ts` | 411 | Billing and plan usage windows per account, routed turns, env, turn stats, live activity, context fill. | viewmodel | rewrite | no — Zustand; localStorage; fetch | About 20 exported pure helpers port one for one (routedOf, envOf, turnOf, took, liveOf, windowLabel, resetsIn, tightest, lineOfUse, fleetUse, contextLevel…). `resetsIn` uses `toLocaleString`. Tests: usage-store.test.ts. |

#### `services/` (3 files, 1,670 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `services/routines-runtime.ts` | 590 | Routine scheduler: catalogue in localStorage, a 30 s tick, next-fire times, creates sessions and sends prompts over the socket, records runs. | viewmodel | rewrite | no — localStorage; timers; fetch; ws-manager; stores | Its own header says it belongs in a backend cron. `nextFireAt`, `lastNRuns` and `successRate` are pure. Tested only through run-detail-view.test.tsx. |
| `services/ws-manager.ts` | 939 | Multiplexed WebSocket manager: one socket for every session, its state, dispatch of each frame to ~49 handlers, the enhance mode that swallows frames. | client | rewrite | no — WebSocket; Zustand stores | M3. Mixes transport state with per-session view state: split between `client` and `viewmodel`. |
| `services/ws-resume.ts` | 141 | Log position per session (`SeqTracker`: apply, duplicate or gap) and unconfirmed commands with ids and expiry (`PendingCommands`); TTL constants. | client | move | yes | M3. No direct tests. |

#### `services/ws/` (9 files, 1,471 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `services/ws/attach.ts` | 182 | Routes frames by session id, drops duplicates by seq, decides what an attach does (resumed, turn in flight, send pending, stale), merges a reloaded transcript. | client | move | no — chat store; fetch; `window.fleetify` | M3. |
| `services/ws/buffers.ts` | 155 | Per-session buffers for text, thinking, sub-agent and citation deltas, flushed to the chat store once per animation frame (32 KB cap). | viewmodel | rewrite | no — requestAnimationFrame; chat store | M3. Behaviour to keep: the flushes before tool_start, tool_end and status. The animation-frame cadence becomes the native frame tick. |
| `services/ws/commands.ts` | 171 | Command acknowledgements (accepted, rejected, cancelled), expiry probes, prompt_resolved, runtime_state, prompt digests. | client | move | no — chat and app stores | M3. |
| `services/ws/controls.ts` | 184 | Answers to permission, question and plan cards; model and config switches; auth codes; stop; disconnect; isStreaming. | client | move | no — chat and app stores; analytics; demo hooks | M3. |
| `services/ws/enhance.ts` | 77 | Prompt enhancement over the socket: marked send, buffered rewrite, 30 s timeout. | client | move | yes† | M3. † Imports only a constant from ws/support.ts (which touches stores); everything else goes through the `WSManager` it is given. |
| `services/ws/resume.ts` | 93 | Refreshes the mirror after a terminal writes, waits for streaming to end, resends prompts after a sign-in. | client | move | no — fetch; chat and cli-login stores; timers | M3. Tests: ws-terminal-sessions.test.ts, ws-login-required.test.ts. |
| `services/ws/send.ts` | 208 | The user's send (optimistic bubble, analytics, waits for the config PATCH and the previous turn, cancelled by Stop) and the internal send. | client | rewrite | no — chat store; analytics; demo hooks | M3. Mixes the optimistic bubble (`viewmodel`) with the command (`client`): split it. |
| `services/ws/socket.ts` | 216 | The shared socket: open, subscribe with the resume map, resend unconfirmed commands on open, backoff with jitter, grace timer, idle reaper. | client | move | no — WebSocket; reads the app and chat stores | M3. The store reads are queries only; an injected interface can replace them. |
| `services/ws/support.ts` | 185 | Shared constants and notices, refusal text, transcript merge helpers (`keepOlderPages`, `keepRendererOnly`), the analytics loader. | viewmodel | move | no — chat and app stores (`addNotice`, `showsTranscript`) | M3. `keepOlderPages` and `keepRendererOnly` are pure; ws-terminal-sessions.test.ts covers them. |

#### `services/ws/events/` (8 files, 1,426 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `services/ws/events/compaction.ts` | 143 | Container-setup and compaction frames: progress, status, the compacted transcript. | viewmodel | move | no — chat and usage stores | M3. |
| `services/ws/events/fleet-dispatch.ts` | 305 | Fleet dispatch frames: ack (pending card, sub-agent mirror, 10-minute orphan timer, subscribes the target), spawn form, progress, live stream. | viewmodel | move | no — chat and app stores; timers | M3. |
| `services/ws/events/fleet-results.ts` | 207 | Incoming dispatch, injected agent history and results, dispatch result (with artifacts), agent stopped, restarted or reporting. | viewmodel | move | no — chat and app stores | M3. |
| `services/ws/events/prompts.ts` | 141 | Permission requests (tool, agentic, dispatch), Cursor questions and plans, AskUserQuestion → prompt cards. | viewmodel | move | no — chat and app stores | M3. Tests: ws-permission-request.test.ts. |
| `services/ws/events/session-auth.ts` | 164 | auth_required, login_required (one retry), external_open (the message goes back to the composer), transcript_imported, error (auth retry, stale-session drop). | viewmodel | move | no — chat store; closes the socket | M3. Tests: ws-login-required.test.ts, ws-terminal-sessions.test.ts. |
| `services/ws/events/stream.ts` | 193 | init, live model and slash-command catalogs, text and thinking deltas (buffered), citations and search results, finalising on status:done. | viewmodel | move | no — chat and usage stores; requestAnimationFrame | M3. |
| `services/ws/events/tools.ts` | 189 | Tool start, update and end, and the sub-agent lifecycle, into content blocks, the process log and sub-agent tasks. | viewmodel | move | no — chat, app and usage stores | M3. |
| `services/ws/events/usage.ts` | 84 | env, turn stats, live activity, routed, context fill, usage windows, cost (finalises the reply or attaches to the last one). | viewmodel | move | no — usage, app and chat stores | M3. |

#### `hooks/` (13 files, 1,821 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `hooks/use-escape-to-stop.ts` | 173 | Escape-key ownership across modals, popovers, fields and cards (claim flags, on-screen checks), and Escape to stop the chat. | ui-only | stay | no — React; DOM (computed style, querySelector, KeyboardEvent) | Each native UI rebuilds the priority rules with its own responder chain. 8 test files describe them. |
| `hooks/use-github-identity.ts` | 337 | One GitHub identity for Settings: merges the OAuth link and gh CLI paths, remembers the last method, has a master switch. | viewmodel | rewrite | no — React; localStorage; `window.electronAPI.github` | Tests: use-github-identity.test.tsx. |
| `hooks/use-hover-intent.ts` | 52 | Hover-intent open and close delays across an anchor and its popup. | ui-only | stay | no — React | Tests: use-hover-intent.test.ts. |
| `hooks/use-keyboard-shortcuts.ts` | 328 | Global keyboard bindings (switch agent, open panes, new session, archive, stop, git actions…) and what each does. | viewmodel | rewrite | no — React; KeyboardEvent; stores; ws-manager; git IPC | The binding table becomes viewmodel commands; key matching moves to each UI. A test keeps it in step with lib/keyboard-shortcuts.ts. |
| `hooks/use-mark-viewed.ts` | 22 | Tells the backend the first time a terminal-linked row is shown. | viewmodel | rewrite | no — React; fetch via lib/cli-sessions | Tests: use-mark-viewed.test.tsx. |
| `hooks/use-pr-status.ts` | 36 | Polls a worktree's PR status every 30 s (skipped while hidden). | viewmodel | rewrite | no — React; `document.hidden`; git IPC | No direct test. |
| `hooks/use-provider-health.ts` | 260 | Health of the Settings → Models tiles: Ollama scan, connection tests in parallel, install substates. | viewmodel | rewrite | no — React; fetch; `window.electronAPI.providers` | Tests: use-provider-health.test.tsx and 2 card tests. |
| `hooks/use-providers-config.ts` | 146 | Shared provider tiles (a module-level Zustand store) with refresh and mutations. | viewmodel | rewrite | no — React; Zustand; providers IPC and HTTP | Tests: use-providers-config.test.tsx. |
| `hooks/use-router-config.ts` | 72 | Shared router tiles and master toggle (a module-level Zustand store). | viewmodel | rewrite | no — React; Zustand; routers IPC |  |
| `hooks/use-session-git-context.ts` | 58 | Polls the working branch and the live uncommitted diff stat of a session's folder. | viewmodel | rewrite | no — React; `document.hidden`; `window.electronAPI` | Tests: use-session-git-context.test.ts. |
| `hooks/use-session-routing.ts` | 51 | Fetches a session's routing pin for a header chip. | ui-only | drop | no — React; fetch | Nothing imports it: dead code. |
| `hooks/use-typewriter.ts` | 49 | Reveals streaming text a chunk per animation frame, catching up when it falls behind. | ui-only | stay | no — React; requestAnimationFrame |  |
| `hooks/use-voice-dictation.ts` | 237 | Voice dictation: preferences (localStorage plus a change event), readiness, start and stop recording through the Rust voice bridge. | desktop | rewrite | no — React; localStorage; CustomEvent; voice IPC | Capture and transcription already run in Rust (cpal, src-tauri shell/voice). Tests: use-voice-ready.test.tsx. |

#### `components/chat/` (2 files, 51 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/chat/fleet-mode-meta.ts` | 10 | Label, colour and hint for each Fleet co-pilot mode (manual, refine-only, copilot, auto). | viewmodel | move | yes | Colours are CSS variables: labels and hints move, colour tokens map per UI. |
| `components/chat/landing-layout.ts` | 41 | Decides whether the chat surface renders centred (landing) or docked. | viewmodel | move | yes | Tests: landing-layout.test.ts. |

#### `components/chat/message/` (2 files, 180 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/chat/message/directive-text.ts` | 127 | Strips Fleet directives, context blocks, routing prefixes and partial directives (while streaming) from message text. | content | move | yes | Patterns are the backend's (services/dispatch.rs). Used by the markdown, assistant, streaming and stats renderers. No direct test. |
| `components/chat/message/shiki-hooks.ts` | 53 | React hooks that run Shiki (whole block or per line) and strip Shiki's `<pre><code>` wrapper. | ui-only | stay | no — React hooks; reads `document` for dark mode | Native UIs ask the `content` highlighter for tokens instead. `stripShikiWrapper` only makes sense for Shiki HTML. |

#### `components/dashboard/fleet-panel/` (2 files, 106 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/dashboard/fleet-panel/fleet-stats.ts` | 56 | Headline counts for the Fleet panel (active, idle, waiting in a terminal), each session counted once. | viewmodel | move | yes† | † Imports only the pure `externalStatusCell` from lib/cli-sessions.ts, which also makes fetch calls. Tests: fleet-stats.test.ts. |
| `components/dashboard/fleet-panel/working-time.ts` | 50 | Active working time of a session: sums the gaps between activity events, drops idle gaps, formats the result. | viewmodel | move | yes | Tests: working-time.test.ts. |

#### `components/dashboard/fleet-panel/hooks/` (2 files, 169 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/dashboard/fleet-panel/hooks/use-fleet-data.ts` | 137 | Polls each agent's activity and memory every 5 s (paused while hidden) and merges them into fleet-wide feeds. | viewmodel | rewrite | no — React; `document` visibility; fetch via lib/api | Fans out on the client because the backend has no `/fleet` aggregate route. A backend aggregate would replace this. |
| `components/dashboard/fleet-panel/hooks/use-routing-summary.ts` | 32 | Polls GET /api/routing/summary every 5 s, paused while hidden. | viewmodel | rewrite | no — React; `document` visibility; fetch | Tests: use-routing-summary.test.tsx. |

#### `components/fleet/` (10 files, 1,281 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/fleet/camera-flight.ts` | 69 | Camera flights: van Wijk–Nuij smooth zoom path (a port of d3's interpolateZoom), nudges, easing, duration bounds, stepping. | viewmodel | move | yes | M3. Tested in camera-policy.test.ts (2 cases). Uses exp, log and cosh: compare with a tolerance, not bit for bit. |
| `components/fleet/camera-policy.ts` | 202 | Pure state machine that decides when Fleet's camera moves on its own, and where (event × context → new state + command). | viewmodel | move | yes | M3. Tests: camera-policy.test.ts (16 cases). |
| `components/fleet/card-timeline.ts` | 77 | Builds a session card's turn tree (asks → steps → replies) from saved messages, with the live process log laid over them. | viewmodel | move | yes | Tests: card-timeline.test.ts. |
| `components/fleet/demo-fleet.ts` | 222 | Dev-only fake fleet: timer-driven fake agents written into the chat and usage stores. | ui-only | drop | no — Zustand; `window` timers; writes the chat and usage stores | Its palette command only exists when `import.meta.env.DEV` is true. The port must remove the `isDemo()` short-circuits in ws/send.ts and ws/controls.ts. Judgement call: a native design fixture could replace it. |
| `components/fleet/dive-store.ts` | 18 | Which agent the Fleet map has dived into, and whether its history is loading. | viewmodel | move | no — Zustand | Only the container changes. |
| `components/fleet/fleet-commands.ts` | 104 | Fleet's commands without a screen: palette scoring and matching, session matching, the activity feed built from agent events. | viewmodel | move | yes | Tests: fleet-commands.test.ts. |
| `components/fleet/fleet-look.ts` | 63 | Saved choices of map look, island style and camera mode; applies the look as a data attribute on `<html>`. | viewmodel | rewrite | no — Zustand; localStorage; `document` data attribute | Judgement call: the preference values don't depend on a toolkit (camera mode feeds the camera policy), but each UI draws the looks itself. |
| `components/fleet/fleet-nav.ts` | 66 | Keyboard walk over Fleet's tree: up and down within a side, left and right across the hub. | viewmodel | move | yes | Tests: fleet-nav.test.ts. |
| `components/fleet/fleet-text.ts` | 75 | Text for one-line summaries: markdown marks removed, a reply's gist, model ids and tool calls in words, control characters dropped from queries. | content | move | yes | M3. Tests: fleet-text.test.ts (6 cases). `modelName` uses a lookahead `(?=$\|-)`, which the Rust `regex` crate doesn't support: use fancy-regex or plain code. Depends on `CLI_MODEL_LABELS` (lib/picker-groups.ts). |
| `components/fleet/roots-layout.ts` | 385 | Fleet map layout: node states, one column per project with folding, spilling into extra stacks, stack sizing, branch placement around the hub that stays stable across updates (`keep`). | viewmodel | move | yes | M3. Tests: roots-layout.test.ts (25 cases); `spillColumns` and `stackRows` are untested. Its `localeCompare` tie-breaks need collation parity. |

#### `components/git/` (2 files, 124 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/git/merge-gate.ts` | 91 | Whether the Merge button is clickable and why, from GitHub's `mergeStateStatus` and the check states. | viewmodel | move | yes | Tests: merge-gate.test.ts. |
| `components/git/rerun-overlay.ts` | 33 | Shows re-run failing checks as pending right away, until the next status poll. | viewmodel | move | yes | Tests: rerun-overlay.test.ts. |

#### `components/onboarding/` (4 files, 187 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/onboarding/dashboard-sync-question.ts` | 56 | The dashboard-sync question, word for word, shared by onboarding and the notice; reads the saved cloud choice. | viewmodel | move | no — `window.electronAPI.telemetryGetConfig` | Copy text plus one desktop read (`readCloudChoice` → `desktop`). |
| `components/onboarding/provider-install-state.ts` | 67 | Maps catalog provider ids to scan keys and decides whether a CLI agent counts as installed. | viewmodel | move | yes | Mirrors the `CATALOG` ids in routers/providers.rs. Tests: provider-install-state.test.ts. |
| `components/onboarding/provider-selection.ts` | 25 | Turns the onboarding provider selection into the `setConnectedBulk` payload. | viewmodel | move | yes | Tests: provider-selection.test.ts. |
| `components/onboarding/sign-in-check.ts` | 39 | Onboarding verify step: runs live model discovery for agents whose credential files can outlive the sign-in, then rescans. | viewmodel | move | no — fetch via lib/api; timers | Calls the `client`. Tests: sign-in-check.test.ts. |

#### `components/settings/general/` (1 file, 128 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/settings/general/_config.ts` | 128 | Read-merge-write of fleet.config.json for the General settings cards, plus a React hook. | desktop | rewrite | no — React; `window.electronAPI` getConfig/setConfig | Rule to keep: merge into the config as it is when saving, so cards don't undo each other. Tests: _config.test.ts. |

#### `components/workspace/` (4 files, 76 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/workspace/pane-close-context.ts` | 14 | React context that lets a workspace view close itself. | ui-only | stay | no — React |  |
| `components/workspace/typography.ts` | 9 | Font stacks shared by the workspace panes. | ui-only | stay | yes |  |
| `components/workspace/use-active-cwd.ts` | 24 | Hook that resolves a pane's working directory: the pane's session or the active one; its worktree, else its project. | viewmodel | rewrite | no — React context; Zustand (app-store) | A small selector; becomes a viewmodel getter. |
| `components/workspace/view-gate.ts` | 29 | Which workspace views can be picked before a real session exists. | viewmodel | move | yes | Tests: view-gate.test.ts. |

#### `components/workspace/panes/` (2 files, 442 lines)

| File | Lines | Purpose | Target | Status | Pure? | Notes |
|---|--:|---|---|---|---|---|
| `components/workspace/panes/editor-setup.ts` | 358 | CodeMirror setup for the file pane: language by file extension, theme, keymaps, search, save. | ui-only | stay | no — CodeMirror (dynamic imports); DOM | Its extension → language map duplicates `langFromPath` in lib/shiki.ts; one shared `content` function could serve both. |
| `components/workspace/panes/fs-api.ts` | 84 | Workspace calls to the file and git routes (list, read, save, status, diff), plus entry sorting and equality. | client | move | no — fetch via lib/api | `sortEntries` and `entriesEqual` are pure; `sortEntries` uses `localeCompare`. |

### 3.2 Milestone M3 reference modules

#### 3.2.1 WebSocket client: `services/ws-manager.ts`, `services/ws-resume.ts`, `services/ws/*`

3,977 lines across 20 files. `WSManager` (`ws-manager.ts`) is a class whose methods are one-line forwards to functions in `services/ws/*.ts`. Each of those takes the manager as its first argument; the files were split out of one class.

| File | Lines | Role | Target |
|---|--:|---|---|
| `ws-manager.ts` | 939 | State fields, public API, `handleEvent` (frame → handler) | client (split) |
| `ws-resume.ts` | 141 | `SeqTracker`, `PendingCommands`, TTL constants (pure) | client |
| `ws/socket.ts` | 216 | Open the socket, subscribe, resend, back off, grace, idle reaper | client |
| `ws/attach.ts` | 182 | Route frames by session, drop duplicates by `seq`, decide what an attach does, reload the transcript | client |
| `ws/commands.ts` | 171 | Command acknowledgements, expiry probes, prompt digests, `prompt_resolved`, `runtime_state` | client |
| `ws/send.ts` | 208 | User send and internal send | client (split) |
| `ws/controls.ts` | 184 | Answers to prompts, model and config switches, auth code, stop, disconnect | client |
| `ws/enhance.ts` | 77 | Prompt rewrite over the socket | client |
| `ws/resume.ts` | 93 | Mirror refresh, waiting for streaming to end, resending after sign-in | client |
| `ws/support.ts` | 185 | Constants, notices, refusal text, transcript merge helpers | viewmodel |
| `ws/buffers.ts` | 155 | Coalesces deltas once per animation frame | viewmodel |
| `ws/events/*.ts` (8 files) | 1,426 | One function per server frame type: applies it to the stores | viewmodel |

**Inputs**

- Server frames on `ws(s)://<host>/ws/sessions?token=<access token>&api_token=<per-run token>` (`lib/api/sockets.ts`). There is one socket for every session; each frame carries `session_id` and, when it comes from the session's event log, `seq`.
  - 7 runtime frames, handled first: `init` (in its attach form, with `epoch`/`seq`/`state`/`resumed`/`turn`), `resync`, `command_accepted`, `command_rejected`, `send_cancelled`, `prompt_resolved`, `runtime_state`.
  - 49 session and turn frame types:
    - stream: `init`, `available_models_update`, `slash_commands_update`, `message_delta`, `thinking`, `citation`, `search_result`, `status`;
    - tools: `tool_start`, `tool_update`, `tool_end`, `subagent_start`, `subagent_progress`, `subagent_end`;
    - usage: `env`, `turn_stats`, `live`, `routed`, `context`, `usage`, `cost`;
    - Fleet: `dispatch_ack`, `spawn_form`, `dispatch_progress`, `dispatch_stream`, `dispatch_incoming`, `agent_context_injected`, `agent_results_injected`, `dispatch_result`, `agent_stopped`, `agent_restarted`, `agent_report`;
    - prompts: `tool_permission_request`, `cursor_ask_question`, `cursor_create_plan`, `ask_user_question`, `permission_request`, `dispatch_permission_request`, `dispatch_permission_resolved`;
    - container and compaction: `container_setup`, `container_setup_done`, `compaction_progress`, `compaction_status`, `compaction_done`;
    - session: `auth_required`, `login_required`, `external_open`, `transcript_imported`, `error`.

    Plus `enhance_done` in enhance mode, and the connection-level `Unauthorized` error and pong.
  - The typed schema is `ui/src/types/chat/ws*.ts` (about 700 lines). The backend builds these frames as untyped `serde_json::Value`s (`crates/fleetify-session-runtime/src/wire.rs`, `crates/fleetify-backend/src/routers/chat_conn.rs`), so no typed Rust enum exists to reuse.
- Calls from the UI:
  - `send`, `sendInternal`, `abort`, `enhance`;
  - `sendPermissionResponse`, `sendQuestionResponse`, `sendAskQuestionResponse`, `sendPlanResponse`;
  - `switchModel`, `switchConfig`, `sendAuthCode`;
  - `ensureConnected`, `reattach`, `disconnect`, `isStreaming`, `refreshMirror`.
- Tokens: the access token from `window.fleetify.getAccessToken({force?})`, the per-run API token from `lib/api-token.ts`.

**Outputs**

- Client frames:
  - `subscribe {session_ids, resume?: {sid: {epoch, seq}}}` and `unsubscribe {session_ids}`;
  - commands stamped with `command_id` and `expires_at`: `send {message, images?, fleet_turn?, resumed?}`, `abort`, `permission_response {id, approved, always, digest?, always_key?}`, `cursor_question_response`, `ask_user_question_response`, `cursor_plan_response` (each `{id, …, digest?}`), `model_switch`, `config_switch`, `auth_code`.
- Writes into `chat-store` (most of it), `usage-store` (env, turns, live, routed, context, usage) and `app-store` (session status, auto-opening the tasks and process panes, `updateSession`).
- HTTP `fetchMessages(sid, {limit: 50})` for transcript reloads.
- PostHog events, loaded lazily: `message_sent`, `message_error`, `permission_answered`, `turn_stopped`.

**State** (fields of `WSManager`)

- Transport: `socket`, `connectPromise`, `subscribed`, `reconnectAttempts`, `reconnectTimer`, `graceTimer`, `lastActivity`, `idleReaperHandle`, `lastAuthRetryAt`.
- Resume: `tracker: SeqTracker`, `staleViews`, `transcriptReloads` and `reloadCount`, `mirrorRefreshes`.
- Commands: `pending: PendingCommands`, `probes`, `unconfirmedSends`, `awaitedSends`, `stopCount`, `digests` (prompt id → digest and always-allow key).
- View buffers: `deltaBuffers`/`deltaTimers`, `thinkingBuffers`/`thinkingTimers`/`thinkingStarts`, `auxBuffers`/`auxTimers` (keys `sid::taskOrTarget::subtext|subthink|preview-text|preview-think`), `citationBuffers`, `_orphanTimers` (10-minute guard on dispatches).
- Enhance and sign-in resume: `enhancePending`, `pendingLoginPrompt`, `loginRetried`, `watchingSignIns`.
- Module-level: `lastSends` in `ws/support.ts` (the last optimistic bubble per session, used when a send is refused).

**Rules a port must keep**

1. **Sequence numbers** (`SeqTracker.accept`): a frame without `seq` is applied. A session with no position applies everything. `seq ≤ pos` → duplicate (dropped). `seq > pos+1` → gap. `handleSharedEvent` applies a gap anyway and moves the position, because the log numbers records that produce no frame. Attach frames (`init` with `epoch`, `resync`) set the position instead.
2. **Attach decision table** (`onAttach`, 5 branches):
   - resumed: reload only if the view was stale, deferred while a turn runs;
   - turn in flight: reset the view, reload the transcript without the turn's own rows (`meta.assistant_message_id`, `exchange_message_ids`), streaming on;
   - send unconfirmed: keep the bubble, and if a position existed, clear the prompt cards and reload;
   - had a position or was streaming: reset and reload;
   - otherwise: nothing.
3. **Commands**: a send is valid for 600 s (`SEND_TTL_MS`), other commands for 30 s (`CONTROL_TTL_MS`), an enhance until 30 s after it was asked. When a socket opens, `pending.due(now)` runs:
   - an expired `send` or `abort` is written once more as a probe; the backend answers "duplicate" or refuses it as expired;
   - an expired answer makes its session start afresh (`forgetPosition`); other expired commands are dropped;
   - then every subscription is renewed with its resume map, and the unconfirmed commands are written again in their original order (the probes first).
4. **Rejections**: `command_rejected` maps `reason` to the notices `SEND_EXPIRED`, `SEND_EMPTY` or `SEND_REFUSED`, or `STOP_EXPIRED`/`STOP_REFUSED`. A rejected Stop re-attaches the session unless it was a probe; a rejected answer re-attaches it unless the reason is `unknown_prompt`. `send_cancelled` → `SEND_CANCELLED`.
5. **Reconnect**: only while there are subscriptions. Delay = `min(1500·2^attempt, 30000)`, with jitter in `[base/2, base]`. One timer at a time; the counter resets on open. A 30 s grace (`RECONNECT_GRACE_MS`) keeps streaming views on screen without a socket, then `endStreamingViews` clears them, forgets their positions and marks them stale.
6. **Idle reaper**: every 60 s it unsubscribes sessions idle for 5 minutes or more, except the active session, a streaming one, or a dispatch target. It stops when nothing is subscribed.
7. **Auth**: at most one forced token refresh per 30 s, then the socket closes and reconnects with the new token.
8. **Delta coalescing**: one store write per session per animation frame, or at once past 32 KB. To keep blocks in order:
   - buffered text is flushed before `tool_start`, `tool_end`, `status: done`, `cost`, `error`, `auth_required`, `login_required` and a Stop;
   - thinking is committed as a block at `tool_start`, `status: done` and `cost`;
   - a closing socket flushes every buffer.
9. **Enhance mode**: while an enhance is pending, `message_delta` goes to the enhance buffer. `enhance_done` and `status: done` finish it; `error` and `external_open` reject it; every other frame is dropped.
10. **Send**: draws an optimistic bubble at once (a fixed id for `/compact`). It then waits for any in-flight config PATCH (`session-config-sync`) and for the previous turn to end (polls every 100 ms, gives up after 5 minutes). A Stop during the wait cancels it. Only then does it reset the content, turn streaming on and write the command.

**Dependencies**: `chat-store`, `usage-store`, `app-store`, `cli-login-store`; `lib/api` (`createSessionsWebSocket`, `fetchMessages`); `lib/session-messages`; `lib/product-facts`; `lib/posthog` (lazy); `lib/session-config-sync`; `lib/log` (`errorType`); `lib/agent-history`; `lib/cli-sessions` (refusal texts); `lib/session-eviction`; `components/fleet/demo-fleet` (`isDemo` short-circuits).

**What a Rust port with parity tests would cover**

- `client`:
  - serde enums for both directions (`#[serde(tag = "type")]`), ideally shared with the backend;
  - `SeqTracker` and `PendingCommands`, both pure, so their parity tests are trivial;
  - the socket task with the backoff and grace timers, the attach decision table, the command lifecycle, the reaper.
- `viewmodel`: one function per frame applying it to the session state (port of `ws/events/*` and the chat-store reducers), and delta coalescing on the UI's frame tick.
- Parity tests:
  1. property tests feeding random `seq` streams to `SeqTracker` and random add/settle/due sequences to `PendingCommands`;
  2. recorded or hand-written frame scripts, with the end state compared between TypeScript and Rust (needs an injectable clock and id generator; today the code calls `Date.now()` and `crypto.randomUUID()`);
  3. reconnect scenarios on a fake socket and clock: resend order, probes, the resume map, grace expiry, reaper;
  4. backoff delays with a seeded RNG;
  5. each attach branch.

**Existing tests** (`ui/src/services/__tests__`, 6 files, 873 lines) set behaviour a port must match:

| Test file | Covers |
|---|---|
| `ws-terminal-sessions.test.ts` (481 lines, 31 cases) | `external_open` (bubble back to the composer, refusal texts, attachments, `/compact` marker stripped, only the refused send, enhance ended at once). `transcript_imported` mirror refresh: latest page, rewind, on-screen or not, not while streaming, stale answers, older pages kept, renderer-only messages put back by time. Exercises `keepOlderPages` and `keepRendererOnly`. |
| `ws-login-required.test.ts` (157 lines, 9) | Sign-in card, resume with `[fleet:resume]` once, giving up on a second `login_required`, Fleet turn data on resume, sign-in anywhere resumes waiting sessions. |
| `ws-permission-request.test.ts` (149 lines, 5) | `tool_permission_request` and agentic `permission_request` stored in full; `can_always_allow`; the shape of `sendPermissionResponse`. |
| `ws-spawn-form.test.ts`, `ws-enhance-draft.test.ts`, `ws-message-error.test.ts` | Spawn-form message; enhance sends the marker and the draft only; `message_error` sends the error's class only. |

Not covered by any test: `SeqTracker`, `PendingCommands`, `onAttach`, reconnect, backoff, grace, idle reaper, command expiry and probes, `command_rejected` handling, delta, thinking and tool ordering, finalisation on `status` and `cost` (including the cost-after-done race), sub-agent mirroring, the dispatch lifecycle and orphan timer, `compaction_done`.

#### 3.2.2 Accumulation logic in `stores/chat-store.ts` (1,598 lines)

**State**:

- `ChatState`: `sessions: Record<sid, SessionChatState>`, `dispatchPreviews: Record<targetId, DispatchPreview>`, `dynamicModels`, `dynamicCommands`, `restoreDrafts`.
- `SessionChatState`:
  - `messages`;
  - streaming: `streamingText`, `streamingThinking`, `isStreaming`, `sdkReady`, `streamStartTime`, `activeToolCalls`, `contentSoFar: ContentBlock[]`;
  - prompt cards: `permissionRequest`, `cursorQuestion`, `cursorPlan`, `askQuestion`;
  - `processLog`, `subagentTasks`, `selectedSubagentTaskId`;
  - pills: `compactionPill`, `containerSetup`.

**Inputs**: reducer calls from `ws/events/*` and `ws/buffers.ts`, and from components (chat-view, cards, panes). Helpers outside the store: `pushChatError`, `pushChatAuthRequired`, `pushCliLogin`, `updateCliLogin`, `markAuthSignedIn`, `typeOutAssistantMessage`.

**Outputs**: new immutable state; every action patches one session through `patch()`.

**Rules** (what parity tests should pin down):

1. **Text**: `appendStreamAndContent(t)` appends to `streamingText` and to the last `contentSoFar` block if it is a text block, else pushes a new text block. The sub-agent `pushSubagentContent` merges consecutive text blocks the same way.
2. **Thinking**: deltas append to `streamingThinking`. At `tool_start` (parent only), `status: done`, `cost` and agent injection, `flushThinking` commits the trimmed text as a `{type: "thinking", duration_ms}` block (timed from the first delta of the burst), then clears it.
3. **Tool order**: `tool_start` flushes text, then thinking, then `addToolCall`, then pushes a `tool_use` block and a process event; the process log is capped at 200 entries. `tool_update` merges the input patch in three places: `processLog`, `activeToolCalls` and the `tool_use` block in `contentSoFar`. `tool_end` flushes text, resolves the call, completes the matching process event that is still running, then pushes a `tool_result` block. With `parent_task_id`, all of this goes to `subagentTasks[ptid]` instead.
4. **Finalisation**: `finalizeAssistantMessage(id, contentSoFar, model?, cost?, usage?)` appends an assistant message (`duration_ms = now − streamStartTime`) and empties `contentSoFar`.
   - `status: done` reads fresh state after the flushes, finalises if there is content, then calls `continueStreaming` (when `continues` is set) or `clearStreaming`.
   - `cost` does the same with cost and usage. If `contentSoFar` is already empty (cost after done), `attachCostToLastAssistant` patches the newest assistant message instead; it never replaces a recorded cost with an empty one.
   - Stop (`endTurnView`) and `error` finalise partial content before clearing.
5. **Streaming flags**:
   - `setIsStreaming(true)` resets `sdkReady` and stamps `streamStartTime`;
   - `continueStreaming` clears the scratch fields but keeps `streamStartTime`;
   - `clearStreaming` resets every scratch field and `isStreaming`.
6. **Citations**: buffered in the manager, pushed as one `citations` block at the end of the turn.
7. **Sub-agents**:
   - `startSubagent` does nothing when the task exists, and selects the new task when nothing is selected;
   - `endSubagent` prefers the final usage, else the last progress snapshot, and clears the task's live state;
   - `clearFinishedSubagents` keeps running tasks and drops a selection that is gone.
8. **Fleet dispatch**:
   - `dispatch_ack` adds a `pending-<target>` system card unless one exists or `tool_card` is set, starts a sub-agent mirror and a 10-minute orphan timer that replaces the card with a "Lost track" result;
   - `appendDispatchPreview` appends text and thinking and replaces `lastTool`, `errored` and `phase`;
   - `dispatch_result` removes the card and adds result and artifact messages.
9. **Pills**: `containerSetup.pct` never goes back within a step, but a new step resets it. `compactionPill.pct` never goes back. `compaction_done` drops the messages before `compact_at` (keeping malformed timestamps), removes the optimistic `/compact`, and adds a synthetic `/compact` plus the summary message.
10. **`setMessages`**:
    - carries over `pending-*` dispatch cards whose preview is still live;
    - reuses the previous object for an unchanged message (`sameMessage`: id, cost, duration, plus `JSON.stringify` of content and usage), which keeps markdown from re-parsing.
11. **`evictInactive(keep)`**: empties messages and stream scratch of sessions not kept, except the composer key, streaming sessions and sessions already empty.
12. **Ids**: renderer-only message ids start with `error-`, `auth-required-`, `cli-login-`, `welcome-`, `warn-` or `attempt-`. These survive a transcript reload (`keepRendererOnly`); `pending-*` cards and the bubble of an unconfirmed send are kept by their own rules.
    - `pushCliLogin` adds no second card while one for the same agent is waiting;
    - `markAuthSignedIn` flips only the newest `auth_required` card.

**Dependencies**: `zustand`, `stores/composer-chat-key.ts`, types from `types/chat` and `chat-input.tsx` (`Attachment`).

**What a Rust port with parity tests would cover**: a `SessionChatState` struct with one `apply_*` method per action. It needs an injected clock and id source, structural equality in place of `JSON.stringify`, and RFC 3339 parsing (chrono) in place of `Date.parse`. Golden tests would run the same action or frame script through the TypeScript store and the Rust viewmodel and compare snapshots. `typeOutAssistantMessage` (a `setInterval` typewriter) is UI animation and does not port.

**Existing tests**:

- `stores/__tests__/chat-store-evict.test.ts` (3 cases);
- `chat-store-restore-draft.test.ts` (6);
- `chat-store-auth-required.test.ts` (2);
- `chat-store-cli-login.test.ts` (4);
- `chat-store-renderer-only.test.ts` (5);
- indirectly, the `services/__tests__` files above.

The accumulation core (rules 1–5) has no direct tests.

#### 3.2.3 `components/fleet/roots-layout.ts` (385 lines, pure)

- **Inputs**:
  - `nodeState(status, hasPending, isStreaming)`;
  - `buildColumns(TreeSession[], expanded: Set<project>)`, where `TreeSession = {id, project, state, parentId, createdAt}`;
  - `flatColumns(cols)`, `spillColumns(cols, maxRows)`, `stackRows(total, W, H, card?)`;
  - `layoutBranches(BranchInput)`, where `BranchInput = {W, H, hub: Box, card?, keep?, columns: [{project, head: Box, rows: [{id, depth, box}], fold?: Box}]}`. The boxes are DOM-measured card sizes passed in by `fleet-roots.tsx`.
- **Outputs**:
  - `TreeColumn[]`: `{project, name, lead, tail, rows: {id, state, depth, parent}[], doneFolded}`;
  - `BranchOutput`: `{hub, heads, rows, folds}` as `Placed` rectangles, plus `sides`, `cols`, `gutters`, `band`, `bandBottom`, `reach`, `width`, `height`.
- **State**: none. Stability comes from the caller passing the previous output back as `keep` (sides, cols, reach, hub): a known stack keeps its side and column, a new one goes to the shortest column, and the hub keeps its place.
- **Rules**:
  - columns keep the order sessions started in (`createdAt`, then id), never their state;
  - a child sits under its parent; `parent_id` cycles are handled;
  - finished leaves fold into a count unless the project is expanded;
  - projects are dealt into 1–8 columns a side; among deals within 5 % of the largest possible map, the one with the most even columns wins, then the one shaped most like the view;
  - a kept layout wins unless it would show the map more than 15 % smaller;
  - gaps between projects open up to `TREE.maxGap`, so columns reach a common height;
  - constants: `TREE` and `COL_W = 370`.
- **Dependencies**: the `SessionStatus` type only. Consumers: `fleet-roots.tsx` (and 8 other Fleet files for the types and `nodeState`).
- **Port and parity**:
  - `f64` matches JavaScript numbers;
  - `Array.prototype.sort` and Rust's `sort_by` are both stable;
  - JavaScript `Map` keeps insertion order, which needs `IndexMap` in Rust;
  - the two `localeCompare` tie-breaks (session id, project name) use ICU collation, which differs from byte order even for ASCII (`"a" < "B"` in ICU, `"B" < "a"` in bytes): use an ICU collator (for example `icu_collator`), or define one ordering for both implementations.

  A property test can generate random fleets, run them through both implementations, and compare every `Placed` rectangle exactly.
- **Existing tests**: `components/fleet/__tests__/roots-layout.test.ts` (221 lines, 25 cases) covers `nodeState`, `buildColumns`, `flatColumns`, `layoutBranches` (sides, no overlap, stability when a card grows or opens, wrapping, gutters, bands, centring on the hub). `spillColumns` and `stackRows` have no tests.

#### 3.2.4 `components/fleet/camera-policy.ts` (202 lines, pure)

- **Inputs**:
  - `decide(state: PolicyState, ev: CamEvent, ctx: Ctx)`, where `CamEvent` is `changes{needs, failed, fresh, resolved}`, `steer`, `recenter`, `return`, `enter` or `tick`;
  - `Ctx = {now, mayMove, reading, idleFor, waiting[], inView(id) → bool, liveOutOfView, overviewStale, layoutStill}`;
  - `drifted(now, want, w, h)`.
- **Outputs**: `[PolicyState, Cmd]`, where `Cmd` is `none` or `fly` to `"live"` (the overview) or `{id}`.
- **State** (owned by the caller, `fleet-roots.tsx`): `PolicyState = {base: overview|attend|user, attendId, lastAutoAt, lastTargetAt{}, resumeIdle, answeredAt, deferred[]}`. `initialPolicy()` uses `lastAutoAt = -Infinity`.
- **Rules and constants** (`CAM`): steering hands the camera to the user. Undoing an automatic move within 3 s doubles the idle time before the camera is handed back (30 s, capped at 120 s). Other rules:
  - only a new question moves the camera;
  - failures and new agents off screen widen the overview instead;
  - no flight to something already in view, none within 2.5 s of the last automatic move, and none to the same card within 30 s;
  - after an answer, a 1.2 s pause, then the next question or the overview;
  - questions deferred while the user was busy are shown later on `tick`;
  - the overview is reframed after the layout has been still for 600 ms.
- **Dependencies**: none. The caller builds `Ctx` from pointer, scroll, typing and visibility signals (`policyCtx` in `fleet-roots.tsx`) and turns `Cmd` into a flight (`camera-flight.ts`).
- **Port and parity**: a direct translation (enums plus a trait or closure for `inView`; `f64::NEG_INFINITY`). Parity: the existing cases, plus generated event sequences with a recorded `inView` table, comparing the state and command after each step.
- **Existing tests**: `components/fleet/__tests__/camera-policy.test.ts` has 16 policy cases ("camera policy" and "overview drift"). They cover flying to a new question, waiting while the user reads, no move for in-view events, widening for off-screen ones, the camera staying with the user after steering, the next question after an answer, learning to wait longer, the same-card cooldown, no move on return, the opening on the overview, and drift.

#### 3.2.5 `components/fleet/camera-flight.ts` (69 lines, pure)

- **Inputs**:
  - `zoomPath(a: View, b: View)`, where `View = [cx, cy, w]`;
  - `planFlight(from, to, who: "user"|"auto", t0, reduced?)`;
  - `stepFlight(flight, now)`.
- **Outputs**:
  - `zoomPath` returns `{at(t) → View, duration}`;
  - `planFlight` returns `Flight = {t0, dur, at, ease}`;
  - `stepFlight` returns `{view, done}`.
- **State**: none; the caller keeps the current `Flight`.
- **Rules**:
  - a nudge (moved less than 0.25 of the view and zoom ratio under 1.15) interpolates straight in log width over 260 ms;
  - other moves follow the van Wijk–Nuij path with ρ = √2, with the duration clamped to 420–1100 ms (path duration × 0.6);
  - the user's own moves ease out; automatic ones ease in and out;
  - `reduced` (reduced motion) jumps straight to the target.
- **Dependencies**: none. Consumer: `fleet-roots.tsx`.
- **Port and parity**: straightforward. Compare with a tolerance, about 1e-9 relative, not bit for bit: `exp`, `log`, `cosh` and `tanh` may differ in the last ulp between V8 and Rust's libm. The degenerate case `d2 < 1e-12` (zoom only) needs its own case.
- **Existing tests**: in `camera-policy.test.ts` ("camera flight", 2 cases): a long move zooms out on the way and lands exactly; a nudge is short and long moves stay within bounds.

#### 3.2.6 `components/fleet/fleet-text.ts` (75 lines, pure)

- **Inputs and outputs**:
  - `plain(s) → string`: removes `[text](url)`, `**`, `__`, `` ` ``, `#` headings and list bullets;
  - `gist(md) → {text, more}`: the last prose paragraph, skipping fenced code and table lines; `more` says there is more to read;
  - `modelName(id) → string`: `CLI_MODEL_LABELS` lookup, else heuristics such as `claude-sonnet-5-5` → `Sonnet 5.5` and `gpt-5.3-codex` → `GPT-5.3 Codex`;
  - `inWords({name, input}) → string`: describes a tool call in words, and a shell command by what it is for (tests, lint, build, install, git, search, network, run, files);
  - `cleanQuery(s)`: strips control characters.
- **State**: none.
- **Dependencies**: `CLI_MODEL_LABELS` from `lib/picker-groups.ts`, which is pure and should move with it.
- **Port and parity**: regex-heavy.
  - `modelName` uses a lookahead `(?=$|-)`, which the Rust `regex` crate lacks: use `fancy-regex` or hand-written code.
  - `/m` flags map to `(?m)`.
  - JavaScript's `\w` and `\b` are ASCII-only, while Rust's default to Unicode: use `(?-u)` or ASCII classes to match.

  Good fit for string-in/string-out golden tests, which could also be generated by fuzzing.
- **Existing tests**: `components/fleet/__tests__/fleet-text.test.ts` (50 lines, 6 cases): `plain`, `modelName`, `gist`, `inWords` for shell commands and file tools, `cleanQuery`.

#### 3.2.7 How markdown is rendered today

**Libraries**: `react-markdown` ^10.1 (remark → rehype → React elements), `remark-gfm` ^4, `remark-math` ^6, `rehype-katex` ^7 with `katex` ^0.19 (its CSS is imported in `components/chat/message-content.tsx`), `shiki` ^1.24 for code blocks. There is no `rehype-raw`, so raw HTML in markdown is not rendered. There is no sanitizer library. Shiki's HTML output is inserted with `dangerouslySetInnerHTML`.

| Surface | File | Pipeline |
|---|---|---|
| Chat messages: assistant replies, the streaming reply, dispatch results, artifacts, compact summaries, routine run details | `components/chat/message/markdown-body.tsx` (`MarkdownBody`) | `stripInternalTokens(text)` (`directive-text.ts`) → `ReactMarkdown` with remark-gfm, remark-math, rehype-katex and `urlTransform = markdownUrlTransform` (keeps `data:` images). Fenced code goes to `CodeBlock`: Shiki through `useShikiHTML`, or `DiagramBlock` when an untyped block has two or more box-drawing or arrow characters. Inline and block code are told apart by a newline. Links: file-like hrefs (an extension allow-list, `:line:col`, `#L12`) open in the workspace (`openFile`); everything else goes through `MarkdownLink`. Images use `AskImage` (click to load). Memoised on `text`, so only the growing block re-parses while streaming. |
| Project markdown files (workspace preview pane) | `components/workspace/panes/markdown-preview.tsx` | ReactMarkdown with remark-gfm and its own components. |
| AI review and failure diagnosis | `components/git/review-dialog.tsx`, `components/git/recovery-dialog.tsx` | ReactMarkdown with remark-gfm and `markdownLinkComponents`. |
| Onboarding chat bubbles | `components/onboarding/onboarding-chat.tsx` | Same as the review dialogs. |
| Dashboard sync notice | `components/onboarding/dashboard-sync-notice.tsx` | ReactMarkdown with `markdownLinkComponents`, no GFM. |
| Plugin README and changelog | `components/marketplace/detail/PluginDetailPage.tsx`, `ChangelogBody.tsx` | ReactMarkdown with remark-gfm and `markdownUrlTransform`. The changelog is first split into versions by `lib/changelog.ts`; each entry body is then rendered as markdown. Images: `IMAGE_HOSTS` allow-list (GitHub hosts, shields.io); other hosts ask; `data:` loads; other schemes show the alt text. |

Shared pieces:

- `components/markdown-link.tsx` (`MarkdownLink`, `followLink`, `markdownLinkComponents`) applies `lib/links.ts` `linkTarget`: another site opens in the system browser, a fragment scrolls, nothing else navigates.
- `components/marketplace/detail/markdown-image.tsx` has the image policy (`imageSource`, `AskImage`, `markdownUrlTransform`).
- Shiki (`lib/shiki.ts`) preloads 34 grammars with the `github-dark` and `github-light` themes. `langFromPath` can return ids that are not loaded (`less`, `r`, `dart`, `proto`, `terraform`, `hcl`), which fall back to plain text.
- Shiki is also used for the Bash command line, both sides of the Edit diff (`useShikiLines`, one highlight per side) and Read previews (`components/chat/message/tool-views.tsx`). `fleet-roots.tsx` warms it up when idle.
- One-line summaries do not parse markdown: `fleet-text.ts` (`plain`, `gist`) strips it with regular expressions.

**Tests that define this behaviour**:

- `components/__tests__/markdown-links.test.tsx`: links never navigate the app window (preview, review, diagnosis, plugin pages);
- `components/chat/__tests__/chat-links.test.tsx`: web links open in the browser, fragments stay, project files open;
- `components/chat/__tests__/chat-images.test.tsx`: click to load, no referrer, `data:` loads, `http:` shows alt text;
- `components/marketplace/detail/__tests__/markdown-image.test.tsx` and `markdown-images.test.tsx`: the host allow-list and ask policy;
- `components/marketplace/detail/__tests__/ChangelogBody.test.tsx` and `lib/__tests__/changelog.test.ts`;
- `lib/__tests__/no-third-party-images.test.tsx`.

None of them tests the markdown structure itself (GFM tables, math, code-fence detection, file-link parsing in `parseFileHref`, diagram detection).

**Native implications**:

- `content` would hold markdown → AST (comrak or pulldown-cmark with GFM: tables, strikethrough, task lists, autolinks), the directive stripping, the file-href parser, diagram detection, the link and image policy, and highlighting (syntect or tree-sitter with TextMate-compatible grammars and `github-dark`/`light`).
- Each UI draws the AST.
- Math (KaTeX) has no mature pure-Rust equivalent; see the open questions.

### 3.3 Heavy logic inside `.tsx`

Metric: "non-JSX lines" are a file's lines minus those inside JSX elements, imports, `interface`/`type` declarations, comments and blank lines (TypeScript AST, `tsx-logic.cjs`). They include inline style objects, so they overstate logic somewhat in style-heavy files. Across all 191 `.tsx` files: 78,428 lines, of which 25,916 are non-JSX. These are the 15 files with the most non-rendering logic, plus 5 smaller files whose logic is almost all extractable.

| File (`ui/src/…`) | Lines | Non-JSX | Hooks and side effects | Logic that would need extracting (→ target) |
|---|--:|--:|---|---|
| `components/fleet/fleet-roots.tsx` | 2,575 | 1,848 | 31 effects, 59 refs, 26 timer/rAF calls | **The Fleet map engine.** A 537-line animation-frame effect: SVG cable geometry per look, card motion, lit-path animation, camera flight stepping. `policyCtx` turns pointer, scroll, typing and visibility signals into the camera policy's `Ctx` and calls `decide`. Layout application: measure boxes → `layoutBranches` with `keep` → motion targets. The command palette list and `runCommand` (66 lines: looks, camera modes, demo, Fleet actions). Keyboard navigation glue, opening sequence per look. → viewmodel (camera driver, signal aggregation, motion and cable geometry, commands); drawing stays in each UI. |
| `components/onboarding/onboarding-chat.tsx` | 3,921 | 1,483 | 63 awaits, 19 IPC refs, 17 bridge/API calls | **A scripted onboarding chat (state machine).** `pushAssistant`; `handleProvidersConfirm` (160 lines); main-agent pick; GitHub result; cloud-sync and analytics consent; a 65-line step effect. `ScanWidget`: install, Ollama download, command sign-in, a 95-line polling effect. `KeyEntryRow.save` (key validation and keychain save). `GithubWidget` (gh CLI vs OAuth). Pure `isProviderReady`, `resolveProvider`, `buildScanReadout`, an 80-line `PROVIDERS` table. → viewmodel (flow, readouts) and desktop (install, keychain, gh). |
| `components/chat/chat-view.tsx` | 3,783 | 1,375 | 29 effects, 40 store hooks, 11 `wsManager` calls | **Send routing.** `handleStaffSend` (325 lines: Fleet hub goals planned or delegated by co-pilot mode, slash commands, compaction). `handleAgentSend` (138 lines: folder warning, compose → commit, send). The Fleet co-pilot loop after each turn (168-line effect: analyse the reply, decision cards, auto-continue within `AUTO_CHAIN_CAP` and the cost cap). Auto-intro of new sessions (137 lines). Session open and message load (99 lines). Scroll pinning and restoration. → viewmodel (send routing, co-pilot loop, intro, loading); scrolling stays in each UI. |
| `components/chat/chat-input.tsx` | 4,023 | 1,320 | 37 `useState`, 33 `useCallback`, 25 effects | **The composer.** `handleSlashIntent` (220 lines: runs `/model`, `/mode`, `/compact`, `/prompts`…). `dispatchSend` (104) and `submit` (91): attachments, the PATCH before the send, Fleet's rewrite over HTTP `enhancePrompt`. @mention detection and insertion in a contenteditable, file-mention search, Enhance (WS), permission-mode picker, MCP status, mic state. → viewmodel (slash commands, send pipeline, mentions); text editing stays in each UI. |
| `components/git/branch-strip.tsx` | 2,851 | 1,061 | 13 effects, 40 git/GitHub bridge calls | **PR lifecycle state machine.** PR and check polling (effects of 134 and 149 lines). `executeCreatePR` (249 lines: preflight, recovery, auth paths). `onMerge` (76). Re-run failed checks, sync and carve the next round, worktree next round. `computeBranchName` (Rust twin: `compute_branch_name`), `resolveStripSelection`. → viewmodel on top of desktop (git). |
| `components/workflows/WorkflowsPage.tsx` | 4,077 | 1,122 | 41 `useState` | Mostly form and list state: new-routine form, schedule pills, `TEMPLATES`, run detail and rows, session, folder and permission pickers. Lighter than its size suggests: the scheduler is in `services/routines-runtime.ts`. → viewmodel (form validation, templates). |
| `components/dashboard/fleet-panel/index.tsx` | 1,554 | 514 | 20 `useState` | Fleet right panel: the `insights` derivation (58 lines), `buildContext` for Ask Fleet (39), session row status, editing state of the memory card. → viewmodel. |
| `components/chat/session-toolbar.tsx` | 1,926 | 426 | 21 awaits, 8 IPC refs | The setup row before an agent runs: folder, branch and worktree choice; `reloadBranches` (47 lines; uses `exec-target` so git never runs on the host for a container path); container target; clone sources. → viewmodel and desktop. |
| `components/fleet/fleet-cards.tsx` | 883 | 407 | 10 `useState` | Card text and state: `lineRaw` (the card's one line), decision card, quick replies, mission body, timeline (uses `card-timeline.ts`). → viewmodel. |
| `components/fleet/fleet-island-panel.tsx` | 810 | 384 | 15 store hooks | Control panel: totals per provider, project and agent; keyboard handling; settings toggles (`useConfigCard`). → viewmodel. |
| `components/layout/sidebar.tsx` | 1,184 | 374 | 29 store hooks | Session list: grouping by workspace, sorting (recent, status, name), search, saved drag-drop order (`persistOrder`; plans from `lib/sidebar-dnd.ts`), delete and reset flows, collapsed rail. → viewmodel. |
| `components/git/pr-dialog.tsx` | 1,121 | 342 | 19 `useState` | PR creation: is auth ready (gh CLI vs GitHub link, auto-redirect to OAuth), submit, error codes → blocks (auth expired, rate limit, PR exists, repo not installed, create forbidden, retryable). → viewmodel. |
| `components/settings/routers/router-card.tsx` | 819 | 337 | 10 awaits | Router connect form: the `ROUTING_MODEL` table per router (label, placeholder, choices); `submit` (80 lines: key-rotation rule, metadata, connect, test, activate). → viewmodel and desktop. |
| `components/workspace/views/browser-view.tsx` | 801 | 332 | 14 effects, 11 refs | Controls the native child webview over raw `window.__TAURI__` invoke and listen calls, not the preload: open and navigate, keep bounds in sync, URL and history events, element picks (`parsePickPayload`). → desktop (embedded browser API); each native UI hosts WKWebView or WebView2 itself. |
| `components/agent/new-agent-dialog.tsx` | 1,171 | 321 | 25 `useState`, 10 IPC refs | New agent: `PROVIDERS` table, `TIER_TO_MODEL`, changing the provider resets the model, `applyBuiltinTemplate`, `launch` (create or spawn), worktree toggle (is git present). → viewmodel. |

Smaller files whose logic is almost all extractable:

| File | Lines | Non-JSX | What to extract |
|---|--:|--:|---|
| `App.tsx` | 546 | 265 | App lifecycle: `resolveIntroComplete`; the boot effect (bridge present, analytics init with the device id, auth state, offline fallback to the cached user, no-auth mode); `handleAuth`; loading server features and personas. → viewmodel. |
| `components/command-palette.tsx` | 756 | 277 | A 164-line command list (`useMemo`) with its actions. → viewmodel. |
| `components/fleet/cockpit.tsx` | 324 | 204 | `useDive` (144 lines): dive into and out of an agent (layout, close animation, focus). → viewmodel (state) and ui-only (animation). |
| `components/chat/message/tool-format.tsx` | 290 | 157 (28 JSX) | Pure formatting in a `.tsx`: `describeShellCommand`, `rowSummary`, `shortenFleetPath`, `prettyFilePath`, `fmtTokens`, `fmtDuration`, `stripShellWrapper`. Only `getToolMeta` returns icons. → content (move as is). |
| `components/workspace/panes/diff-view.tsx` | 411 | 110 | `parseUnifiedDiff`: `git diff` text → files and lines with old and new line numbers. The only diff parser in the renderer. → content. |

### 3.4 Third-party libraries the logic depends on

Versions are from the root `package.json` (there is no `ui/package.json`). "Where" counts non-test files under `ui/src` that import the library.

| Library | Used for | Where | Category | Native direction |
|---|---|---|---|---|
| `react-markdown` ^10.1 | Markdown → React (remark/rehype) | 10 files (§3.2.7) | content | comrak or pulldown-cmark → AST in `content`; each UI draws it |
| `remark-gfm` ^4.0 | GFM: tables, strikethrough, task lists, autolinks | 7 files | content | comrak GFM extensions |
| `remark-math` ^6.0 + `rehype-katex` ^7.0 + `katex` ^0.19 (pinned by `overrides`) | `$…$` and `$$…$$` math in chat replies only; KaTeX CSS in `message-content.tsx` | `markdown-body.tsx`, `message-content.tsx` | content | No mature pure-Rust KaTeX: see open questions |
| `shiki` ^1.24 | Syntax highlighting (TextMate grammars, `github-dark`/`github-light`), lazy singleton | `lib/shiki.ts` (+ hooks; warmed in `fleet-roots.tsx`) | content | syntect (TextMate grammars, closest to Shiki) or tree-sitter-highlight; parity by tokens and colours, not HTML |
| `@xterm/xterm` ^5.5, `@xterm/addon-fit` ^0.11, `@xterm/addon-web-links` ^0.12 | Interactive terminal pane on the shell's PTY (`ptySpawn`, `onPtyData`) | `components/workspace/xterm-shell.tsx` | ui-only (widget); the PTY is desktop | alacritty_terminal or wezterm-term (vte) under GPUI; SwiftTerm on macOS. ANSI parsing elsewhere: only `stripAnsi` in `lib/dev-server-url.ts` (content). Agent Bash output in chat is shown raw, with no ANSI rendering. |
| CodeMirror 6 (`@codemirror/state` ^6.6, `view` ^6.43, `commands`, `language`, `search`, `theme-one-dark`, 11 `lang-*` packs) + `@lezer/highlight` ^1.2 | File editor pane, languages loaded on demand | `components/workspace/panes/editor-setup.ts`, `file-view.tsx` | ui-only | A native editor widget per UI; the extension → language map could be shared with `content` |
| `posthog-js` 1.447.4 (pinned) | Opt-in product analytics, loaded only on opt-in | `lib/posthog.ts` | desktop | Route events to the backend's existing Rust PostHog outbox (`services/telemetry/posthog/`) |
| `zustand` ^5.1 (+ `zustand/react/shallow`) | All stores (27 files) | stores/, hooks/, lib/, components | viewmodel container | State owned by Rust viewmodel structs; the UIs subscribe |
| `@tanstack/react-query` ^5.107 | One `useQuery` (session list polling in `layout/app-shell.tsx`) and the provider in `App.tsx` | 2 files | ui-only | Polling becomes a viewmodel task |
| `lenis` ^1.3 | Smooth scrolling (chat transcript, sidebar) | `chat-view.tsx`, `sidebar.tsx` | ui-only | Native scrolling |
| `react` / `react-dom` ^19.3, `lucide-react` ^0.460 (129 files), `@base-ui/react` ^1.9 (one preview card), `clsx` + `tailwind-merge` (`cn()` in `lib/utils.ts`), `@fontsource-variable/geist` + `playfair-display` | Rendering, icons, popovers, class merging, fonts | — | ui-only | Each toolkit's own (SF Symbols or a Lucide port; bundled fonts) |
| `@tauri-apps/api` ^2 | Declared, but **not imported** anywhere in `ui/src`. The renderer reaches Tauri only through `window.__TAURI__` (injected by `withGlobalTauri`) and the `src-tauri/src/preload.js` shims (`window.fleetify`, `window.electronAPI`) | — | desktop | Direct Rust calls; no IPC |
| `react-router` ^7.18, `react-resizable-panels` ^4.21, `class-variance-authority` ^0.7 | Declared, **not imported** anywhere in `ui/src` | — | — | Candidates for removal from `package.json` |
| `fast-check` ^4.10 (dev) | Property tests for `safeExternalUrl`, `normalizeCloneUrl`, `isLoopbackDevUrl` (`lib/__tests__/url-properties.test.ts`) | tests | parity tooling | The same properties can run against the Rust port (proptest), or one generator can drive both |

Not present (checked through `package.json` and imports):

- **Rive**: none.
- **Diff library**: none. The workspace diff pane parses unified `git diff` text by hand (`parseUnifiedDiff` in `diff-view.tsx`). The chat's Edit card lists all old lines, then all new lines, with no LCS (`DiffView` in `tool-views.tsx`).
- **Date library**: none. `Date`, `toISOString` and `Date.parse` everywhere; `toLocaleString` in `usage-store.resetsIn`; hand-written formatters in `lib/format.ts`, `working-time.ts` and `tool-format.tsx`.
- **HTML sanitizer, mermaid, highlight.js, prism, unified used directly**: none.

### 3.5 Summary

Line totals are the `wc -l` counts of the 173 in-scope files.

| Target | Files | Lines | Share | of which `Pure? yes` (files / lines) |
|---|--:|--:|--:|--:|
| client | 35 | 4,707 | 19.3% | 3 / 217 |
| viewmodel | 97 | 14,846 | 60.9% | 41 / 3,943 |
| content | 13 | 1,072 | 4.4% | 11 / 882 |
| desktop | 14 | 2,529 | 10.4% | 1 / 70 |
| ui-only | 14 | 1,227 | 5.0% | 3 / 72 |
| **Total** | **173** | **24,381** | 100% | 59 / 5,184 |

| Status | Files | Lines | Share |
|---|--:|--:|--:|
| move | 105 | 12,498 | 51.3% |
| rewrite | 50 | 10,287 | 42.2% |
| stay | 7 | 708 | 2.9% |
| drop | 11 | 888 | 3.6% |
| **Total** | **173** | **24,381** | 100% |

Each cell is files / lines.

| Target \ Status | move | rewrite | stay | drop |
|---|--:|--:|--:|--:|
| client | 32 / 3,539 | 2 / 1,147 | – | 1 / 21 |
| viewmodel | 63 / 8,199 | 34 / 6,647 | – | – |
| content | 10 / 760 | 3 / 312 | – | – |
| desktop | – | 11 / 2,181 | – | 3 / 348 |
| ui-only | – | – | 7 / 708 | 7 / 519 |

Pure: 59 files / 5,184 lines are `yes`, plus 3 files / 251 lines `yes†`.

#### Observations

- **Mostly viewmodel; half moves as is.** 61 % of the lines are viewmodel logic, and 51 % of all lines (105 files) can move function for function.
  - The rewrites are the stores and hooks that tie Zustand to localStorage, window events and IPC: `app-store` (1,268), `ws-manager` (939), `routines-runtime` (590), `providers-api` (588), `fleet-store` (567), `usage-store` (411) and the polling hooks.
  - `chat-store` (1,598) counts as `move`: its reducers port one for one.
- **Pure, parity-ready modules.** 59 files (5,184 lines) are pure and run in Node today, plus 3 `yes†` files.
  - 42 of the pure files (3,966 lines) already have tests, which set the behaviour a port must match.
  - Pure modules without tests: `services/ws-resume.ts` (141), `lib/plugin-scaffolder.ts` (285), `components/chat/message/directive-text.ts` (127), `lib/fleet-ask.ts` (85), `lib/agent-history.ts` (84), `lib/mentions.ts` (34), `lib/tool-names.ts` (27), `lib/last-used-session.ts` (22), `lib/directives.ts` (11). The rest are data or constants (`themes`, `fleet-mode-meta`, `feature-flags`, `typography`), types (`lib/api/preload.ts`), `privacy-choice` and `shiki`.
- **Overall test coverage.** 99 of the 173 files (16,644 lines) are imported directly by at least one test; a few more are reached only through the `lib/api` barrel. The WS core (sequence tracking, attach, reconnect, delta, tool and finalise ordering) is the largest untested block.
- **Rust twins.** The files themselves say these mirror backend or shell code. A native UI can call or share that code instead of porting it:
  - `lib/browser-url.ts` → `services/browser_url.rs`
  - `lib/directives.ts` → `neutralize_directives` (`services/dispatch.rs`)
  - `lib/cli-sessions.ts` → `is_terminal_linked` and `TERMINAL_LINKED_SQL` (`services/cli_sessions/mod.rs`)
  - `lib/exec-target.ts` → `services/exec_target.rs`
  - `lib/hook-triggers.ts` → the backend's `hook_triggers` table
  - `lib/agent-history.ts` → `AGENT_HISTORY_MARKER` (`routers/chat.rs`)
  - `directive-text.ts` → patterns from `services/dispatch.rs`
  - `computeBranchName` in `branch-strip.tsx` → `compute_branch_name`
- **Desktop already has Rust implementations.** Every `window.electronAPI` and `window.fleetify` call ends in Rust in `src-tauri` (updater, auth, voice, git, keychain, PTY, config). The TypeScript `desktop` files are IPC marshalling, no-bridge fallbacks and a few pure helpers; the Rust crate can expose the shell's functions directly.
- **The client today depends on the webview's origin.** HTTP uses relative `/api`, and the WebSocket uses `window.location.host`. Both tokens arrive over IPC. A native `client` needs the backend base URL (`127.0.0.1:${FLEETIFY_BACKEND_PORT}`), the per-run API token and the access token from the shell in-process.
- **Dead or webview-only code.**
  - `hooks/use-session-routing.ts`: nothing imports it.
  - `createChatWebSocket` in `lib/api/sockets.ts`: no longer used.
  - Dev-only: the Fleet demo, the logo gallery, the Vite CSP.
  - Studio surfaces (`STUDIO_ENABLED = false`).
  - Webview guards: drop-guard, link-guard, the clipboard fallback chain.
  - `package.json` declares `react-router`, `react-resizable-panels`, `class-variance-authority` and `@tauri-apps/api`, but nothing in `ui/src` imports them.
- **Parity risks a port must handle.**
  - Locale-aware sorting: `localeCompare` in `roots-layout.ts`, `fs-api.ts` and `mcp-store.ts`; `toLocaleString` in `usage-store.resetsIn`.
  - JavaScript regex semantics: the lookahead in `fleet-text.modelName`; `\w` and `\b` are ASCII-only in JavaScript but Unicode in Rust's `regex`.
  - Transcendental floating-point math in `camera-flight.ts`: compare with a tolerance.
  - `Date.now()` and `crypto.randomUUID()` called inline in the WS handlers and stores: inject a clock and an id source.
  - `JSON.stringify` used as equality (`chat-store.sameMessage`).
  - JavaScript `Map` insertion order.
  - Shiki HTML vs a Rust highlighter.
- **About 15 modules keep UI state in localStorage** (`fleet:*` keys): routines and runs, Fleet modes, decisions and reports, usage, session-established, theme and look, GitHub auth method, voice preferences, sidebar order, transcript view, cached user. A native settings store, and a migration of existing values, are needed.

### Open questions

1. **Math.** KaTeX has no mature pure-Rust equivalent. Options: embed a JS engine running KaTeX, render to SVG or MathML elsewhere, or show TeX source in native v1.
2. **Wire types.** Should the `client` crate's serde enums for the WS protocol be shared with the backend? The backend builds frames as untyped `serde_json` today, so the only typed definition is `ui/src/types/chat/ws*.ts`.
3. **Rust twins.** Can native UIs link the backend's pure helpers (moved, say, to `fleetify-core`)? Or do they reach the backend only over HTTP and WS, in which case the twins must be ported?
4. **Persistence.** Where does the state now kept in localStorage live natively (viewmodel settings file, `fleet.config.json` through the shell, or the backend), and should existing values migrate?
5. **Routines.** Port the renderer-side scheduler, or move routines to a backend cron first, as its own header suggests?
6. **Scope.** Do the native apps need the Fleet "looks" catalogue, the dev-only demo fleet, and Studio (currently flagged off)?
7. **Parity standard.** Byte-order or ICU collation for `localeCompare`? Token- and colour-level highlighting parity instead of HTML?

## 4. The protocol the renderer uses

### 4.1 Access and transport

#### 4.1.1 The access guard (`access.rs`)

`access::guard` is the router's outermost layer (`http.rs::app`). It wraps every path: the API, `/healthz`, the UI files and the 404s. `access::decide` applies these rules in order:

| # | Rule | Detail |
|---|---|---|
| 1 | Host | `Host` (or the URI authority when there is no `Host`) must be exactly `127.0.0.1:<port>` or `localhost:<port>`. The match ignores case and needs the port. Two `Host` headers count as none. Otherwise: 403 (`"host"`). |
| 2 | Origin | When an `Origin` header is present, it must be one of `access::app_origins(port, extra)`: `http://127.0.0.1:<port>`, `http://localhost:<port>`, and `ServeOptions.app_origins`. The shell passes one origin there (`src-tauri/src/lib.rs`): the Vite dev server's (`http://localhost:<VITE_PORT>`) in debug, the backend's own in release. The rule holds in every build and mode, WebSockets included. A request without `Origin` passes (scripts, native clients). Two `Origin` headers, or one that isn't text, never match. `/api/internal/*` is exempt. Otherwise: 403 (`"origin"`). |
| 3 | Token switched off | `token_required = release \|\| !no_auth \|\| force` (`access::token_required`, called in `boot.rs`). `no_auth` is `FLEETIFY_NOAUTH=1`, which only debug builds read. `force` is `FLEETIFY_REQUIRE_API_TOKEN=1`, debug only. When the token isn't required, everything that passed rules 1–2 is allowed. |
| 4 | Exempt from the token | `GET`/`HEAD /healthz`. `GET`/`HEAD` of anything outside `/api/`, `/ws/` and `/events/` (the UI files). Any method under `/api/internal/`, whose handlers check a secret. `GET /api/mcp/auth/callback`, the system browser's OAuth redirect, guarded by its `state`. `POST /api/csp-report`. |
| 5 | Header token | `X-Fleetify-Token: <token>`, present exactly once, compared in constant time (`ApiToken::matches`). |
| 6 | Query token | `?api_token=<token>`, present exactly once and percent-decoded. It counts only on a `GET` WebSocket upgrade under `/ws/` and on `GET /events/status`. |
| 7 | Anything else | 403 with the plain-text body `forbidden`. Logged on the `fleetify.access` target, at most 20 lines a minute (`log_budget.rs`). |

**`ApiToken`** is 32 random bytes written as 64 lowercase hex characters, one per run, and its `Debug` never shows the value. The shell makes it in `setup()` (`src-tauri/src/lib.rs`: `fleetify_backend::access::ApiToken::generate()`), keeps it with `app.manage(...)`, and passes it to `fleetify_backend::serve` in `ServeOptions.api_token`. The webview gets it from the Tauri command `backend_api_token` (`src-tauri/src/shell/ipc/auth.rs`). It is never written to disk or to the environment. `ServeOptions::api_only(token)` (`lib.rs`) starts a backend without UI files or routers, for tests and headless runs.

**No cookies.** Nothing in the backend reads a cookie.

#### 4.1.2 User identity: the JWT layer (`auth/`)

- **73 of the 171 routes take `AuthUser`** (`auth/mod.rs`). The extractor reads `Authorization: Bearer <access token>` and validates it against the issuer's JWKS (`auth/validate.rs`): the key is picked by `kid`, the algorithm must be EdDSA, RS256 or ES256, `aud` must be `FLEETIFY_RESOURCE`/`FLEETIFY_AUDIENCE`, `iss` must be `<issuer>/api/auth`, with 60 s leeway. Release builds pin the `fleetify.dev` values; debug builds read `FLEETIFY_ISSUER` (`fleetify_core::endpoints`). The user row is then created on first sign-in (`auth/user.rs::resolve_user`). Failures are plain-text 401s (`Not authenticated`, `Token expired`, …), or a 503 when the JWKS can't be reached.
- **The other handlers don't identify a user**: they need the API token only. MCP, library, workspace files, the provider scan and model routes, docker, ssh, features, Fleet rules, the prompt enhancer and most plugin routes are among them; plugin install and update take `AuthUser`. §4.2 tags each row.
- **`/ws/sessions` doesn't use the extractor.** `routers/chat_conn.rs::ws_entry` reads the JWT from the `token` query parameter *after* the upgrade, through `auth::resolve_user_id_from_token_cached` (`auth/ws_cache.rs`: entries keyed by a SHA-256 prefix of the token, kept 30 s, at most 256). A bad token still gets `101 Switching Protocols`, then one frame, `{"type":"error","error":"Unauthorized — missing or invalid token"}`, then a close. An `Authorization` header on the upgrade is ignored.
- **`FLEETIFY_NOAUTH=1`** (debug builds only; `auth::is_no_auth` returns false in release) answers every JWT check, REST and WebSocket, with the stub user `noauth-john-doe`. By rule 3 it also drops the API-token requirement, unless `FLEETIFY_REQUIRE_API_TOKEN=1` is set.
- **Ownership.** Session routes and the WebSocket `subscribe` accept a session whose `user_id` is the caller's or NULL (`routers/sessions/mod.rs::owned`, `routers/chat_conn.rs::owned_session`).

#### 4.1.3 How the renderer attaches credentials

| What | File | Mechanism |
|---|---|---|
| Getting the API token | `lib/api-token.ts::apiToken` | Memoizes `window.fleetify.getApiToken()`, which is `invoke("backend_api_token")` (`src-tauri/src/preload.js`). `null` when there is no Tauri bridge (a plain-browser dev run with `FLEETIFY_NOAUTH=1`). A failed ask is not memoized. |
| Token on fetches | `lib/api-token.ts::withApiToken`, called by `lib/api/client.ts::apiFetch` and `::backendFetch` | Header `X-Fleetify-Token: <token>`. |
| Token on WebSocket and SSE URLs | `lib/api-token.ts::withApiTokenQuery`, called by `lib/api/sockets.ts`, `components/layout/app-shell.tsx` (SSE) and `components/workspace/views/browser-view.tsx` | Appends `api_token=<token>`. |
| JWT on fetches | `lib/api/client.ts::apiFetch` | `Authorization: Bearer <token>` from `window.fleetify.getAccessToken()` (`invoke("auth_get_access_token")`). On a 401 it forces a refresh and retries once. On a second 401 it asks `getState()`: when the sign-in server was unreachable (`transient`) it throws "Can't reach the sign-in server"; otherwise it calls `signOut()` and dispatches `fleet:logout`. |
| No JWT | `lib/api/client.ts::backendFetch` | API token only. Used for `/api/fs/dir`, `/api/fs/file`, `/api/fs/git`, `/api/fs/git/diff` (`components/workspace/panes/fs-api.ts`, `components/chat/message/tool-views.tsx`) and `/api/agents/scan` (`stores/agent-scan-store.ts`). |
| JWT on the chat socket | `lib/api/sockets.ts::createSessionsWebSocket` | `?token=<access token>`. When the cached token is empty it forces one refresh, and throws "No access token — sign in required" if it is still empty. Then `withApiTokenQuery`. The host is `window.location.host`: the backend's origin in release; in debug, the Vite dev server, which proxies `/api`, `/ws`, `/events` and `/healthz` with `changeOrigin` (`ui/vite.config.ts`). |

`apiFetch` also sends the Bearer token to `tok` routes, which ignore it.

#### 4.1.4 The internal secrets (MCP sidecars, agent CLIs, shell)

None of this is renderer-facing, but a native host that replaces the Tauri shell inherits the shell's part.

- `/api/internal/*` has 16 routes: 15 in `routers/internal.rs` and `POST /api/internal/browser/action` in `routers/browser.rs`. They are exempt from the API-token and Origin rules but still Host-checked; each handler checks a secret itself.
- **Sidecar secret**, `services/internal_auth.rs::internal_secret()`: 64 hex characters per process, in memory only. A sidecar gets it in its own environment (`sidecar_env`): `FLEETIFY_SESSION_ID`, `FLEETIFY_INTERNAL_SECRET` (`fleetify_core::process::INTERNAL_SECRET_ENV`) and `FLEETIFY_BACKEND_URL`, the loopback URL the backend actually bound. Every other child process has the variable removed (`crates/fleetify-core/src/process.rs`). In `crates/mcp-stdio/src/lib.rs`, `Backend::from_env()` requires `FLEETIFY_SESSION_ID` and `FLEETIFY_INTERNAL_SECRET`, defaults the URL to `http://127.0.0.1:8765` (`DEFAULT_BACKEND_URL`), and sends the secret as `X-Fleet-Internal` (`SECRET_HEADER`).
- **Permission MCP** (`/api/internal/mcp/permission/{sid}`, which Claude Code reaches as a Streamable-HTTP MCP server): `Authorization: Bearer <internal secret>`.
- **MCP gateway** (`/api/internal/mcp/gw/{sid}/{server}`): a bearer token minted per session (`services/mcp/gateway.rs::token_ok`).
- **Shell-only routes** (`routing/reload`, `routing/test`, `providers/reload`, `providers/warm-health`, `accounts/http`, all in `routers/internal/shell_ops.rs`) take a separate `shell_secret()`. It is never given to a sidecar. The shell reads it in-process and calls these routes from `src-tauri/src/shell/providers_setup.rs` and `src-tauri/src/shell/backend_ready.rs`.

#### 4.1.5 CORS and transport

- **No CORS layer.** The doc comment on `http.rs::app` says "No CORS"; preflights are never granted. The Origin rule takes CORS's place.
- **HTTP/1.1 only**, with upgrades (`http.rs::serve_connections`). A connection has 10 s to send its request headers (`HEADER_READ_TIMEOUT`); this also closes idle keep-alive connections.
- **Body limits.** axum's default of 2 MiB applies (`axum-core` `DEFAULT_LIMIT`), except `PUT /api/fs/file` (64 MiB, `routers/workspace.rs::MAX_SAVE_BODY_BYTES`), `POST /api/mcp/mcpb/inspect` (100 MiB, `services/mcp/mcpb.rs::MAX_BUNDLE_BYTES`), the CSP report route, and the MCP gateway, which has its own limit.
- **WebSocket sizes**: tungstenite's defaults, 64 MiB per message and 16 MiB per frame. The chat socket closes itself when one write takes longer than 10 s (`chat_conn.rs::WRITE_TIMEOUT`), so a wedged window can't stall the other sessions on that socket.
- **Port.** The shell reads `FLEETIFY_BACKEND_PORT` once (`src-tauri/src/shell/backend_ready.rs::port_from_env`, default 8765); `serve()` binds `127.0.0.1:<port>`.

#### 4.1.6 What a non-webview client must send

1. Connect to `http://127.0.0.1:<port>` (or `localhost`) so that `Host` is exactly `127.0.0.1:<port>`, port included.
2. Send no `Origin` header, or one of the app origins. tokio-tungstenite's default handshake adds none: tungstenite 0.30's request carries only `Host`, `Connection`, `Upgrade`, `Sec-WebSocket-Version` and `Sec-WebSocket-Key`. Other stacks, such as URLSession, still need checking.
3. On every `/api/*` request, send `X-Fleetify-Token: <api token>`. For `/ws/*` upgrades and `GET /events/status`, send the header or `?api_token=<api token>`.
4. On `jwt` routes, send `Authorization: Bearer <access token>`; on a 401, refresh and retry once, as the renderer does. On `/ws/sessions`, the JWT goes only in `?token=<access token>`.
5. **Where the credentials come from.** The API token exists only in the process that calls `serve()`. A native host that embeds the backend generates it and gives it to both `serve` and its client. A separate headless process can't read a running app's token: it needs its own `serve()` (`ServeOptions::api_only`), or a debug backend run with `FLEETIFY_NOAUTH=1`. The access token comes from the shell's OIDC module (`shell::auth`, Tauri command `auth_get_access_token`), which a native app has to take over.
6. **Errors come in several formats**: plain-text 403 `forbidden` from the guard; plain-text 401/503 from the JWT layer; `ApiError` (`error.rs`) as plain text for 400, 403, 404 and 500 and as JSON for 409. Some routes answer 200 with `{ok:false, error}` (§4.5.3).

---

### 4.2 REST endpoints used by the renderer

The renderer calls **122 REST endpoints**, plus **1 SSE stream** and **2 WebSockets** (125 of the backend's 171 method + path pairs), in **17 groups**: sessions, chat, telemetry, git, files, misc, providers, models, mcp, marketplace, plugins, library, fleet, routing, settings, features and browser. The table splits misc into `misc (ssh)` and `misc (docker)`. **cloud/auth has none**: sign-in, tokens and the user's identity go through the Tauri `auth_*` commands, and `GET /api/auth/me` is never called. **telemetry** here means local usage figures only; product analytics goes from `lib/posthog.ts` straight to PostHog, and its settings through the Tauri `telemetry_*` commands. The streaming rows are included and marked **SSE** or **WebSocket**.

#### 4.2.1 The endpoints

| Method | Path | Backend handler (file::fn) | Renderer callers | Group | Notes |
|---|---|---|---|---|---|
| GET | `/api/sessions` | `routers/sessions/crud.rs::list_sessions` | `lib/api/sessions.ts` fetchSessions ← `layout/app-shell.tsx` (React Query key `["sessions"]`) | sessions | `jwt` Whole list, unpaginated; rows are the DB row (`models/session.rs::Session`, 56 fields). Polled every 5 s while the window is visible. `?include_archived` exists, never sent. Side effect: claims rows whose `user_id` is NULL. |
| POST | `/api/sessions` | `routers/sessions/create.rs::create_session` | createSession ← `stores/app-store.ts`, `agent/new-agent-dialog.tsx`, `chat/chat-view.tsx`, `lib/fleet-hub.ts`, `services/routines-runtime.ts`, `studio/StudioComposer.tsx` | sessions | `jwt` Body `SessionCreate` (title, project_path, tool, model_name, permission_mode, session_mode, effort, account_id, agent_template, use_worktree, base_branch, exec_mode, container_*). Returns the session row. Errors are plain text. |
| POST | `/api/sessions/spawn` | `routers/sessions/spawn_card.rs::spawn_session` | spawnSession ← `chat/spawn-form-card.tsx` | sessions | `jwt` Body: the edited `SpawnSpecDraft` of a `spawn_form` frame (Fleet; the open build never sends `spawn_form`). |
| DELETE | `/api/sessions/empty-drafts` | `routers/sessions/delete.rs::delete_empty_drafts` | deleteEmptyDrafts ← `layout/app-shell.tsx` (once on mount) | sessions | `jwt` Returns `{deleted, ids}`. |
| PATCH | `/api/sessions/{id}` | `routers/sessions/crud.rs::update_session` | updateSession ← `layout/app-shell.tsx`, `chat/chat-view.tsx`, `chat/chat-input.tsx`, `chat/session-toolbar.tsx`, `fleet/card-controls.tsx`, `lib/session-titles.ts`, `services/routines-runtime.ts`, `stores/app-store.ts`, `stores/discovered-models-store.ts`; raw apiFetch in `fleet/fleet-cards.tsx` (pinned), `layout/session-context-menu.tsx` (title), `layout/sidebar.tsx` (pinned, order_idx) | sessions | `jwt` Open-ended partial body (title, group_path, notes, model_name, project_path, permission_mode, tool, effort, account_id, sandbox, tool_overrides, pinned, order_idx…). The only way the renderer changes model/effort: a `send` carries no model, so the renderer waits for this PATCH before sending (`lib/session-config-sync.ts`). 409 JSON `{error:"linked_to_cli", message}` for terminal-linked rows. |
| DELETE | `/api/sessions/{id}` | `routers/sessions/delete.rs::delete_session` | deleteSession ← `layout/sidebar.tsx` | sessions | `jwt` Stops the turn, tears down worktree/container (not for a row open in a terminal), removes the row (or empties and keeps a terminal-linked one), resets or forgets the runtime log. Returns `{ok:true}`. |
| GET | `/api/sessions/{id}/detail` | `routers/sessions/detail_stats.rs::session_detail` | fetchSessionDetail ← `dashboard/fleet-panel/hooks/use-fleet-data.ts` | sessions | `jwt` Aggregate card (tokens, tools, todos, memory_items, plans). Polled every 5 s per session while the Fleet panel shows. |
| POST | `/api/sessions/{id}/stop` | `routers/sessions/lifecycle.rs::stop_session` | stopSession ← `layout/sidebar.tsx`, `fleet/fleet-cards.tsx`, `dashboard/fleet-panel/index.tsx`, `chat/chat-view.tsx` (bulk stop, with WS `abort`), `hooks/use-keyboard-shortcuts.ts` (with WS `abort`) | sessions | `jwt` Runtime **Stop**: ends the turn, cancels queued sends (`send_cancelled`), state `stopped`. Not the same as WS `abort` (Interrupt). Returns `{ok, status:"stopped"}`. |
| POST | `/api/sessions/{id}/restart` | `routers/sessions/lifecycle.rs::restart_session` | restartSession ← `fleet/fleet-cards.tsx`, `layout/sidebar.tsx`, `chat/chat-view.tsx` | sessions | `jwt` Stop, then status `idle`. |
| POST | `/api/sessions/{id}/reset` | `routers/sessions/lifecycle.rs::reset_session` | resetSession ← `fleet/card-controls.tsx`, `layout/sidebar.tsx` | sessions | `jwt` Stop + drops `claude_session_id` (kept for terminal-linked rows). Returns `{ok, status, claude_session_id}`. |
| POST | `/api/sessions/{id}/archive` | `routers/sessions/lifecycle.rs::archive_session` | archiveSession ← `hooks/use-keyboard-shortcuts.ts`, `fleet/fleet-roots.tsx`, `fleet/card-controls.tsx`, `dashboard/fleet-panel/index.tsx` | sessions | `jwt` Unarchive route exists, unused. |
| POST | `/api/sessions/{id}/fork` | `routers/sessions/lifecycle.rs::fork_session` | forkSession ← `layout/sidebar.tsx`, `fleet/fleet-cards.tsx` | sessions | `jwt` Returns the new session. |
| PATCH | `/api/sessions/{id}/budget` | `routers/sessions/rules_budget.rs::set_budget` | setBudgetLimit ← `fleet/card-controls.tsx` | sessions | `jwt` Body `{budget_limit: number \| null}`. |
| GET | `/api/sessions/{id}/activity` | `routers/sessions/inspect.rs::get_activity` | fetchSessionActivity ← `dashboard/fleet-panel/hooks/use-fleet-data.ts` | sessions | `jwt` `?kind&limit`. Polled every 5 s. `payload` is free-form JSON. |
| GET | `/api/sessions/{id}/memory` | `routers/sessions/memory.rs::get_memory` | fetchSessionMemory ← `workspace/panes/memories-view.tsx`, `dashboard/fleet-panel/hooks/use-fleet-data.ts` | sessions | `jwt` Includes items of other sessions on the same project (`from_other_session`). |
| POST | `/api/sessions/{id}/memory` | `routers/sessions/memory.rs::create_memory` | createSessionMemory ← `workspace/panes/memories-view.tsx`, `chat/message/stats-row.tsx` | sessions | `jwt` Body `{title, content, kind?}`. |
| DELETE | `/api/sessions/{id}/memory/{item}` | `routers/sessions/memory.rs::delete_memory` | deleteSessionMemory ← `workspace/panes/memories-view.tsx` | sessions | `jwt` |
| GET | `/api/sessions/{id}/rules` | `routers/sessions/rules_budget.rs::get_session_rules` | getSessionRules ← `chat/session-rules-chip.tsx` | sessions | `jwt` `{rules}`. |
| PUT | `/api/sessions/{id}/rules` | `routers/sessions/rules_budget.rs::set_session_rules` | setSessionRules ← `chat/session-rules-chip.tsx` | sessions | `jwt` Body `{rules}`; rewrites a marked block in the session's working-dir rule file. |
| GET | `/api/claude-sessions` | `routers/sessions/agent_catalog.rs::list_claude_sessions` | fetchClaudeSessions ← `agent/new-agent-dialog.tsx`, `chat/session-toolbar.tsx` | sessions | `jwt` `?path` optional; scans every Claude account's transcripts (can be slow). |
| GET | `/api/codex-sessions` | `routers/sessions/agent_catalog.rs::list_codex_sessions` | fetchCodexSessions ← `agent/new-agent-dialog.tsx` | sessions | `jwt` `?path` required. |
| POST | `/api/sessions/{id}/viewed` | `routers/cli_sessions.rs::viewed` | markViewed (`lib/cli-sessions.ts`) ← `hooks/use-mark-viewed.ts` | sessions | `jwt` Idempotent (first view recorded). |
| GET | `/events/status` | `routers/events.rs::status_stream` | EventSource in `layout/app-shell.tsx` (URL from `withApiTokenQuery`) | sessions | `tok` **SSE.** `event: status`, `data: {session_id, status}`, keep-alive comment `ping` every 30 s. API token in `?api_token=`. Not filtered by user. The renderer's `onmessage` never fires for a named event (see §4.3.5). |
| GET | `/api/sessions/{id}/claude-history` | `routers/sessions/agent_catalog.rs::claude_history` | fetchClaudeHistory ← `chat/chat-view.tsx` (when no stored messages and `claude_session_id` is set), `chat/session-toolbar.tsx` | chat | `jwt` The CLI's transcript as ChatMessage-shaped objects; the renderer filters "mixed shapes". |
| DELETE | `/api/sessions/{id}/messages` | `routers/sessions/lifecycle.rs::clear_messages` | clearSessionMessages ← `chat/chat-view.tsx` | chat | `jwt` 409 `linked_to_cli` for terminal-linked rows. |
| GET | `/api/sessions/{id}/memory-files` | `routers/sessions/memory.rs::get_memory_files` | raw apiFetch in `chat/chat-input.tsx` (`/memory` card) | chat | `jwt` Response put verbatim into a card (untyped). |
| GET | `/api/sessions/{id}/skills` | `routers/sessions/agent_catalog.rs::list_skills` | raw apiFetch in `chat/chat-input.tsx` (`/skills` card) | chat | `jwt` Provider inspector output, untyped card data. |
| GET | `/api/sessions/{id}/hooks` | `routers/sessions/agent_catalog.rs::list_hooks` | raw apiFetch in `chat/chat-input.tsx` (`/hooks` card) | chat | `jwt` Same. |
| GET | `/api/sessions/{id}/commands` | `routers/sessions/agent_catalog.rs::list_commands` | raw apiFetch in `chat/chat-input.tsx` (`/commands`, `/prompts` cards) | chat | `jwt` Same. |
| GET | `/api/sessions/{id}/messages` | `routers/messages.rs::get_messages` | fetchMessages ← `chat/chat-view.tsx` (open, `limit=50`; scroll-back with `before`), `services/ws/attach.ts` (reload on attach), `services/ws/resume.ts` (after `transcript_imported`), `fleet/fleet-roots.tsx`, `workflows/WorkflowsPage.tsx`, `workspace/panes/agent-pane.tsx`; also `studioApi.listMessages` (gated off) | chat | `jwt` `?limit` (default 50, clamped 1–200) `&before=<timestamp>` (strictly older). Oldest first. `content` and `usage_json` are JSON **strings**. A user row is stored under its send's `command_id`; the running turn's assistant row is a placeholder updated while it streams. |
| GET | `/api/runtime/commands` | `routers/runtime.rs::commands` | raw apiFetch in `chat/chat-input.tsx` (composer slash menu) | chat | `tok` Sends `?session_id&project_path&tool`; only `tool` is read. |
| POST | `/api/prompt/enhance` | `routers/prompt.rs::enhance` | enhancePrompt ← `chat/chat-input.tsx` | chat | `tok` Body `{session_id, prompt, project_path, tool, model}` (backend reads `session_id`, `prompt`). This build answers `{enhanced: <draft>, no_op: true}`. UI gated by feature `prompt_enhancer`. The other Enhance path is a WS `send` with `[fleet:enhance-prompt]`. |
| GET | `/ws/sessions` | `routers/chat_conn.rs::ws_entry` | `services/ws/socket.ts` via `lib/api/sockets.ts::createSessionsWebSocket` | chat | `jwt (query)` **WebSocket**, the multiplexed chat socket (§4.3). JWT in `?token=`, API token in `?api_token=`. |
| GET | `/api/sessions/stats/overview` | `routers/sessions/detail_stats.rs::stats_overview` | raw apiFetch in `chat/chat-input.tsx` (`/usage` card) | telemetry | `jwt` Untyped card data. |
| GET | `/api/sessions/stats/bulk` | `routers/sessions/detail_stats.rs::stats_bulk` | fetchBulkStats ← `layout/sidebar.tsx`; raw apiFetch in `chat/chat-input.tsx` (`?ids=<sid>`) | telemetry | `jwt` Map `session_id → {message_count, total_cost_usd, input_tokens, output_tokens, cache_tokens}`. |
| GET | `/api/metrics` | `routers/metrics.rs::fleet` | raw apiFetch in `stores/metrics-store.ts` | telemetry | `jwt` `?since=7d` (or another window). Polled every 15 s while the map is open. |
| POST | `/api/sessions/{id}/worktree/next-round` | `routers/sessions/crud.rs::next_round_worktree` | sessionNextRoundWorktree ← `git/branch-strip.tsx` | git | `jwt` Body `{base?}`. Returns `{ok, session, removedBranch}` (camelCase key). Overlaps the Tauri command `git_carve_next_round` (used for non-worktree folders). |
| GET | `/api/sessions/{id}/diff` | `routers/sessions/inspect.rs::get_diff` | raw apiFetch in `chat/chat-input.tsx` (`/diff` card) | git | `jwt` Diff text, can be large; rendered verbatim. |
| POST | `/api/git/clone` | `routers/sessions/repos.rs::clone_repository` | cloneRepository ← `chat/session-toolbar.tsx`, `stores/app-store.ts` | git | `jwt` Body `{url, branch?}`. Long-running synchronous clone into `~/.fleetify/clones/`. |
| POST | `/api/git/branches` | `routers/sessions/repos.rs::list_remote_branches` | listRemoteBranches ← `chat/session-toolbar.tsx` | git | `jwt` Body `{url}`; `git ls-remote`. |
| POST | `/api/git/check` | `routers/sessions/repos.rs::check_repo_accessible` | checkRepoAccessible ← `chat/git-source-tab.tsx` | git | `jwt` Body `{url}`; error body is git's stderr as text. |
| GET | `/api/fs/git` | `routers/workspace.rs::git_status` | apiGit (`workspace/panes/fs-api.ts`, backendFetch) ← `workspace/panes/diff-view.tsx` | git | `tok` `?path`. Overlaps the Tauri command `git_get_context`. |
| GET | `/api/fs/git/diff` | `routers/workspace.rs::git_diff` | apiGitDiff ← `workspace/panes/diff-view.tsx` | git | `tok` `?path&file&scope`. Overlaps the Tauri command `git_working_diff`. |
| GET | `/api/fs/dir` | `routers/workspace.rs::list_directory` | apiDir (`workspace/panes/fs-api.ts`, backendFetch) ← `workspace/panes/files-view.tsx` | files | `tok` `?path` (absolute host path). Also polled in the background. |
| GET | `/api/fs/file` | `routers/workspace.rs::read_file` | apiFile ← `workspace/panes/file-view.tsx`; raw backendFetch in `chat/message/tool-views.tsx` | files | `tok` `?path`. Content inline in JSON (editable files ≤ 16 MiB). |
| PUT | `/api/fs/file` | `routers/workspace.rs::write_file` | apiSave ← `workspace/panes/file-view.tsx` (re-exported by `workspace/workspace-panel.tsx`) | files | `tok` Body `{path, content}`, limit 64 MiB. A failure is a 200 with `{ok:false, error}`. |
| GET | `/api/fs/search` | `routers/workspace.rs::search_files` | searchProjectFiles ← `chat/chat-input.tsx` (`@` mentions) | files | `tok` `?root&q&limit`. |
| POST | `/api/ssh/test` | `routers/ssh.rs::test_target` | sshTest ← `chat/remote-ssh-panel.tsx` | misc (ssh) | `tok` Body `{host, user, port?, identity_file?}`; runs `ssh`. |
| POST | `/api/ssh/list-dir` | `routers/ssh.rs::list_dir` | sshListDir ← `chat/remote-ssh-panel.tsx` | misc (ssh) | `tok` Remote folder listing. |
| GET | `/api/ssh/known-hosts` | `routers/ssh.rs::known_hosts` | sshKnownHosts ← `chat/remote-ssh-panel.tsx` | misc (ssh) | `tok` Hosts from `~/.ssh/config`. |
| GET | `/api/docker/status` | `routers/docker.rs::status` | dockerStatus ← `chat/docker-container-panel.tsx` | misc (docker) | `tok` |
| GET | `/api/docker/containers` | `routers/docker.rs::containers` | dockerContainers ← `chat/docker-container-panel.tsx`, `chat/session-toolbar.tsx` | misc (docker) | `tok` |
| GET | `/api/docker/images` | `routers/docker.rs::images` | dockerImages ← `chat/docker-container-panel.tsx` | misc (docker) | `tok` |
| POST | `/api/docker/compose-scaffold` | `routers/docker.rs::compose_scaffold` | dockerComposeScaffold ← `chat/docker-container-panel.tsx` | misc (docker) | `tok` Writes a compose file on the host. |
| POST | `/api/docker/list-dir` | `routers/docker.rs::list_dir` | dockerListDir ← `chat/docker-container-panel.tsx` | misc (docker) | `tok` |
| POST | `/api/docker/probe-agent` | `routers/docker.rs::probe_agent` | dockerProbeAgent ← `chat/docker-container-panel.tsx` | misc (docker) | `tok` |
| GET | `/api/providers/scan` | `routers/providers/scan.rs::scan_providers` | apiScanProviders ← `hooks/use-provider-health.ts` (2 s loop, ≤ 10 min, after an install or sign-in), `onboarding/onboarding-chat.tsx`, `onboarding/sign-in-check.ts` | providers | `tok` `?refresh=1` forces a rescan (else ≤ 30 s cache). Fixed-key object: one bucket per agent (snake_case ids) + `ollama` + `env_keys`. |
| GET | `/api/providers/health` | `routers/providers/catalog.rs::http_health` | providers.fetchHealth (`lib/providers-api.ts`) ← `fleet/fleet-island-panel.tsx`, `hooks/use-provider-health.ts` | providers | `tok` Prewarmed HTTP-health cache. |
| GET | `/api/agents/scan` | `routers/providers/scan.rs::scan_agents_cached` | raw backendFetch in `stores/agent-scan-store.ts` | providers | `tok` `?refresh=1`; slow when forced (probes CLIs). |
| GET | `/api/agents/{id}/auth` | `routers/providers/scan.rs::agent_auth_status` | providers.agentAuthStatus ← `stores/cli-login-store.ts` (2.5 s poll during a sign-in), `cli-login/provider-key-form.tsx`, `chat/cli-login-card.tsx`, `onboarding/onboarding-chat.tsx` | providers | `tok` `?account_id`. |
| POST | `/api/providers/cloudflare/verify` | `routers/providers/cloudflare.rs::cloudflare_verify` | providers.cloudflareVerify ← `settings/models/cloudflare-config-card.tsx` | providers | `tok` Body `{token, account_id}` (a secret in the body). |
| GET | `/api/providers/{id}/accounts` | `routers/accounts.rs::list_accounts` | providers.listAccounts ← `settings/shared/accounts-manager.tsx`, `agent/new-agent-dialog.tsx` | providers | `jwt` `{accounts:[…]}`. |
| POST | `/api/providers/{id}/accounts` | `routers/accounts.rs::create_account` | providers.createAccount ← `settings/shared/accounts-manager.tsx` | providers | `jwt` Body `{label, kind?}`. |
| DELETE | `/api/providers/{id}/accounts/{account_id}` | `routers/accounts.rs::delete_account` | providers.deleteAccount ← `settings/shared/accounts-manager.tsx` | providers | `jwt` `?force=1`; 409 `{sessions}` while sessions use it. |
| POST | `/api/providers/{id}/accounts/{account_id}/default` | `routers/accounts.rs::set_default_account` | providers.setDefaultAccount ← `settings/shared/accounts-manager.tsx` | providers | `jwt` |
| GET | `/api/usage/accounts` | `routers/usage.rs::list_account_auth` | fetchAccountAuth ← `stores/usage-store.ts` | providers | `jwt` Each account's sign-in and billing, read from its CLI. `{accounts:[…]}`. |
| GET | `/api/agents/{id}/models` | `routers/providers/agent_models.rs::list_agent_models` | fetchAgentModels ← `stores/discovered-models-store.ts`, `chat/chat-view.tsx`, `onboarding/sign-in-check.ts` | models | `tok` `?cwd` (`refresh` also accepted). May start the agent for a probe (TTL-cached). `{models:[…], current}`; empty = discovery unavailable. |
| GET | `/api/providers/{id}/models` | `routers/providers/provider_models.rs::list_provider_models` | fetchProviderModels ← `stores/discovered-models-store.ts`, `settings/models/model-picker-checklist.tsx` | models | `tok` Proxies the provider's public model list (network). |
| GET | `/api/providers/ollama/suggestions` | `routers/providers/provider_models.rs::list_ollama_suggestions` | providers.ollamaSuggestions ← `settings/models/ollama-model-browser.tsx` | models | `tok` |
| POST | `/api/providers/catalog/revalidate` | `routers/providers/catalog.rs::revalidate_catalog` | revalidateCatalog ← `stores/discovered-models-store.ts` | models | `tok` Network probe, debounced. `{changed, probed, commit, tag}`. |
| GET | `/api/mcp/servers` | `routers/mcp.rs::list_servers` | listServers ← `stores/mcp-store.ts`; polled by `settings/mcp-section.tsx` during an OAuth sign-in | mcp | `tok` |
| POST | `/api/mcp/servers` | `routers/mcp.rs::add_server` | addServer ← `stores/mcp-store.ts` | mcp | `tok` Body `{name, config}`; config can hold headers/secrets. |
| PUT | `/api/mcp/servers/{name}` | `routers/mcp.rs::update_server` | updateServer ← `stores/mcp-store.ts` | mcp | `tok` Body `{config}`. |
| DELETE | `/api/mcp/servers/{name}` | `routers/mcp.rs::delete_server` | deleteServer ← `stores/mcp-store.ts` | mcp | `tok` |
| POST | `/api/mcp/servers/{name}/probe` | `routers/mcp.rs::probe_server` | probeServer ← `stores/mcp-store.ts`, `settings/mcp-section.tsx` | mcp | `tok` Connects to / starts the server. |
| POST | `/api/mcp/probe-all` | `routers/mcp.rs::probe_all` | probeAll ← `stores/mcp-store.ts` | mcp | `tok` Slow: probes every server. |
| GET | `/api/mcp/config-path` | `routers/mcp.rs::config_path` | getConfigPath ← `settings/mcp-section.tsx` | mcp | `tok` |
| POST | `/api/mcp/open-config` | `routers/mcp.rs::open_config` | openConfig ← `settings/mcp-section.tsx` | mcp | `tok` Side effect on the host: opens the file in the OS. |
| POST | `/api/mcp/servers/{name}/auth/start` | `routers/mcp.rs::auth_start` | startAuth ← `settings/mcp-section.tsx` | mcp | `tok` Returns `{ok, authorize_url}` (a failure is a 200 with `{ok:false, error}`). The system browser then calls the exempt `GET /api/mcp/auth/callback`. |
| POST | `/api/mcp/servers/{name}/auth/signout` | `routers/mcp.rs::auth_signout` | signOut (`lib/mcp-api.ts`) ← `settings/mcp-section.tsx` | mcp | `tok` |
| GET | `/api/mcp/providers/{id}` | `routers/mcp.rs::provider_status` | getProviderStatus ← `settings/integrations/provider-integration-tile.tsx` | mcp | `tok` Built-in connector providers (Google, Asana, Slack). |
| DELETE | `/api/mcp/providers/{id}` | `routers/mcp.rs::provider_disconnect` | disconnectProvider ← `settings/integrations/provider-integration-tile.tsx` | mcp | `tok` |
| POST | `/api/mcp/providers/{id}/connect` | `routers/mcp.rs::provider_connect` | connectProvider ← `settings/integrations/provider-integration-tile.tsx` | mcp | `tok` Body `{services}`; returns `authorize_url`. |
| POST | `/api/mcp/mcpb/inspect` | `routers/mcp.rs::mcpb_inspect` | inspectBundle ← `settings/mcp-section.tsx` | mcp | `tok` **Raw `application/octet-stream` body** (the `.mcpb`/`.dxt` file), limit 100 MiB. |
| POST | `/api/mcp/mcpb/install` | `routers/mcp.rs::mcpb_install` | installBundle ← `settings/mcpb-install-dialog.tsx` | mcp | `tok` Body `{id, user_config}`. |
| GET | `/api/marketplace/sources` | `routers/marketplace.rs::sources` | fetchSources ← `stores/plugin-store.ts` | marketplace | `jwt` |
| POST | `/api/marketplace/sources` | `routers/marketplace.rs::add_source` | addSource ← `stores/plugin-store.ts` | marketplace | `jwt` |
| DELETE | `/api/marketplace/sources/{id}` | `routers/marketplace.rs::delete_source` | deleteSource ← `stores/plugin-store.ts` | marketplace | `jwt` |
| PATCH | `/api/marketplace/sources/{id}` | `routers/marketplace.rs::patch_source` | setSourceEnabled ← `stores/plugin-store.ts` | marketplace | `jwt` `?enabled=` in the query, no body. |
| POST | `/api/marketplace/sources/{id}/refresh` | `routers/marketplace.rs::refresh_source` | refreshSource ← `stores/plugin-store.ts` | marketplace | `jwt` Network fetch. |
| GET | `/api/marketplace/plugins` | `routers/marketplace.rs::catalog_plugins` | listCatalog (`lib/plugin-api.ts`) ← `stores/plugin-store.ts` | marketplace | `jwt` Query filters. |
| GET | `/api/marketplace/plugins/{source}/{*path}` | `routers/marketplace.rs::catalog_plugin_detail` | getPluginDetail ← `marketplace/detail/PluginDetailPage.tsx` | marketplace | `jwt` Wildcard tail (`/` left unencoded). |
| GET | `/api/plugins` | `routers/plugins.rs::list_installed` | fetchInstalls ← `stores/plugin-store.ts` | plugins | `tok` |
| POST | `/api/plugins/install` | `routers/plugins.rs::install` | installPlugin ← `stores/plugin-store.ts` | plugins | `jwt` Long-running (fetch + materialize). Body includes what the user was shown. |
| GET | `/api/plugins/backups` | `routers/plugins.rs::list_backups` | listBackups ← `stores/plugin-store.ts` | plugins | `tok` |
| POST | `/api/plugins/{install_id}/uninstall` | `routers/plugins.rs::uninstall` | uninstallPlugin, uninstallScope ← `stores/plugin-store.ts`, `marketplace/install/UninstallDialog.tsx` | plugins | `tok` `?scope_type&scope_id` for a scoped uninstall. |
| POST | `/api/plugins/{install_id}/update` | `routers/plugins.rs::update` | applyUpdate ← `stores/plugin-store.ts` | plugins | `jwt` Long-running. |
| PATCH | `/api/plugins/{install_id}` | `routers/plugins.rs::patch_install` | setAutoUpdate ← `stores/plugin-store.ts` | plugins | `tok` Body `{auto_update}`. |
| POST | `/api/plugins/{install_id}/enabled` | `routers/plugins.rs::set_enabled` | setMasterEnabled ← `stores/plugin-store.ts` | plugins | `tok` Body `{enabled}`; rewrites files in the agents' homes. |
| POST | `/api/plugins/{install_id}/scope` | `routers/plugins.rs::set_scope` | setScope ← `stores/plugin-store.ts` | plugins | `tok` `?enabled=` in the query + body `{scope_type, scope_id}`. |
| GET | `/api/plugins/{install_id}/secrets` | `routers/plugins.rs::secrets_get` | getPluginSecrets ← `marketplace/detail/SecretsEditor.tsx` | plugins | `tok` Statuses only. |
| PUT | `/api/plugins/{install_id}/secrets` | `routers/plugins.rs::secrets_put` | setPluginSecrets ← `marketplace/detail/SecretsEditor.tsx` | plugins | `tok` Body `{secrets:{name:value}}` (secret values). |
| GET | `/api/runtime/templates` | `routers/runtime.rs::templates` | raw apiFetch in `agent/new-agent-dialog.tsx` (`?project_path`), `workflows/WorkflowsPage.tsx` | plugins | `tok` Built-in + plugin + library agent templates; the query is ignored. |
| GET | `/api/library/items` | `routers/library.rs::list_items` | listLibraryItems ← `stores/library-store.ts` | library | `tok` `?kind`. |
| POST | `/api/library/items` | `routers/library.rs::create_item` | createLibraryItem ← `stores/library-store.ts` | library | `tok` 400 (invalid) vs 409 (slug taken) matter to the UI. |
| PUT | `/api/library/items/{id}` | `routers/library.rs::update_item` | updateLibraryItem ← `stores/library-store.ts` | library | `tok` |
| DELETE | `/api/library/items/{id}` | `routers/library.rs::delete_item` | deleteLibraryItem ← `stores/library-store.ts` | library | `tok` |
| GET | `/api/prompts` | `routers/prompts.rs::list` | listPrompts (`lib/prompts-api.ts`) ← `chat/prompts-picker.tsx`, `chat/chat-input.tsx` | library | `tok` Library-authored + plugin prompts, flat list. |
| GET | `/api/fleet/rules` | `routers/fleet.rs::get_rules` | getFleetRules ← `settings-page.tsx`, `fleet/fleet-island-panel.tsx` | fleet | `tok` `{content}` of `~/.fleetify/FLEET.md`. |
| PUT | `/api/fleet/rules` | `routers/fleet.rs::set_rules` | setFleetRules ← `settings-page.tsx`, `fleet/fleet-island-panel.tsx` | fleet | `tok` Body `{content}`. |
| GET | `/api/fleet/agent-mode` | `routers/fleet.rs::get_agent_mode` | getFleetAgentMode ← `chat/fleet-mode-chip.tsx` | fleet | `jwt` `{mode: "ask" \| "full"}`. |
| PUT | `/api/fleet/agent-mode` | `routers/fleet.rs::set_agent_mode` | setFleetAgentMode ← `chat/fleet-mode-chip.tsx` | fleet | `jwt` Body `{mode}`. |
| GET | `/api/user/memory` | `routers/user.rs::list_memory` | listUserMemory ← `dashboard/fleet-panel/index.tsx` | fleet | `jwt` `?limit=200`. |
| POST | `/api/user/memory` | `routers/user.rs::create_memory` | createUserMemory ← `dashboard/fleet-panel/index.tsx` | fleet | `jwt` |
| PATCH | `/api/user/memory/{id}` | `routers/user.rs::update_memory` | updateUserMemory ← `dashboard/fleet-panel/index.tsx` | fleet | `jwt` |
| DELETE | `/api/user/memory/{id}` | `routers/user.rs::delete_memory` | deleteUserMemory ← `dashboard/fleet-panel/index.tsx` | fleet | `jwt` |
| GET | `/api/sessions/{id}/routing` | `routers/sessions/detail_stats.rs::get_session_routing` | raw apiFetch in `hooks/use-session-routing.ts` | routing | `jwt` `{ok, routing}`. |
| GET | `/api/routing/summary` | `routers/routing.rs::summary` | fetchRoutingSummary ← `dashboard/fleet-panel/hooks/use-routing-summary.ts` | routing | `jwt` Polled every 5 s. |
| GET | `/api/routing/models` | `routers/routing.rs::get_models` | getRoutingModels ← `settings/routers/router-card.tsx` | routing | `jwt` `{models:{router: model}}`. |
| PUT | `/api/routing/models` | `routers/routing.rs::set_model` | setRoutingModel ← `settings/routers/router-card.tsx` | routing | `jwt` Body `{router, model}`. |
| GET | `/api/cli-sessions/settings` | `routers/cli_sessions.rs::get_settings` | fetchCliSessionsEnabled (`lib/cli-sessions.ts`) ← `settings/general/terminal-sessions-card.tsx` | settings | `jwt` `{enabled}`. |
| PUT | `/api/cli-sessions/settings` | `routers/cli_sessions.rs::put_settings` | setCliSessionsEnabled ← `settings/general/terminal-sessions-card.tsx` | settings | `jwt` Body `{enabled}`. |
| GET | `/api/features` | `routers/features.rs::features` | loadServerFeatures (`lib/features/server-features.ts`) ← `App.tsx` | features | `tok` Once after sign-in. `{fleet, missions, auto_routing, prompt_enhancer, personas, studio, fleet_plan?}`; all `false` in this build. |
| GET | `/api/personas` | `routers/features.rs::personas` | loadPersonas (`lib/features/personas.ts`) ← `App.tsx` | features | `tok` `[]` in this build. |
| GET | `/ws/browser-url` | `routers/browser.rs::ws_url_handler` | `workspace/views/browser-view.tsx` | browser | `tok` **WebSocket**: down `{type:"url", url}`, up `{type:"navigate", url}`. API token in `?api_token=`; no JWT. |

#### 4.2.2 Called by the renderer, but not served by this repository's backend

These routes come from `FleetIntelligence::routes()` (`intelligence.rs`: "the Fleet hub's analyze, chat, plan and delegate; workflows; studio"). The open build's `BasicIntelligence` adds none, so they answer 404 here. The renderer hides their surfaces when `GET /api/features` reports the feature `false`; Studio is also switched off at build time (`lib/feature-flags.ts::STUDIO_ENABLED = false`).

| Method | Path | Renderer callers | Group | Gate |
|---|---|---|---|---|
| POST | `/api/fleet/chat` | askFleet (`lib/api/fleet.ts`) ← `dashboard/fleet-panel/index.tsx` | fleet | feature `fleet` |
| POST | `/api/fleet/plan` | planFleet ← `chat/chat-view.tsx` | fleet | `fleet` |
| POST | `/api/fleet/delegate` | delegateFleet ← `chat/chat-view.tsx`, `lib/fleet-hub.ts` | fleet | `fleet` |
| GET | `/api/fleet/delegate/{batch_id}` | getFleetBatch ← `dashboard/fleet-panel/batch-progress-card.tsx` (polled) | fleet | `fleet` |
| POST | `/api/fleet/analyze` | analyzeFleetResponse ← `chat/chat-view.tsx` | fleet | `fleet` |
| POST | `/api/dispatch/followup` | dispatchFollowUp, loaded by dynamic import in `chat/message/dispatch-result-card.tsx` | fleet | reachable only from a `dispatch_result` card |
| GET | `/api/studio/tools` | `studioApi.getTools` (`lib/studio-api.ts`) ← `studio/StudioComposer.tsx`, `settings/studio/studio-providers-section.tsx` | misc (studio) | `STUDIO_ENABLED` + feature `studio` |
| GET | `/api/studio/higgsfield/models?type=` | `studioApi.listModels` ← `studio/StudioSession.tsx`, `studio/StudioComposer.tsx` | misc (studio) | same |
| GET | `/api/studio/higgsfield/models/{id}` | `studioApi.getModel` ← `studio/StudioSession.tsx` | misc (studio) | same |
| GET | `/api/studio/higgsfield/account` | `studioApi.getAccount` ← `studio/StudioComposer.tsx` | misc (studio) | same |
| POST | `/api/studio/higgsfield/cost` | `studioApi.cost` ← `studio/StudioSession.tsx` | misc (studio) | same |
| POST | `/api/studio/higgsfield/generate` | `studioApi.generate` ← `studio/StudioSession.tsx` | misc (studio) | same |

#### 4.2.3 Helpers that are defined but never called

| Helper | Would call | Note |
|---|---|---|
| `lib/api/catalog.ts::listModels` | `GET /api/models` | The other `listModels` functions belong to voice (IPC) and Studio. |
| `lib/api/account.ts::pickFolder` | `GET /api/fs/pick` | The route is a stub that answers `{path:""}` (`routers/fs.rs`). Every folder picker uses the Tauri dialog (`electronAPI.openFolderDialog`), in local functions that are also named `pickFolder`. |
| `lib/api/session-info.ts::fetchSessionFiles` | `GET /api/sessions/{id}/files` | |
| `lib/api/memory.ts::updateSessionMemory` | `PATCH /api/sessions/{id}/memory/{item}` | |
| `lib/providers-api.ts::providers.renameAccount` | `PATCH /api/providers/{id}/accounts/{account_id}` | |
| `lib/api/sockets.ts::createChatWebSocket` | WS `/ws/chat/{sid}` | **No such route** in the backend. `services/ws-manager.ts` says it is "kept for any future debugging / fallback path". |

#### 4.2.4 React Query and polling

- React Query has one key: `["sessions"]` → `GET /api/sessions` (`components/layout/app-shell.tsx`), refetched every 5 s while the document is visible.
- Hand-written polls: routing summary every 5 s; the Fleet panel's per-session detail, activity and memory every 5 s; `/api/metrics` every 15 s while the map is open; `/api/providers/scan` every 2 s for up to 10 min after an install or sign-in; `/api/agents/{id}/auth` every 2.5 s while a CLI sign-in runs; `/api/fs/dir` in the background; MCP probe and server list while an OAuth sign-in completes; `/api/fleet/delegate/{id}` while a batch runs.

#### 4.2.5 Backend routes the renderer does not call

46 of 171: **27 public `/api` routes**, all 16 `/api/internal/*` routes, and 3 others.

| Router (file) | Not called | Count |
|---|---|---|
| `routers/sessions/mod.rs` | `GET /api/sessions/{id}`, `POST /api/sessions/{id}/start`, `POST /api/sessions/{id}/unarchive`, `GET /api/sessions/{id}/files` (dead helper), `PATCH /api/sessions/{id}/memory/{item}` (dead helper), `GET /api/git/repos` (the renderer uses the Tauri command `github_list_repos`) | 6 |
| `routers/cli_sessions.rs` | `GET /api/sessions/{id}/external` | 1 |
| `routers/groups.rs` | `GET /api/groups`, `POST /api/groups`, `DELETE /api/groups/{*path}` | 3 |
| `routers/fs.rs` | `GET /api/fs/validate`, `GET /api/fs/default`, `GET /api/fs/pick` (stub; dead helper) | 3 |
| `routers/workspace.rs` | `POST /api/fs/create`, `DELETE /api/fs/delete`, `POST /api/fs/rename` | 3 |
| `routers/providers/mod.rs` | `GET /api/models` (dead helper), `GET /api/providers/catalog` (the renderer uses the Tauri command `providers_list_catalog`) | 2 |
| `routers/accounts.rs` | `PATCH /api/providers/{id}/accounts/{account_id}` (dead helper) | 1 |
| `routers/metrics.rs` | `GET /api/metrics/sessions/{id}` | 1 |
| `routers/plugins.rs` | `POST /api/plugins` (`install_unsupported`) | 1 |
| `routers/library.rs` | `GET /api/library/items/{id}` | 1 |
| `routers/runtime.rs` | `GET /api/runtime/skills`, `GET /api/runtime/workflows` (both are stubs that answer `[]`) | 2 |
| `routers/mcp.rs` | `GET /api/mcp/auth/callback` (the system browser's redirect, not a renderer call), `POST /api/mcp/mcpb/inspect-url` | 2 |
| `routers/auth.rs` | `GET /api/auth/me` (the renderer uses the Tauri commands `auth_userinfo` / `auth_get_state`) | 1 |
| `routers/internal.rs` + `routers/browser.rs` | all of `/api/internal/*`: dispatch, spawn, memory (GET, POST), permission_prompt, mcp/permission (GET, POST), mcp/gw (GET, POST, DELETE), routing/reload, routing/test, providers/reload, providers/warm-health, accounts/http, browser/action. Callers are sidecars, agent CLIs and the shell. | 16 |
| `http.rs`, `routers/browser.rs` | `GET /healthz` (the shell polls it at startup), `POST /api/csp-report` (the browser sends these reports itself), WS `GET /ws/browser` (screencast; unused, §4.3.5) | 3 |

For the client crate: its scope is the 125 rows above. `GET /healthz` (`{status, version}`) and `GET /api/auth/me` are cheap extras a native app may want, for readiness and identity.

---

### 4.3 WebSocket

#### 4.3.1 Endpoint and connection setup

- **The chat socket**: `GET /ws/sessions` (`routers/chat.rs` → `routers/chat_conn.rs::ws_entry`). One socket per window carries every session (`services/ws-manager.ts`). URL: `ws://127.0.0.1:<port>/ws/sessions?token=<access token>&api_token=<api token>`. The guard checks Host, Origin and `api_token` before the upgrade; the JWT is checked after it (§4.1.2).
- **After the socket opens**, the renderer sends one `subscribe` for every session it follows, each with its `resume` position, then writes again every command not yet confirmed (`services/ws/socket.ts::openSharedSocket`).
- **Reconnect** (`services/ws/socket.ts::scheduleReconnect`): backoff of 1.5 s × 2ⁿ, capped at 30 s, with full jitter. A window keeps streaming turns on screen for 30 s without a socket (`RECONNECT_GRACE_MS`). The idle reaper unsubscribes a session after 5 min without activity, unless it is the active session, it is streaming, or it is the target of a dispatch. The renderer sends no application-level ping.
- **Server behavior** (`chat_conn.rs::Conn::handle`):
  - `subscribe` checks ownership for each id. Subscribing to a session already followed restarts its subscription, which sends a fresh `init`. `session_ids` may be an array or a single string.
  - `send` follows an owned session by itself. Every other command needs the session to be followed already; otherwise the reply is `{"type":"error","session_id":…,"error":"Forbidden or not found (<sid>)"}`.
  - A connection's commands are carried out in the order they arrive, each awaited before the next. The exception is `abort`, which runs in a task of its own.
  - Frames that aren't text, aren't JSON or have an unknown `type` are ignored.
- **The command envelope.** Every type except `subscribe`, `unsubscribe` and `ping` is a command, and carries `command_id` (the renderer uses `crypto.randomUUID()`) and `expires_at` (Unix ms). A frame without them gets a fresh id and an expiry 600 s ahead (`chat_conn.rs::command_of`). The renderer's TTLs are 600 s for `send` (`SEND_TTL_MS`), 30 s for every other command (`CONTROL_TTL_MS`), and the 30 s deadline for an Enhance. It keeps every command until the backend accepts or refuses it (`services/ws-resume.ts::PendingCommands`), and writes it again after a reconnect. A `send` or `abort` past its expiry is written once more as a probe: the backend answers `command_accepted {duplicate:true}` if it already had it, or `command_rejected {reason:"expired"}`.

#### 4.3.2 Outbound (renderer → backend)

| `type` | Fields besides `type` | Built in `ui/src` | Backend handling (`routers/chat_conn.rs` unless noted) |
|---|---|---|---|
| `subscribe` | `session_ids: string[]`, `resume?: {[sid]: {epoch, seq}}` | `services/ws/socket.ts::subscribeFrame`, sent from `ensureConnected` and from `openSharedSocket`'s `onopen` (every followed session); `services/ws/attach.ts::reattach` | Per id: ownership check, then `follow(sid, resume)`: a runtime subscription (`Supervisor::subscribe`) plus the SessionManager's notices. A refused id gets an `error` frame. The first frame back is `init`. |
| `unsubscribe` | `session_ids: string[]` | `services/ws/socket.ts::startIdleReaper`, `services/ws/controls.ts::disconnect` | Stops both forwarders and nothing else: a running turn goes on. |
| `send` | `session_id`, `message`, `images?: [{media_type, data (base64)}]`, `fleet_turn?: {auto_mode, roster: [{title, id, project, status}]}`, `resumed?: true`, `command_id`, `expires_at` | `services/ws/send.ts::send` (draws the user's bubble) and `::sendInternal` (Fleet, routines, the resume after a sign-in; adds `fleet_turn` and `resumed`); `services/ws/enhance.ts::enhance` (`message` = `[fleet:enhance-prompt]\n<draft>`); `services/ws/resume.ts::resumeAfterLogin` (`[fleet:resume]\n<text>`). UI callers: `chat/chat-view.tsx`, `command-palette.tsx`, `fleet/fleet-cards.tsx`, `services/routines-runtime.ts`, `chat/chat-input.tsx` and `workflows/WorkflowsPage.tsx` (Enhance). | Follows an owned session if needed. The text is `intelligence::send_text`: `message` as it is, or composed with `fleet_turn` in a build whose intelligence composes one. Empty text → `command_rejected {reason:"empty"}`. **`images` is ignored.** Then `Op::Send {text}`, queued behind a running turn. |
| `abort` | `session_id`, `command_id`, `expires_at` | `services/ws/controls.ts::abort`. UI callers: `chat/chat-view.tsx`, `command-palette.tsx`, `fleet/fleet-cards.tsx`, `workspace/panes/tasks-pane.tsx`, `hooks/use-keyboard-shortcuts.ts`, `services/routines-runtime.ts` | The session must be followed. `Op::Interrupt`, in a task of its own: ends the turn in flight and cancels its prompts, but leaves queued sends. Once accepted, sets `sessions.status` to `idle`. |
| `permission_response` | `session_id`, `id`, `approved`, `always`, `digest?`, `always_key?`, `command_id`, `expires_at` | `services/ws/controls.ts::sendPermissionResponse`; `digest` and `always_key` come from `noteDigest` / `takeAnswerFields` in `services/ws/commands.ts`. UI callers: `chat/chat-view.tsx`, `fleet/fleet-cards.tsx`, `fleet/fleet-roots.tsx` | Answers `tool_permission_request` and `permission_request`. An empty `id` is ignored (logged). A missing `digest` → `command_rejected {reason:"digest_mismatch"}`. Otherwise `Op::Answer {answer: {approved}, always_tool}`, where `always_tool` is `always_key` when `always && approved`. |
| `cursor_question_response` | `session_id`, `id`, `outcome` (the ACP outcome object), `digest?`, `command_id`, `expires_at` | `controls.ts::sendQuestionResponse` ← `chat/chat-view.tsx`, `fleet/fleet-cards.tsx` | `Op::Answer {answer: {outcome}}`; a missing `outcome` defaults to `{outcome:"cancelled"}`. |
| `cursor_plan_response` | same as above | `controls.ts::sendPlanResponse` ← `chat/chat-view.tsx`, `fleet/fleet-cards.tsx` | Same as above. |
| `ask_user_question_response` | `session_id`, `id`, `answered`, `answers: [{header?, question, selected: string[]}]`, `digest?`, `command_id`, `expires_at` | `controls.ts::sendAskQuestionResponse` ← `chat/chat-view.tsx`, `fleet/fleet-cards.tsx`, `fleet/fleet-roots.tsx` | `Op::Answer {answer: {answered, answers}}`. |
| `model_switch` | `session_id`, `model`, `command_id`, `expires_at` | `controls.ts::switchModel`. **Nothing in the UI calls it.** | `ControlOp::SetModel` → the driver calls `bridge.set_model`, then publishes `available_models_update`, or `error` "Model switch failed: …" (`services/session_runtime/driver.rs::control`). |
| `config_switch` | `session_id`, `config_id`, `value`, `command_id`, `expires_at` | `controls.ts::switchConfig`. **Nothing in the UI calls it.** | `ControlOp::SetConfig`: no frame on success, `error` on failure. |
| `auth_code` | `session_id`, `code`, `command_id`, `expires_at` | `controls.ts::sendAuthCode` ← `chat/auth-required-card.tsx` | Accepted as a command, then **ignored** by the driver ("No bridge takes a pasted sign-in code any more", `driver.rs::control`). |
| `ping` | — | **Never sent** by the renderer | Answered with `{"type":"pong"}`, which carries no `session_id`. |

**Counts:** the renderer builds 11 types (2 of them never called). The backend accepts 12: those 11 plus `ping`.

#### 4.3.3 Inbound (backend → renderer)

Every frame of a session carries `session_id`; the renderer routes frames by it (`services/ws/attach.ts::handleSharedEvent`). Frames the runtime logs also carry `seq`. Frames written straight to the connection carry none: `command_rejected`, `command_accepted {duplicate}`, the `Forbidden` error, and notices. Families: **runtime** (session runtime: attach, acknowledgements, state), **BridgeEvent** (`crates/fleetify-agents/src/event.rs::BridgeEvent::to_json`; the engine adds `session_id` and sometimes `continues`, `login_kind`, `account_id` in `engine/send_flow.rs`), **prompt** (a runtime `PromptSpec`: carries `id` and `digest`, is logged, is replayed on attach, and its answer echoes the digest), **dispatch** (Fleet's agent-to-agent work, published to the calling session's log with that session's `session_id`), **subagent**, and **other**.

| `type` | Family | Key fields (besides `session_id`, `seq`) | Emitted by | Handled in `ui/src` |
|---|---|---|---|---|
| `init` (attach) | runtime | `model: "pending"`, `epoch`, `seq`, `state`, `resumed`, `turn: {command_id, meta: {assistant_message_id, exchange_message_ids?}} \| null` | `crates/fleetify-session-runtime/src/wire.rs::attach_frame`: the first frame of every subscription | `services/ws/commands.ts::handleRuntimeFrame` → `services/ws/attach.ts::onAttach` (recognized by a numeric `epoch`) |
| `resync` | runtime | as `init`, without `model` | `wire.rs::attach_frame` (the subscription fell behind, or the log started a new epoch) | same |
| `command_accepted` | runtime | `command_id`, `kind` (`send` \| `interrupt` \| `stop` \| `answer` \| `control`), `queued`, `text` (send only); or `command_id` with `duplicate: true` and no `seq` | `wire.rs::record_frame` (from the log); `chat_conn.rs::report` (duplicate) | `handleRuntimeFrame` (settles the pending command) |
| `command_rejected` | runtime | `command_id`, `reason`: `expired` \| `stale_owner` \| `unknown_prompt` \| `digest_mismatch` \| `not_ready` \| `empty`; no `seq` | `chat_conn.rs::report`; `Conn::handle` (`empty`) | `handleRuntimeFrame` → a notice in the chat; a reattach for a refused `abort` or answer |
| `send_cancelled` | runtime | `command_id` | `crates/fleetify-session-runtime/src/actor/halt.rs` (a Stop cancelled a queued send) | `handleRuntimeFrame` → `sendNotRun` |
| `prompt_resolved` | runtime | `id \| null` | `wire.rs::record_frame` (a Decision record; automatic answers show no frame) | `handleRuntimeFrame`: closes the prompt card |
| `runtime_state` | runtime | `state` (11 values: `queued`, `preparing`, `running`, `waiting_approval`, `idle`, `parked`, `interrupted`, `capped`, `stopped`, `failed`, `archived`), `stage \| null` (`preparing`, `environment`, `container`, `agent`, `push`), `reason \| null` | `wire.rs::record_frame` | `handleRuntimeFrame`: acts only on `stopped` (ends a streaming view) |
| `status` | BridgeEvent | `status: "running" \| "done"`, `continues?` | `BridgeEvent::Status`; also `engine/exchange.rs`, and `services/session_runtime/driver.rs` after a turn's task panics | `services/ws/events/stream.ts::onStatus` (`done` finalizes the message) |
| `init` (agent) | BridgeEvent | `claude_session_id \| null`, `model`, `tools_count` | `BridgeEvent::Init` | `stream.ts::onInit`, which checks for the `claude_session_id` key |
| `message_delta` | BridgeEvent | `delta: {type: "text", text}` | `BridgeEvent::MessageDelta`; consecutive chunks are merged before logging (`crates/fleetify-session-runtime/src/coalesce.rs`: 50 ms, at most 16 KiB) | `stream.ts::onMessageDelta` (buffered per animation frame) |
| `thinking` | BridgeEvent | `text` | `BridgeEvent::Thinking` (merged the same way) | `stream.ts::onThinking` |
| `tool_start` | BridgeEvent | `tool_id`, `name`, `input` (JSON) | `BridgeEvent::ToolStart` | `services/ws/events/tools.ts::onToolStart` |
| `tool_update` | BridgeEvent | `tool_id`, `input` | `BridgeEvent::ToolUpdate` | `tools.ts::onToolUpdate` |
| `tool_end` | BridgeEvent | `tool_id`, `output` (string), `is_error` | `BridgeEvent::ToolEnd` | `tools.ts::onToolEnd` |
| `cost` | BridgeEvent | `usage` (any JSON object), `cost_usd`, `model`, `continues?` | `BridgeEvent::Cost` | `services/ws/events/usage.ts::onCost` |
| `error` | BridgeEvent / other | `error` | `BridgeEvent::Error`; `engine/exchange.rs`; `driver.rs` (a crash notice, a failed control); the runtime's `control_done`; `engine/dispatch_admit.rs` | `services/ws/events/session-auth.ts::onError` |
| `env` | BridgeEvent | `env: {…}` (free-form) | `BridgeEvent::Env` | `usage.ts::onEnv` |
| `turn_stats` | BridgeEvent | free-form fields flattened into the frame (`duration_ms`, `api_ms`, `ttft_ms`, `turns`, `stop_reason`, `denied`, `models[]`) | `BridgeEvent::TurnStats` | `usage.ts::onTurnStats` |
| `live` | BridgeEvent | `kind` (`retry` \| `compacting` \| `compacted` \| `fallback` \| `thinking` \| `idle`), `detail` | `BridgeEvent::Live` | `usage.ts::onLive` |
| `context` | BridgeEvent | `used`, `window` | `BridgeEvent::Context` | `usage.ts::onContext` |
| `usage` | BridgeEvent | `provider`, `billing`, `plan`, `windows[]` | `BridgeEvent::Usage` | `usage.ts::onUsage` |
| `citation` | BridgeEvent | `url`, `title`, `snippet` | `BridgeEvent::Citation` (Perplexity) | `stream.ts::onCitation` |
| `search_result` | BridgeEvent | `url`, `title`, `snippet`, `date` | `BridgeEvent::SearchResult` | `stream.ts::onSearchResult` |
| `available_models_update` | BridgeEvent | `models: [{id, label}]`, `current_model` | `BridgeEvent::AvailableModels`; also `driver.rs`, answering `model_switch` | `stream.ts::onAvailableModelsUpdate` |
| `slash_commands_update` | BridgeEvent | `commands: [{name, description}]` | `BridgeEvent::SlashCommands` | `stream.ts::onSlashCommandsUpdate` |
| `auth_required` | BridgeEvent | `provider`, `url`, `opened_in_browser` | `BridgeEvent::AuthRequired` | `session-auth.ts::onAuthRequired` |
| `login_required` | BridgeEvent | `provider`, `detail?`, `login_kind?`, `account_id?` (the last two added by `engine/send_flow.rs`) | `BridgeEvent::LoginRequired` | `session-auth.ts::onLoginRequired` |
| `compact_boundary` | BridgeEvent | `compact_metadata` | `crates/fleetify-agents/src/claude/parse.rs` | **not handled**: not in the union, dropped by the `default` branch |
| `tool_permission_request` | prompt | `id`, `digest`, `tool_name`, `tool_description \| null`, `command`, `input`, `can_always_allow`, `always_key?` | `services/session_runtime/prompts.rs::permission_prompt` | `services/ws/events/prompts.ts::onToolPermissionRequest` → answered with `permission_response` |
| `permission_request` | prompt | `id` (the call id), `digest`, `tool_name`, `input` | `engine/send_flow.rs`: the agentic runner's gate, adopted as a prompt; the raw BridgeEvent is not forwarded | `prompts.ts::onPermissionRequest` → `permission_response` |
| `ask_user_question` | prompt | `id`, `digest`, `questions: [{question, header?, multiSelect?, options: [{label, description?}]}]` | `prompts.rs::question_prompt`; `driver.rs` (Claude's AskUserQuestion) | `prompts.ts::onAskUserQuestion` → `ask_user_question_response` |
| `cursor_ask_question` | prompt | `id`, `digest`, plus the ACP request's own fields (`title?`, `questions[]`) | `engine/bridge_factory/user_turn.rs` + `prompts.rs::request_handler` | `prompts.ts::onCursorAskQuestion` → `cursor_question_response` |
| `cursor_create_plan` | prompt | `id`, `digest`, plus the request's fields (`name?`, `overview?`, `plan`, `todos`, `phases`) | same | `prompts.ts::onCursorCreatePlan` → `cursor_plan_response` |
| `dispatch_ack` | dispatch | `target_id`, `task`, `success`, `message`, `tool_card` | `engine/dispatched_turn.rs` | `services/ws/events/fleet-dispatch.ts::onDispatchAck` |
| `dispatch_progress` | dispatch | `target_id`, `phase` (`received` \| `starting` \| `running`), `auto_woken?` | `engine/dispatched_turn.rs` | `fleet-dispatch.ts::onDispatchProgress` |
| `dispatch_stream` | dispatch | `target_id`, `kind` (`message_delta` \| `thinking` \| `tool_start` \| `tool_end` \| `error` \| `cost`), `text?`, `tool_id?`, `tool_name?`, `is_error?`, `output?`, `total_tokens?` | `engine/dispatch_stream.rs` (not merged with other chunks) | `fleet-dispatch.ts::onDispatchStream` |
| `dispatch_result` | dispatch | `target_id`, `target_name`, `project_path`, `task`, `success`, `summary`, `artifacts?` | `engine/dispatch_result.rs`, `engine/dispatch_admit.rs`, `engine/dispatched_turn.rs` | `services/ws/events/fleet-results.ts::onDispatchResult` |
| `agent_context_injected` | dispatch | `session_ids`, `continues` | `engine/exchange.rs` | `fleet-results.ts::onAgentContextInjected` |
| `agent_results_injected` | dispatch | `count`, `request` | `engine/exchange.rs` | `fleet-results.ts::onAgentResultsInjected` |
| `dispatch_incoming` | dispatch | `text`, `timestamp?` | **nothing in this repository** | `fleet-results.ts::onDispatchIncoming` |
| `dispatch_permission_request` | dispatch | `request_id`, `agent_id`, `agent_name`, `tool_name`, `command` | **nothing** | `prompts.ts::onDispatchPermissionRequest` |
| `dispatch_permission_resolved` | dispatch | `request_id`, `approved` | **nothing** | `prompts.ts::onDispatchPermissionResolved` |
| `agent_report` | dispatch | `agent_id`, `agent_name`, `message`, `level` | **nothing** | `fleet-results.ts::onAgentReport` |
| `agent_stopped` | dispatch | `target_id`, `name` | **nothing** | `fleet-results.ts::onAgentStopped` |
| `agent_restarted` | dispatch | `target_id`, `name` | **nothing** | `fleet-results.ts::onAgentRestarted` |
| `spawn_form` | dispatch | `request_id`, `draft`, `gaps`, `status`, `created_session_id?`, `title?`, `error?`, `clamp_refused?` | **nothing in the open build** (`services/spawn.rs` describes "staff directive → spawn_form WS event") | `fleet-dispatch.ts::onSpawnForm` |
| `subagent_start` | subagent | `task_id`, `tool_use_id`, `description`, `task_type` | **nothing** | `tools.ts::onSubagentStart` |
| `subagent_progress` | subagent | `task_id`, `description`, `total_tokens`, `tool_uses`, `duration_ms`, `last_tool_name` | **nothing** | `tools.ts::onSubagentProgress` |
| `subagent_end` | subagent | `task_id`, `status`, `summary`, `total_tokens`, `tool_uses`, `duration_ms` | **nothing** | `tools.ts::onSubagentEnd` |
| `routed` | other | `agent`, `model`, `effort`, `requested_effort` | `engine/routing_ctx.rs` (Auto turns) | `usage.ts::onRouted` |
| `container_setup` | other | `step` (`pull` \| `start` \| `verify`), `detail`, `pct \| null` | `engine/turn_cwd.rs` | `services/ws/events/compaction.ts::onContainerSetup` |
| `container_setup_done` | other | `error \| null` | `engine/turn_cwd.rs` | `compaction.ts::onContainerSetupDone` |
| `compaction_status` | other | `state: "starting"`, `provider`, `command` | `services/compactor/events.rs` | `compaction.ts::onCompactionStatus` |
| `compaction_progress` | other | `pct`, `phase` | `services/compactor/events.rs` | `compaction.ts::onCompactionProgress` |
| `compaction_done` | other | `provider`, `pre_chars`, `post_chars`, `pre_message_count`, `compact_at`, `model`, `trigger`, `summary`, `summary_message_id`, `error` | `services/compactor/events.rs` | `compaction.ts::onCompactionDone` |
| `external_open` | other | `open`, `where`, `state`, `release`, `can_copy`, `reason?` | `services/cli_sessions/guard.rs::refusal_event`, plus the Enhance refusal | `session-auth.ts::onExternalOpen`; it also fails a pending Enhance |
| `transcript_imported` | other (notice) | `count`, `removed` | `services/cli_sessions/importer.rs` via `SessionManager::send_to_session_ws`. **Not logged**: no `seq`, never replayed | `session-auth.ts::onTranscriptImported` → `services/ws/resume.ts::refreshMirror` |
| `enhance_done` | other | `text` | **nothing in this repository** | `services/ws-manager.ts::handleEvent` (Enhance branch) → `services/ws/enhance.ts::finalizeEnhance`. In this build an Enhance finishes on `status: done`. |
| `pong` | other (connection) | — (no `session_id`) | `chat_conn.rs`, answering `ping` | ignored by `handleSharedEvent` |
| `error` (connection) | other (connection) | `error: "Unauthorized — missing or invalid token"`, no `session_id`; the socket then closes | `chat_conn.rs::ws_entry` | `handleSharedEvent` → `retryAuth` (a forced token refresh, at most every 30 s) |
| `error` (refusal) | other (connection) | `session_id`, `error: "Forbidden or not found (<sid>)"`, no `seq` | `chat_conn.rs::refuse` | `session-auth.ts::onError` |

**Counts:** `types/chat.ts` (`WSServerMessage`) lists **56** inbound types. The backend can send **2 more**, `compact_boundary` and `pong`: **58** in all. **11** of the 56 have no emitter in this repository, so the open build sends **47** distinct types.

#### 4.3.4 Messages and fields present on one side only

**In the renderer only** (typed and handled; nothing in this repository sends them):
- Types: `subagent_start`, `subagent_progress`, `subagent_end`, `dispatch_incoming`, `dispatch_permission_request`, `dispatch_permission_resolved`, `agent_report`, `agent_stopped`, `agent_restarted`, `enhance_done`, `spawn_form`. An intelligence other than `BasicIntelligence` can publish frames: `FleetIntelligence::fleet_turn_ended` gets an `Emitter`. So `spawn_form`, and perhaps `enhance_done`, may come from there. For the others there is no trace in the backend, and they may be legacy (open question).
- Fields: `parent_task_id` on `message_delta`, `thinking` and `tool_*`; `tool_kind` on `tool_start`; `summary_at` on `compaction_done`; `agent_name` on `dispatch_progress`, which `WSDispatchProgress` declares required; `error` on `dispatch_stream`, where the backend sends the text in `text`.

**In the backend only:**
- Types: `compact_boundary`, which the renderer drops silently, and `pong`.
- Fields:
  - `init.claude_session_id` and `init.tools_count`: not in `WSInitMessage`; the renderer tests `"claude_session_id" in data`.
  - `command_rejected.reason = "empty"`: handled (`SEND_EMPTY`), but missing from the TypeScript comment and from `docs/AGENT_BRIDGES.md`.
  - `dispatch_ack.message`.
  - `cost.usage`: any JSON, while `WSCost` says `Record<string, number>`.
- Outbound:
  - `ping`: the backend accepts it, the renderer never sends it.
  - `send.images`: the renderer sends base64 images, the backend drops them.
  - `model_switch` / `config_switch`: the backend handles them, the UI never sends them.
  - `auth_code`: sent, but a no-op.
  - `enhance_prompt`: listed as a type in `docs/AGENT_BRIDGES.md` §4.3; on the wire it is a `send` whose `message` starts with the marker.

#### 4.3.5 Other sockets and streams

| Stream | Endpoint | Credentials | Frames | Renderer |
|---|---|---|---|---|
| SSE | `GET /events/status` (`routers/events.rs`) | `api_token` query or header; no JWT | `event: status`, `data: {"session_id", "status"}` for every status change (`SessionManager::emit_status`), plus a `:ping` comment every 30 s. **Not filtered by user**: every subscriber gets every session's change. Status values come from the SessionManager (`idle`, `running`, `stopped`, `error`, …); TypeScript's `SessionStatus` is `running \| waiting \| idle \| error \| starting \| stopped`. | `components/layout/app-shell.tsx`: an `EventSource` with an `onmessage` handler that calls `updateSession(id, {status})`, and reconnect backoff from 1 s to 30 s. **That handler never fires**: a named event (`event: status`) dispatches to `addEventListener("status")`, never to `onmessage`, and nothing in `ui/src` adds such a listener. Statuses in the sidebar actually come from the 5 s `GET /api/sessions` poll. |
| WebSocket | `GET /ws/browser-url` (`routers/browser.rs::ws_url_handler`) | `api_token` query; no JWT | Down: `{type: "url", url}`, the current URL on connect, then on every navigation of the agent's browser. Up: `{type: "navigate", url}`. | `components/workspace/views/browser-view.tsx` |
| WebSocket | `GET /ws/browser` (`routers/browser.rs::ws_handler`) | `api_token` query | Down: binary JPEG frames, plus `hover` / `picked` replies. Up: JSON `click`, `scroll`, `type`, `key`, `resize`, `hover`, `pick`, `navigate`, `back`, `forward`, `reload`. | **Not used.** The panel is a native webview driven by the Tauri `browser_embed_*` commands. |
| Terminal / PTY | — (not the backend) | Tauri IPC | `pty_spawn`, `pty_write`, `pty_resize`, `pty_kill`, `pty_buffer`, plus `pty:data` events | `components/workspace/xterm-shell.tsx` (`window.electronAPI.ptySpawn` / `onPtyData`). CLI sign-in terminals go the same way (`startAgentLogin`, `submitLoginInput`). |
| Telemetry | — | — | The renderer streams nothing to the backend. PostHog is called directly by `lib/posthog.ts` once the user opts in; its settings go through the Tauri `telemetry_*` commands. | — |

---

### 4.4 Session lifecycle calls

The first native milestone needs the calls below: a live session list, and a headless example that prints one session's events.

#### 4.4.1 Listing sessions

1. `DELETE /api/sessions/empty-drafts`, once at startup (`components/layout/app-shell.tsx`).
2. `GET /api/sessions` (`jwt`) returns `Session[]` without archived rows. Each element is the `sessions` DB row (`models/session.rs::Session`, 56 fields: `id`, `title`, `project_path`, `group_path`, `tool`, `status`, `model_name`, `permission_mode`, `effort`, `pinned`, `order_idx`, `claude_session_id`, `archived_at`, `external_*`, …). The renderer refetches it every 5 s while visible (React Query `["sessions"]`) and merges it into `stores/app-store.ts`.
3. Live status: `/events/status` was meant to carry it, but the renderer's handler doesn't fire (§4.3.5). For subscribed sessions, the socket also carries `runtime_state`.

#### 4.4.2 Opening a session (`components/chat/chat-view.tsx`)

1. `GET /api/sessions/{id}/messages?limit=50`: the newest 50 rows, oldest first, with `content` as a JSON string. If there are none and the row has a `claude_session_id`, `GET /api/sessions/{id}/claude-history` instead.
2. At the same time, `wsManager.ensureConnected(id)`: open the shared socket if needed (`/ws/sessions?token=…&api_token=…`), then send `{"type":"subscribe","session_ids":[id]}`, with `"resume":{id:{epoch,seq}}` when the window already has a position.
3. `POST /api/sessions/{id}/viewed`, from `hooks/use-mark-viewed.ts`, for terminal-linked rows.
4. Older pages, on scroll: `GET /api/sessions/{id}/messages?limit=50&before=<oldest message's timestamp>`.

#### 4.4.3 Subscribing and resuming

Server: `routers/chat_conn.rs::follow`, `crates/fleetify-session-runtime/src/supervisor/subscription.rs`. Client: `services/ws/attach.ts`, `services/ws-resume.ts`.

- **First frame:** `init {model:"pending", epoch, seq, state, resumed, turn}`.
  - `resumed: true`: the frames after the position the window asked for follow; nothing else.
  - `resumed: false` with a `turn`: the position is just before the turn's first record, and the turn's frames, its open prompts included, replay from its start. The renderer clears the streaming view and the prompt cards, reloads `…/messages?limit=50` without the rows named by `turn.meta.assistant_message_id` and `exchange_message_ids`, marks the session streaming, and applies the replay.
  - `resumed: false`, no turn: the position is the newest, and nothing follows. The renderer reloads the transcript if it had a position before, or showed the session as streaming.
- **Then** every logged frame carries `seq`, which grows by one per log record within an epoch. The client's rule (`SeqTracker.accept`):
  - no `seq` → apply;
  - `seq <= last` → duplicate, drop;
  - `seq == last + 1` → apply;
  - `seq > last + 1` → a gap: apply and move the position. Gaps are normal: records that show no frame, such as automatic answers to prompts, still take a number.
- **`resync`** has the same fields as `init` (without `model`). It comes when a subscription fell behind (the subscriber buffer holds 1,024 frames) and the log no longer holds its position, or when the log started a new epoch. The window then shows the session afresh.
- **Reconnecting:** open again, `subscribe` every followed session with `resume: {sid: {epoch, seq}}`, then write again every unconfirmed command under its own `command_id`. The backend runs each once; a command it already had gets `command_accepted {duplicate:true}`.
- **Retention:** the log keeps at most 5,000 records per session and cuts back to 1,000 (`RuntimeConfig`). An idle actor is dropped after 600 s. The log lives in `fleet-runtime.db`.

#### 4.4.4 Sending

- **Before sending:** a model or effort change is a `PATCH /api/sessions/{id}`. The renderer waits for it to commit (`lib/session-config-sync.ts::awaitConfigPatch`), because `send` carries no model. It also waits, up to 5 min, for the previous turn's view to clear (`services/ws/resume.ts::waitForStreamingClear`); the backend would queue the send anyway.
- **The frame:** `{"type":"send","session_id":id,"message":"…","command_id":"<uuid>","expires_at":<now + 600000>}`.
- **What comes back** for a typical Claude Code turn. The middle part varies by agent; this order is an illustration:
  1. `command_accepted {command_id, kind:"send", queued, text, seq}`. `queued` is `true` when a turn is already running.
  2. `runtime_state {state:"preparing"}`, then `{state:"running"}`.
  3. Optional: `routed` (Auto); `container_setup` … `container_setup_done` (the first turn of a `docker-run` session); or `external_open` alone, when a terminal holds the session and the send is refused.
  4. `init` (agent: `claude_session_id`, `model`, `tools_count`), `env`, `usage`, `live`.
  5. The stream: `message_delta`, `thinking`, `tool_start` / `tool_update` / `tool_end`. A prompt (`tool_permission_request`, …) moves the state to `waiting_approval`; its answer brings `prompt_resolved` and `running` again.
  6. `cost`, `context`, `turn_stats`, `status {status:"done"}`.
  7. `runtime_state {state:"idle"}`, or `failed` (with `stage` and `reason`), `interrupted`, `stopped`, `capped`.
  
  Along the way: `error {error}`, and `login_required` / `auth_required` when the agent isn't signed in.
- **What is stored:** the user's message under the id `command_id`; an assistant placeholder row (`turn.meta.assistant_message_id`), updated while the turn streams (`engine/send_flow.rs`).
- **Refusals:** `command_rejected {reason}`: `expired` (past `expires_at`), `not_ready`, `empty` (no text), `stale_owner`.

#### 4.4.5 Stopping

- **WebSocket** `{"type":"abort","session_id":id,"command_id":…,"expires_at":<now + 30000>}` is an **Interrupt**. It ends the turn in flight (5 s grace, then the turn is cut off), cancels its prompts and keeps the queued sends. The reply is `command_accepted {kind:"interrupt"}`, and `sessions.status` becomes `idle`. The renderer ends its view at once (`endTurnView`). The main chat Stop uses this path (`components/chat/chat-view.tsx`).
- **REST** `POST /api/sessions/{id}/stop` is a **Stop**. It also cancels the queued sends (one `send_cancelled` each) and moves the session to `stopped` (`runtime_state {state:"stopped"}`). A forced stop sends no `status` frame; the renderer ends its view on `runtime_state: stopped`. The sidebar and the Fleet cards use this path; the keyboard shortcut and bulk stop send both.
- `POST /api/sessions/{id}/restart` is a Stop followed by status `idle`. `POST /api/sessions/{id}/reset` also forgets the upstream conversation.

#### 4.4.6 The smallest headless sequence (milestone 1)

```text
# credentials: API token (always in release), JWT (unless a debug backend runs with FLEETIFY_NOAUTH=1)
GET  http://127.0.0.1:8765/api/sessions
     X-Fleetify-Token: <tok>
     Authorization: Bearer <jwt>
WS   ws://127.0.0.1:8765/ws/sessions?token=<jwt>&api_token=<tok>      (no Origin header)
 →   {"type":"subscribe","session_ids":["<sid>"]}
 ←   {"type":"init","session_id":"<sid>","model":"pending","epoch":E,"seq":S,"state":"idle","resumed":false,"turn":null}
 →   {"type":"send","session_id":"<sid>","message":"hello","command_id":"<uuid>","expires_at":<unix ms>}
 ←   {"type":"command_accepted","command_id":"<uuid>","kind":"send","queued":false,"text":"hello","session_id":"<sid>","seq":S+1}
 ←   {"type":"runtime_state","state":"preparing",…}  …  {"type":"message_delta","delta":{"type":"text","text":"…"},"session_id":"<sid>","seq":…}
 ←   …  {"type":"status","status":"done",…}  {"type":"runtime_state","state":"idle",…}
```

To keep the list live: poll `GET /api/sessions` (the renderer polls every 5 s), or read `/events/status` with an SSE client that handles named events (`event: status`).

---

### 4.5 Observations

#### 4.5.1 Endpoints that overlap Tauri commands

| Backend | Tauri command (`src-tauri/src/app_commands.rs`) | What the renderer uses |
|---|---|---|
| `GET /api/fs/pick` (a stub that answers `{path:""}`) | `dialog_open_folder` (`electronAPI.openFolderDialog`) | IPC; the REST helper is dead |
| `GET /api/providers/catalog` | `providers_list_catalog` | IPC |
| `GET /api/git/repos` | `github_list_repos` (`electronAPI.github.listRepos`) | IPC |
| `GET /api/auth/me` | `auth_userinfo`, `auth_get_state` | IPC |
| `GET /api/fs/default`, `GET /api/fs/validate` | `fs_get_project_root` | IPC; the REST routes are unused |
| `GET /api/fs/git`, `GET /api/fs/git/diff`, `GET /api/sessions/{id}/diff` | `git_get_context`, `git_working_diff` | Both: REST in the diff pane and the `/diff` card, IPC in the new-agent dialog and the keyboard shortcuts |
| `POST /api/sessions/{id}/worktree/next-round` | `git_carve_next_round` | Both: REST for worktree sessions, IPC for plain folders (`components/git/branch-strip.tsx`, `components/git/branch-picker-menu.tsx`) |
| `POST /api/mcp/open-config` (the backend opens the file in the OS) | `open_in_editor`, `shell_open_path` | REST |
| `GET /api/providers/scan` (`antigravity_sdk` bucket) | `shell_check_python_runtime` | Both |
| Provider API keys: the shell writes them to the keychain, then calls `/api/internal/providers/reload` with the shell secret | `providers_set_key`, `providers_get_key_preview`, `providers_delete_key`, … | IPC |

Several features need the shell no matter what: the keychain, OIDC sign-in, git with credentials, PTYs, dialogs, Ollama management, router keys and the browser embed. `fleetify-client` covers only HTTP and WebSocket; a native shell has to re-implement the Tauri side, or the backend has to expose it.

#### 4.5.2 Renderer-only conveniences and dead code

- **Dead:** `createChatWebSocket` (`/ws/chat/{sid}` doesn't exist), `pickFolder`, `listModels`, `fetchSessionFiles`, `updateSessionMemory`, `providers.renameAccount` (§4.2.3). WebSocket `switchModel` / `switchConfig` have no caller, and `auth_code` is a no-op.
- **Slash cards** (`/skills`, `/hooks`, `/commands`, `/prompts`, `/diff`, `/memory`, `/usage`) fetch inspector routes and drop the JSON into a card as it is (`components/chat/chat-input.tsx::fetchAndPushCard`). No type exists for those responses.
- **Workarounds that live in the renderer:**
  - `awaitConfigPatch`: orders a PATCH before the next send.
  - `waitForStreamingClear`: polls every 100 ms, for at most 5 min.
  - Optimistic bubbles, kept across transcript reloads.
  - `refreshMirror` after `transcript_imported`.
  - Swallowing the stream while an Enhance runs.
  - The sign-in resume marker `[fleet:resume]`.
  - Stop: a local `endTurnView`, plus, in places, both `abort` and `POST /stop`.
  
  A native client has to reproduce these, or the API has to absorb them.

#### 4.5.3 What a typed Rust client will find hard

- **Untyped JSON:**
  - Message `content` and `usage_json` are JSON *strings*; so is `Session.tool_overrides`.
  - Most non-session handlers return `Json<Value>` built with `json!`.
  - Frame payloads: `env.env`, `turn_stats` (flattened), `live.detail`, `usage.windows`, `cost.usage`, `turn.meta`, `tool_*.input`, `compact_boundary.compact_metadata`, and `cursor_*` prompts, which carry the agent request's own fields.
  - REST payloads: `activity.payload`, the card routes and `claude-history` ("mixed shapes").
- **Overloaded or ad hoc shapes:**
  - Two `init` shapes.
  - `error` from several sources (bridges, the engine, the driver, the runtime, the connection), with or without `session_id` and `seq`.
  - `command_accepted` with or without `seq` and `duplicate`.
  - `turn_stats` flattened where `env` nests.
  - `removedBranch` in camelCase in an otherwise snake_case API.
  - `/api/providers/scan`'s fixed key per agent.
  - Failures answered `200 {ok:false}`: `PUT /api/fs/file`, `mcp …/auth/start`, the mcpb routes.
- **Error bodies:**
  - Plain text: `ApiError`, `AuthError`, the guard.
  - JSON 409s: `{error:"linked_to_cli", message}`; `{sessions}` on account delete.
  - Renderer helpers also look for `{detail}` or `{detail:{message}}` (`lib/plugin-api.ts`, `lib/api/ssh.ts`, `lib/mcp-api.ts`).
- **Two state vocabularies:** `sessions.status` (REST, SSE) and the runtime's `state` plus `stage` (WebSocket).
- **The auth split isn't visible in the path**: `/api/plugins` is `tok` while `/api/plugins/install` is `jwt`; `/api/fleet/rules` is `tok` while `/api/fleet/agent-mode` is `jwt`. The client needs a per-endpoint flag; §4.2 tags each row.
- **In-band markers** in `send.message`: `[fleet:enhance-prompt]`, `[fleet:resume]`, `[fleet:compaction]`, `[fleet:auto-intro]` (`engine/mod.rs`). They deserve explicit options in a typed API. The model isn't part of `send`.
- **Silent drops:** `send.images` (backend), named SSE events (renderer), `compact_boundary` (renderer).
- **Mutations in the query string** (`PATCH /api/marketplace/sources/{id}?enabled=`, `POST /api/plugins/{id}/scope?enabled=`), and a wildcard path tail (`/api/marketplace/plugins/{source}/{*path}`).
- **Paging by timestamp:** `before` means strictly older (`timestamp < ?`), while each page is ordered by `timestamp DESC, rowid DESC`. `routers/messages.rs` notes that rows imported from a CLI transcript often share a timestamp. So a row that shares the timestamp of a page's oldest row, but fell off that page, is skipped by the next request. This follows from the SQL; it wasn't reproduced.
- **Single-user assumptions:** the status SSE isn't filtered by user, and `tok` routes act on global state (MCP registry, plugins, library, workspace files).
- **No schema or versioning.** `/healthz` reports `{status, version}` only. The intelligence-provided routes (§4.2.2) answer 404 here; check `/api/features` before calling them.

#### 4.5.4 Where the docs and the code disagree (`docs/AGENT_BRIDGES.md`)

- §4.2 places `BridgeEvent::to_json()` in `bridges/mod.rs`; it now lives in `crates/fleetify-agents/src/event.rs`.
- §4.5 says the agentic runner awaits `/api/chat/permission_response`. No such route exists: the gate is a runtime prompt (`permission_request`) answered with WebSocket `permission_response` (`engine/send_flow.rs`). The doc comment on `BridgeEvent::PermissionRequest` has the same stale reference.
- §4.3 lists `enhance_prompt` as an outbound type, and gives `command_rejected` reasons without `empty`.
- §4.3 lists the `subagent_*` family as inbound frames, but nothing in this repository emits them. The same holds for `dispatch_incoming`, `dispatch_permission_*` and `agent_report` / `agent_stopped` / `agent_restarted`, which the renderer also handles.
- §4.3 describes `auth_code` as a live command; the driver ignores it.

#### 4.5.5 Open questions

1. Are `subagent_*`, `dispatch_incoming`, `dispatch_permission_*`, `agent_report` / `agent_stopped` / `agent_restarted`, `enhance_done` and `spawn_form` emitted by another intelligence (through its `Emitter`), or are they legacy? Until that is known, the client should model them as optional.
2. Is the SSE named-event mismatch known? Should `fleetify-client` read `/events/status`, poll `GET /api/sessions`, or should the backend send unnamed events?
3. How will a native app get the API token and the OIDC access token: embed the backend in-process and port `shell::auth`, or something else? A standalone headless example works today only against its own `serve()` or a debug `FLEETIFY_NOAUTH=1` backend.
4. Should `send.images` be in the typed API while the backend drops images? Should `model_switch` / `config_switch` be exposed, given the renderer changes models through PATCH?
5. Are the intelligence-provided routes (§4.2.2) in the client crate's scope, behind `/api/features`?
6. Is the message-paging boundary (§4.5.3) a real bug worth fixing before a second client depends on it?
