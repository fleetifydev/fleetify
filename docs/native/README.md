# Native apps: Phase 1 (architecture)

> **Status (2026-12-24): all eight milestones are written,** each on top of the one
> before: `refactor/desktop-crate`, `refactor/host-client`,
> `refactor/viewmodel-content`, `build/design-tokens`, `build/gpui-skeleton`,
> `build/macos-skeleton`, `ci/native`. Each has a draft pull request; none is
> merged. M7's jobs have built and started the macOS app on a Mac and the GPUI app
> on Windows. Nobody has used either there yet
> ([what to do on a Mac first](#running-the-macos-app)).
> The real screens follow in [Phase 2](SCREENS.md).
> The plan was written on 2026-12-07 and checked against `main` at `e4a04c0a` on
> 2026-12-23; [what changed](#changes-since-the-first-version) is listed below.

Fleetify is moving from one Tauri + React app to native UIs over a shared Rust
core: **SwiftUI on macOS** (AppKit and Metal where SwiftUI falls short), **GPUI
on Windows and Linux**. **Tauri is retired:** the native apps replace the Tauri
app, which keeps shipping and working as it does today until they do
([ADR-0001](adr/0001-ui-per-platform.md)).

Phase 1 is architecture only: write the decisions down, set up the crate
boundaries, split the desktop logic that doesn't need Tauri out of
`src-tauri`, set up the view model pattern, and ship two empty but working app
skeletons. Real screens and animations come in the next phase.

**Success at the end of the phase:** both skeleton apps boot the core and show
the live session list; the Tauri app runs unchanged and passes its existing
tests.

- [Decisions (ADRs)](#decisions)
- [Target architecture](#target-architecture)
- [Changes since the first version](#changes-since-the-first-version)
- [Rules for this phase](#rules-for-this-phase)
- [Milestones](#milestones)
- [M1 progress](#m1-progress)
- [M2 progress](#m2-progress)
- [M3 progress](#m3-progress)
- [M4 progress](#m4-progress)
- [M6 progress](#m6-progress)
- [M5 progress](#m5-progress)
- [M7 progress](#m7-progress)
- [Risks](#risks)
- [Open questions](#open-questions)
- [Out of scope](#out-of-scope)
- [Definition of done](#definition-of-done)
- [Inventory](INVENTORY.md): every shell module, command, preload member,
  renderer logic file and protocol message, with where it goes.

## Decisions

Each decision is an ADR under [`adr/`](adr/): context, options, decision,
consequences. An ADR is changed by a later ADR or an amendment in the same
file, never silently.

| ADR | Decision |
|---|---|
| [0001](adr/0001-ui-per-platform.md) | SwiftUI on macOS, GPUI on Windows and Linux, one Rust core; the Tauri app is retired once they replace it |
| [0002](adr/0002-crate-boundaries.md) | Four layers, seven new crates, enforced dependency rules |
| [0003](adr/0003-process-model.md) | One process; the core on its own tokio runtime; the backend stays on loopback; UIs talk to it through `fleetify-client` |
| [0004](adr/0004-state-and-threads.md) | View models own state; snapshots plus fine-grained changes, coalesced per frame (≤ 16 ms) |
| [0005](adr/0005-swift-bridge.md) | UniFFI (proc-macros, async, updates asked for one at a time); a script builds a universal XCFramework and a Swift package |
| [0006](adr/0006-gpui-source.md) | Zed's own `gpui` 0.3 from crates.io with gpui-base 1.x, pinned exactly |
| [0007](adr/0007-content-processing.md) | Markdown (markdown-rs), highlighting (Shiki's grammars), diffs (similar) and terminal grids (alacritty_terminal) in the core |
| [0008](adr/0008-webview-strategy.md) | WKWebView on macOS, wry in GPUI elsewhere; web content never gets app capabilities or tokens |
| [0009](adr/0009-design-and-motion-tokens.md) | Tokens in JSON, generated to Rust and Swift, checked in CI |
| [0010](adr/0010-packaging-signing-updates.md) | Today's formats and signatures, and one updater for all three systems, which verifies the signature and the checksum |
| [0011](adr/0011-identity-and-secrets.md) | OIDC in `fleetify-desktop`; the platform only opens the browser; secrets stay in the OS store |
| [0012](adr/0012-telemetry.md) | Product events move into the core; consent gates and ANALYTICS.md unchanged |
| [0013](adr/0013-minimum-os.md) | macOS 14+, Windows 10/11, Linux on Wayland or X11 with Vulkan or GLES |
| [0014](adr/0014-settings-of-the-tauri-app.md) | The Tauri app writes down what its page keeps; a native app takes it into `ui-state.json` once |

## Target architecture

UIs only observe view models and send commands; they never touch HTTP, SQLite
or child processes directly. The backend stays on loopback because the MCP
sidecars and the legacy app still connect to it.

```mermaid
flowchart TB
  subgraph uis["UIs: draw and send commands"]
    macos["apps/macos<br/>SwiftUI"]
    gpui["apps/gpui<br/>fleetify-gpui"]
  end
  ffi["fleetify-ffi<br/>UniFFI"]
  host["fleetify-host"]
  vm["fleetify-viewmodel"]
  client["fleetify-client"]
  content["fleetify-content"]
  tokens["fleetify-tokens"]
  desktop["fleetify-desktop"]
  subgraph existing["existing core"]
    backend["fleetify-backend<br/>axum on loopback"]
    runtime["fleetify-session-runtime"]
    agents["fleetify-agents"]
    fcore["fleetify-core"]
  end
  legacy["src-tauri + ui<br/>legacy"]
  sidecars["fleet-*-mcp sidecars"]
  macos --> ffi
  ffi --> host & vm & tokens
  gpui --> host & vm & tokens
  host --> backend & desktop & client & vm
  vm --> client & content & tokens
  desktop --> backend & fcore
  backend --> runtime & agents & fcore
  legacy --> backend
  legacy -. "M1" .-> desktop
  client -. "HTTP + WebSocket, X-Fleetify-Token" .-> backend
  sidecars -. "loopback + internal secret" .-> backend
```

```text
crates/
  fleetify-core/             (exists) paths, process constructors, loopback/TLS clients, git calls
  fleetify-session-runtime/  (exists) session actors, the event log
  fleetify-agents/           (exists) agent drivers, BridgeEvent
  fleetify-backend/          (exists) axum: REST, WebSocket, services; keeps running on loopback
  mcp-stdio, *-mcp, fleet-wipe (exist)
  fleetify-desktop/          (new) Tauri-independent desktop services split out of src-tauri/src/shell
  fleetify-host/             (new) boots everything in one process: tokio runtime, backend, auth, desktop services
  fleetify-client/           (new) typed client for the backend's REST + WebSocket protocol, over a transport trait
  fleetify-content/          (new) markdown AST, highlighting spans, diffs, terminal emulation
  fleetify-viewmodel/        (new) UI state and logic: sessions, chat, the Fleet map, metrics
  fleetify-tokens/           (new) design and motion tokens: one source, Rust and Swift output
  fleetify-ffi/              (new) the Swift bridge (UniFFI)
  fleetify-bindgen/          (new) writes the bridge's Swift side; only runs while the app is built
apps/
  gpui/                      (new) crate fleetify-gpui: the Windows and Linux app
  macos/                     (new) the SwiftUI app: XcodeGen project.yml; core/ is the crate it links
src-tauri/  ui/  vendor/     (legacy) untouched
```

The dependency rules are in [ADR-0002](adr/0002-crate-boundaries.md#dependency-rules).
In short: the view model, content, client and desktop crates depend on no UI
framework; UniFFI sits behind an optional feature; view models reach the
network and files only through the client and desktop crates; the host takes
an `AppParts` (the intelligence and the session backends); the open build and
any other build use the same crates and differ only in the parts passed at the
entry point.

## Changes since the first version

Checked on 2026-12-23 against `main` at `e4a04c0a`, 59 commits after the commit
the plan and the inventory were taken from (`9790702`).

- **Tauri is retired,** not kept as a third UI
  ([ADR-0001](adr/0001-ui-per-platform.md)). Its removal comes after this phase,
  when the native apps replace it.
- **The design stays the same** in both native apps
  ([rule 10](#rules-for-this-phase)). GPUI has no letter-spacing, which the
  design uses almost everywhere, so M6 has to solve it.
- **Order:** the GPUI skeleton (M6) comes before the macOS one (M5). The numbers
  stay, so references from other documents still hold.
- **GPUI's source:** Zed published its own `gpui` 0.3.0 on crates.io on
  2026-12-09, and gpui-component 1.x and its unstyled base build on it
  ([ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-23)).
- **Entry points take `AppParts`,** not only an intelligence: `main` gained
  session backends (`crates/fleetify-backend/src/session_backends.rs`), and
  `fleetify_app_lib::run_with(AppParts)` carries both.
- **Display-only sessions:** a session of another backend (its ID holds a `~`)
  gets no product event and no session-keyed storage. The view models keep that
  rule ([ADR-0012](adr/0012-telemetry.md)).
- **Remote servers over SSH** are backend routes (`/api/remote/…`) plus one
  shell command (`remote_open_terminal`): the native apps reach them through
  `fleetify-client`.
- **One lock for both apps,** taken before the database opens
  ([ADR-0010](adr/0010-packaging-signing-updates.md)), and a home and port of
  their own for native development instances ([ADR-0003](adr/0003-process-model.md)).
- **Commands:** 150 now. New: `browser_embed_snapshot`, `browser_save_png`,
  `remote_open_terminal`, `wallpaper_tint`, `window_request_attention`,
  `window_set_appearance`, and `settings_hand_over`
  ([ADR-0014](adr/0014-settings-of-the-tauri-app.md)).
- **Shell modules:** new `wallpaper`, `traffic_lights` and `ipc/remote`.
- **WebSocket frames:** new `agent_message_injected`, `remote_refusal` and
  `subscription_ended`; `cursor_ask_question` and `cursor_create_plan` are gone
  with the Cursor CLI, and so are the frames that answered them.
- **Status stream:** the renderer now reads the named `status` events of
  `/events/status`, so `SessionListVm` can rely on them.

The [inventory](INVENTORY.md) still describes `9790702`. Each milestone checks
the rows it needs against the code before it uses them.

## Rules for this phase

1. **The legacy app keeps working in this phase.** It is the only app that
   ships until the native ones replace it. `ui/`, `src-tauri/` and `vendor/` are not
   deleted, moved or renamed, and the Tauri app's behaviour doesn't change:
   `npm run dev:tauri:wt`, `npm run build` and the existing CI jobs stay green.
   The only change allowed in `src-tauri/` is mechanical: using a shared crate
   in place of code that moved into it. A module welded to Tauri types stays
   where it is, with a note in the inventory.
2. **Tests:** the testing policy in [CLAUDE.md](../../CLAUDE.md#testing) holds,
   with two exceptions this phase grants: (a) a moved module's existing tests
   move with it, unchanged; (b) logic ported from TypeScript to Rust gets
   behaviour-parity tests (same input, same output). No other new tests; no
   existing test changed, deleted or skipped.
3. **No screens.** Apart from one placeholder window per skeleton, no UI code,
   design or animation.
4. **Repository rules:** one branch and one PR per milestone, named as
   [CLAUDE.md](../../CLAUDE.md#workflow-a-branch-per-feature) says. The changes
   aren't user-visible, so PR titles use hidden prefixes (`docs:`, `refactor:`,
   `build:`, `ci:`, `chore:`). Every commit is signed off (`git commit -s`).
   Code, comments, docs and commit messages are in English.
5. **No hardcoded ports or paths.** Every value comes from the environment with
   a default. Native development instances take a slot as
   `scripts/dev-tauri-wt.mjs` does, with a `FLEETIFY_HOME` and a backend port of
   their own ([ADR-0003](adr/0003-process-model.md)), and never write to a Tauri
   instance's `fleet.db`, the one of the same worktree included.
6. **Fleet's boundary:** Fleet's orchestration is reached only through the
   `FleetIntelligence` trait (`crates/fleetify-backend/src/intelligence.rs`).
   Every new entry point takes an `AppParts`; the open build passes
   `BasicIntelligence` and no session backends. New Fleet surfaces follow the
   `GET /api/features` gates (only an explicit `false` hides one). Code and
   comments describe Fleet neutrally.
7. **Licences:** new dependencies stay on `deny.toml`'s allow list and pass
   `cargo deny check`. GPL isn't on it, so Zed's editor and terminal crates are
   out; GPUI (Apache-2.0) is in. Every new licence exception is justified in an
   ADR.
8. **Toolchain:** `rust-toolchain.toml` pins 1.100.0. The chosen GPUI builds
   with it ([ADR-0006](adr/0006-gpui-source.md)); if it ever doesn't, the
   toolchain doesn't move: stop and ask.
9. **Security properties hold:** the `api_token` and `app_origins` access guard
   stays as it is, and the purpose of the two security patches in
   [FLEETIFY_PATCH.md](../../vendor/tauri-runtime-wry/FLEETIFY_PATCH.md), that
   embedded web content never gets the app's permissions or token, is met by
   the new web view strategy ([ADR-0008](adr/0008-webview-strategy.md)).

10. **Same design.** The native apps reproduce the Tauri app's design as it is:
    layout, sizes, type, colours, themes, icons, motion and wording. Moving to
    a native toolkit is no occasion to redesign, and a toolkit's stock look
    doesn't replace ours ([ADR-0009](adr/0009-design-and-motion-tokens.md#the-same-design)).

**Stop and ask** when: a design detail can't be reproduced; M0 is done; the chosen GPUI doesn't build with 1.100.0;
a module can't move without changing legacy behaviour; a dependency needs a
licence outside the list; or a decision conflicts with one of these rules.

## Milestones

Eight milestones, in the order of the table: M6 before M5. M1 is the first
change that touches the legacy app; its branch also carries these documents (M0).

| # | Branch · PR prefix | What | Touches | Accepted when |
|---|---|---|---|---|
| M0 | `docs/native-architecture` · `docs:` | 13 ADRs, the inventory, the crate graph | `docs/native/**` only | The documents are in the PR; no code changes |
| M1 | `refactor/desktop-crate` · `refactor:` | Move the Tauri-independent shell modules into `crates/fleetify-desktop`, including the logic ten command files hold today (about 3.3k lines in `shell/ipc/`); `src-tauri` uses the crate and its commands become thin wrappers. First cut the seams the inventory lists (an event sink for Tauri events, a paths value for `app_data_dir`, host-owned state, the host's runtime) | root `Cargo.toml` (member), `crates/fleetify-desktop/**`, `src-tauri/Cargo.toml`, `src-tauri/src/shell/**` (moved modules become re-exports or wrappers) | `cargo fmt`, clippy and `cargo check` clean; existing tests pass unchanged; all 149 commands still registered; `npm run dev:tauri:wt` behaves the same |
| M2 | `refactor/host-client` · `refactor:` | `crates/fleetify-host` boots the backend without a UI (`ServeOptions`, routing setup, `api_token`); `crates/fleetify-client` types the protocol over a `Transport` trait, starting with the session lifecycle calls (list, messages, subscribe with resume, send, interrupt and stop) | the two new crates; optionally `src-tauri/src/lib.rs` (moving `setup()`'s backend start onto the host; behaviour unchanged) | `crates/fleetify-host/examples/headless.rs` boots the core, lists sessions and prints a session's live events |
| M3 | `refactor/viewmodel-content` · `refactor:` | The observable model pattern (State, Snapshot, Change, Command) and the first view models: `SessionListVm`, `ChatTranscriptVm` (today's `ui/src/services/ws/` and `chat-store` accumulation), `FleetMapVm` (`roots-layout.ts`, `camera-policy.ts`, `camera-flight.ts`); `fleet-text.ts`; markdown → AST | `crates/fleetify-viewmodel/**`, `crates/fleetify-content/**`, parity fixtures | Parity tests against the TypeScript for every ported pure module |
| M4 | `build/design-tokens` · `build:` | Token sources, Rust and Swift generators, a CI check that the outputs are current | `crates/fleetify-tokens/**`, the generated Swift file under `apps/macos/`, CI | The check fails on a stale output and passes on a fresh one |
| M6 | `build/gpui-skeleton` · `build:` | `apps/gpui` shows the same placeholder on Windows and Linux; builds on macOS for development only | `apps/gpui/**`, root `Cargo.toml`, `deny.toml` (advisory triage entries) | The app boots the core and lists live sessions on Windows and Linux; the CPU measurements of [ADR-0006](adr/0006-gpui-source.md) are recorded; how GPUI draws each effect [ADR-0009](adr/0009-design-and-motion-tokens.md#the-same-design) lists is settled |
| M5 | `build/macos-skeleton` · `build:` | UniFFI bindings, the Swift package, `apps/macos` with XcodeGen; a placeholder window with live session titles from `SessionListVm`; sidecars inside the `.app` | `crates/fleetify-ffi/**`, the entry crate, `scripts/native/**`, `apps/macos/**` | The app boots the core and lists live sessions; the sidecars are in the bundle |
| M7 | `ci/native` · `ci:` | fmt, clippy and check for the new crates on three OSes; the GPUI build on Windows and Linux (the macOS app's job came with M5); `cargo deny` for the new dependencies | `.github/workflows/**` | New jobs run; the existing Tauri jobs are unchanged and green |

Each milestone ends with a report: what changed, the PR link, open questions and
the next step.

## M1 progress

**Every module the inventory gives `fleetify-desktop` has moved:**

- Whole modules: `account_devices`, `auth`, `config`, `feedback`, `git`,
  `git_ai`, `git_host`, `github_link`, `github_pr`, `head_watcher`,
  `integrations_cache`, `keychain`, `logging`, `migration`, `providers_link`,
  `pty`, `routers_link`, `voice`.
- What the command files held: `diagnostics` (the zip and the log folder),
  `gh_login` (`gh auth login`, from `ipc/github.rs`), `git_ai::apply` (recovery
  and preflight fixes), `installers`, `ollama`, `plugin_scaffold` (from
  `ipc/fs.rs`), `providers`, `routers`, `system` (links, files, editors, the
  clipboard). Their commands are thin wrappers now.
- `updater`: the status, the rules for a check, the update kept for the restart,
  and the Linux certificate paths. `shell/updater.rs` still drives
  `tauri-plugin-updater` and settles an install.

`src-tauri` re-exports what it uses under `shell::`, so paths there didn't
change. The seams, which `src-tauri/src/shell/desktop_host.rs` fills in for
Tauri:

- `events::EventSink`: what the UI must hear about.
- `auth::AuthHost`: what sign-in needs from the app.
- `host::DesktopHost`: the data folder, and handing keys to the backend.
- `runtime`: the app's tokio runtime.

The app version needs no seam: the crate shares the workspace's version, so
`CARGO_PKG_VERSION` is the same there as in `src-tauri`.

**Test baseline** (`cargo test --workspace` on Linux, 2026-12-23, `main` at
`e4a04c0a` before the first move): 2,873 passed, 5 ignored, 3 failed:

- `shell::updater::tests::the_updater_asks_fleetify_dev_then_github`: expects
  two update endpoints, the config lists none.
- `shell::tests::no_lookup_needs_a_window_with_a_single_webview`:
  `window_set_appearance` looks the main window up with `get_webview_window`,
  which finds none while the Browser panel is open.
- `services::session_runtime::tests::the_permission_prompts_of_each_bridge`: a
  stored snapshot lacks a tool description the prompt now carries.

**Left for [M2](#m2-progress),** since they talk to the running backend: `backend_ready`,
`providers_setup`, `routing_setup`, `telemetry`, `ipc/remote.rs` and
`identity_changed` in `ipc/auth.rs`.

**Tests these moves touched** (risk 8). The maintainers approved updating an
address or a file path that a move breaks, and nothing else. Two lines changed:

- `git/tests.rs` called the command `git_apply_recovery`, and now calls
  `git_ai::apply_recovery`, which that command wraps.
- `pty.rs`'s `every_pty_the_shell_starts_gets_the_default_child_environment` read
  `ipc/github.rs`, and now reads `gh_login.rs`, where that code went.

The tests of `ipc/system.rs`, `ipc/git_ai.rs` and `shell/updater.rs` that go
through a command or the updater plugin stayed in those files, unchanged.

**Open:** the walks in `shell/mod.rs`, `shell/lifecycle.rs` and
`shell/backend_ready.rs` read `src-tauri/src` only. They still pass, but no longer
cover what moved. The moved code holds none of the strings they ban; covering it
again needs a test change, which waits for a decision.

## M2 progress

**`crates/fleetify-host`** starts the core. Its modules are the ones M1 left,
moved out of `src-tauri`, and what `setup()` did inline:

- `backend_ready`, `providers_setup`, `routing_setup`, `telemetry`, and `servers`
  (from `ipc/remote.rs`).
- `backend`: the backend's task from `setup()`, with `AppParts`.
- `account_services`: the device reports and the dashboard sync's connection.
- `environment`: the loopback hosts in `NO_PROXY`, and `SSL_CERT_*`.
- `Host`: all of it in one process for an app that draws its own window. It takes
  the home's lock, makes the runtime, and starts the log, sign-in, the backend
  and the warm-up in `setup()`'s order. `shutdown` runs `lifecycle::on_exit`'s
  steps.

The Tauri app calls the same modules on Tauri's own runtime, so there is one
runtime in either app (risk 10). The files in `src-tauri` keep their names and
signatures.

**`crates/fleetify-client`** has the wire types of a session's life, the REST
calls (list, create, messages, stop) over a `Transport`, and two features:

- `live`: following sessions over the shared socket. It reconnects, resumes each
  session from its last position and writes unconfirmed commands again under the
  same ID, by the rules of `ui/src/services/ws-resume.ts` and `ws/`.
- `loopback`: the transport to a backend on this machine. It sends nothing before
  the app's own backend has bound.

Frames beyond a session's life (prompts, dispatch, usage, compaction and the
rest) arrive whole as `Event::Other`; M3 typed those its view models need.
What the renderer decides about a view was left for M3 too: ending a streaming view
after 30 s without a socket, following afresh after a refused interrupt, and
unfollowing idle sessions.

**Checked** on Linux with `examples/headless.rs`, a throwaway program that cuts the
socket, and a stand-in for the model: sessions listed, a turn streamed and, after
a cut, resumed with nothing lost or doubled, and a message written twice run once.
Interrupt, stop and a second host on the same home behave as they should. Not run:
Windows, macOS, and a real sign-in.

**Still twice,** because tests in `src-tauri` read that code where it is: the
order of the warm-up in `setup()`, `identity_changed` in `ipc/auth.rs`, and
`lifecycle::on_exit`. A change to one needs the same change in `host.rs`.

**Tests these moves touched** (risk 8): only the paths of the moved files in
`the_clients_of_the_apps_own_backend_never_use_a_proxy`. That test and
`only_lib_rs_reads_the_backend_port_from_the_environment` stay in
`shell/backend_ready.rs`, since they read `src-tauri`'s sources, and the telemetry
tests stay in `shell/telemetry.rs`, since they run on Tauri's runtime.

**For M6 and M5:**

- `main` calls `services::remote::askpass::run_if_requested` first, then
  `environment::prepare`, then `Host::boot`, as the example does.
- The host has no window colour for the sign-in page yet; it comes with the first real
  screens.
- The sign-in screen signs in and out through `Link`, which tells the backend of it,
  and drops the last user's view models: that closes their socket, and the next
  one opens with the new user's token.
- The home's lock refuses a second app, which hands what it was started with to the
  first and ends. The Tauri app takes the lock too
  ([ADR-0010](adr/0010-packaging-signing-updates.md#one-app-per-home)).

## M3 progress

**`crates/fleetify-viewmodel`** holds what the native apps show, with no UI
framework and no I/O of its own:

- `observe`: the pattern of [ADR-0004](adr/0004-state-and-threads.md). A view
  model publishes snapshots, and a subscriber gets the changes between them, or a
  fresh snapshot when it falls behind.
- `sessions`: `SessionListVm`, the sidebar's list (groups, order, search, nests,
  each row's line) and what the user does with it. It polls and listens to the
  status stream as `components/layout/app-shell.tsx` does.
- `chat`: `ChatsVm`, every chat of the app over the one socket, and
  `ChatTranscriptVm`, one of them in a window. The rules are in `chat/board.rs`
  and the files beside it, which do no I/O and are given the time.
- `fleet`: the layout, the camera's policy and its flights, `fleet-text.ts`, and
  `FleetMapVm`, which puts them together.

**`crates/fleetify-content`** turns markdown into a tree of its own, with links
checked against the allowed schemes, and holds the chat's directives, image
references, tables and diagram rules.

`Host::view_models` starts them, and `examples/headless.rs` now shows a chat
through them.

**`FleetMapVm` is not a task.** The camera moves with every frame, so the map
belongs to its window's thread, and the screen passes the time in. It publishes
no snapshots.

### Parity

`scripts/native/parity-fixtures.mjs` runs the React UI's own modules under Vite
and records what they answer; `--check` says whether the files are still current.
The Rust tests read them:

| Fixtures | What was run |
|---|---|
| `fleetify-content`: `markdown`, `directives`, `images` | The renderer's markdown pipeline and the chat's text rules |
| `fleetify-viewmodel`: `fleet-text`, `fleet-layout`, `fleet-camera`, `fleet-flight` | The four Fleet modules; numbers may differ by 1e-9 |
| `session-list`, `session-line`, `session-drop`, `collation` | The sidebar's rules, and how names sort |
| `chat` | Scripts of frames, sends, stops and lost connections, played through `services/ws/` and `chat-store.ts` with a clock and IDs of their own |

Names sort with ICU (`icu_collator`), as `localeCompare` does.

`FleetMapVm` has no recorded test: `fleet-roots.tsx`, which it follows, is a
component and not a module that runs alone. It was compared by reading.

**Where the markdown differs** from today's, all in odd input: display math that
KaTeX can't read or whose closing fence has text after it; math that is blank at
an end; `# # x` headings; an empty list item at the very end; where a link or a
bare address ends beside `](`, `[`, `$$`, `~~`, `*` or an accented letter; a list
item whose text starts far in; a bare `mailto:`. A text with more than 50 lists or
quotes in one another shows as it is: the parser calls itself once for each, and a
page full of `>` would end the app.

**Where the chat differs on purpose.** Each is a slip in today's UI, or timing
nobody sees:

- Answering a prompt closes the card only if it is still that prompt's.
- A stop takes the messages that wait off the screen at once, and a send never
  fails for want of a connection: it goes out with the next one.
- `clear` empties the chat once the backend did.
- The line in the session list shows the current turn's text only.
- A message that waits in the backend for its turn keeps its bubble when the
  messages are fetched again. One that still waits in the window loses it until it
  is sent, as today.

**Not in a view model yet:** Fleet's demo; product analytics (`message_sent`,
`permission_answered`, `turn_stopped`, `message_error`); waiting for a changed
model to be saved before a send; opening the Tasks and Agent panes; drafts; usage,
cost and context frames; and on the map its keyboard, the pointers at its edges
and all that is drawn. `agent_stopped` and `agent_restarted` stay untyped.

**Checked** on Linux against the real backend with a stand-in for the model: a
message, one that waits for the turn before it, a stop and a message right after
it, a window closed and opened again during a turn, two chats at once, a chat
emptied, and the map over the same sessions. Not run: Windows, macOS, a prompt
from a real agent.

## M4 progress

**`crates/fleetify-tokens`** holds the design's values for both native apps:
`tokens/*.json` are the sources, and `cargo run -p fleetify-tokens` writes
`src/generated.rs` and `apps/macos/Fleetify/Generated/DesignTokens.swift` from
them. What went in, and what didn't, is in
[ADR-0009](adr/0009-design-and-motion-tokens.md#amendment-2026-12-24-what-m4-settled).

- **CI** runs the generator with `--check`, which fails when a committed output
  isn't what the sources give.
- **`scripts/native/token-parity.mjs`** compares the tokens with
  `ui/src/globals.css` in both themes, and names a variable the React UI uses
  that no token has. CI runs it since [M7](#m7-progress).

**Checked:** the colours, shadows and chat sizes are the ones Chromium computes
from today's stylesheet. The scales, the curves and the durations were read from
the source.

**Not checked:** the Swift file against Apple's SwiftUI, which needs a Mac. M5
compiled it against stand-ins ([M5 progress](#m5-progress)).

## M6 progress

**`apps/gpui`** (crate `fleetify-gpui`) is the Windows and Linux app: one window
that boots the core and lists the live sessions, with the design's colours and
sizes. `fleetify_gpui::run(AppParts)` is its entry point; its binary passes
`BasicIntelligence` and no session backends.

- **The core runs beside GPUI,** on its own runtime. A foreground task awaits
  the view model's updates and redraws; the core shuts down after GPUI's `run`
  has returned, because GPUI gives its own quit handlers 200 ms.
- **CI's scope is unchanged.** The crate is a workspace member but no default
  one, and CI's clippy and test steps leave it out by name. It has a job of its
  own since [M7](#m7-progress).
- **Dependencies.** `gpui-base` instead of gpui-component, which is the same
  library with a look of its own on top; one triaged advisory, `ttf-parser`
  ([ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-24)).
- **The effects** GPUI has none of are each drawn once in
  `apps/gpui/examples/effects.rs`, and compared with Chromium's drawing of the
  same page ([ADR-0009](adr/0009-design-and-motion-tokens.md#amendment-2026-12-24-how-gpui-draws-the-effects)).

### Running the GPUI app

```bash
FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
    cargo run -p fleetify-gpui
```

`FLEETIFY_HOME` has to be set, unless the app came from a package
([ADR-0010](adr/0010-packaging-signing-updates.md#the-packages)): it must not open the installed one's
database. Its settings and its log are in that folder too. Linking on Linux needs
`libxkbcommon-x11`'s development package (`libxkbcommon-x11-dev` on Debian and
Ubuntu) besides the ones in
[CONTRIBUTING.md](../../CONTRIBUTING.md#linux). Of those, CMake and libclang are for
the on-device speech engine, which `--no-default-features` leaves out. The gates' clippy leaves the crate
out, so run it by hand, as the crate's own CI job does:

```bash
cargo clippy -p fleetify-gpui --all-targets --no-deps -- -D warnings
```

**Checked** on Linux (x86_64, GNOME on Wayland, and X servers without a screen):
the window opens and lists the sessions, a session made while it is open appears
by itself, and closing the window ends the core within 0.1 s. The CPU figures
are in [ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-24).

**Not checked:** Windows, where the app has never run. Its Rust passes clippy for
Windows ([M7 progress](#m7-progress)). The milestone's "on Windows and Linux" is
half met until M7's Windows job has built and started it.

### How fast it draws

**The aim is a frame in time at 120 Hz on every system, and at 144 Hz where it can
be had.** GPUI draws at the monitor's own rate and makes what is on the page anew
in each frame, so all of that has to be done in about half of the 8.3 ms between
two frames: the desktop puts its own picture together in the rest.

- **What draws is compiled for speed** in every profile (`Cargo.toml`): GPUI, the
  libraries that lay out and set text, and what talks to the graphics card. At
  `opt-level = 0` a chat scrolls at 15 to 18 frames a second. A new library that
  works in every frame goes into both lists.
  In development the app's own crates are at `opt-level = 1`, so what is slow there
  is not always slow in a release.
- **What is out of sight isn't made.** The chat's list leaves out messages, and
  `chat/in_sight.rs` the blocks of a long one.
- **A text is set once** (`ui/rich.rs`), and its letters are painted in a layer,
  which puts them in order together.
- **While Fleet's map is zoomed, and while a card comes in, its letters go in steps
  of half a pixel** (`growing` in `ui/text.rs`), and its logos in steps too: each size
  of them has to be drawn before it can be shown. Where the letters stand is exact,
  and so is all of it once the map rests.
- **What moves all the time has a limit** (`with_max_fps`), and lies over what is
  cached.

## M5 progress

**`apps/macos`** is the SwiftUI app. M5 left one window that boots the core and lists
the live sessions; its screens since are in [SCREENS.md](SCREENS.md#order).

| Where | What |
|---|---|
| `crates/fleetify-ffi` | What Swift sees of the core: start and end it, wait for the backend, follow the session list |
| `apps/macos/core` (`fleetify-macos`) | The library Swift links: `fleetify-ffi` with `BasicIntelligence` and no session backends; in a debug build also [Fleet's surfaces](#running-the-macos-app) |
| `crates/fleetify-bindgen` | UniFFI's generator, which writes the Swift side from that library |
| `scripts/native/macos-core.mjs` | Builds both and the MCP servers into `apps/macos/build`, as a Swift package |
| `scripts/native/macos-app.mjs` | That, then XcodeGen, `xcodebuild`, and the app in a development slot |
| `apps/macos/project.yml` | The Xcode project's source |
| `apps/macos/Fleetify` | The app |
| `apps/macos/Effects` | The design's effects in SwiftUI, to compare ([below](#the-effects-in-swiftui)) |

What was decided on the way is in
[ADR-0005](adr/0005-swift-bridge.md#amendment-2026-12-24-what-m5-settled).

### Running the macOS app

It needs a Mac with **Xcode 26 or newer**, **XcodeGen** (`brew install xcodegen`),
**Node** 22 to 24, **CMake** (`brew install cmake`) for the speech engine, and
**Rust** through [rustup](https://rustup.rs), which installs the release that
`rust-toolchain.toml` names by itself. In the repository's root:

```bash
npm run dev:macos
```

The first run compiles the core and the four MCP servers, which takes minutes;
later ones only what changed. No `npm install` is needed for it. The app runs
without a sign-in, in a folder (`~/.fleetify-native-<slot>`) and on a port
(`8865 + slot`) of its own, so an installed Fleetify isn't touched. Quit it with
⌘Q: ended with Ctrl-C, it counts as crashed.

**In Xcode:** open `apps/macos/Fleetify.xcodeproj`, which that command has
written, and run the `Fleetify` scheme. Started like that, the app uses slot 0.

- **After a change to Swift,** build in Xcode as usual.
- **After a change to Rust,** run `node scripts/native/macos-core.mjs`, then build
  in Xcode. Xcode doesn't build Rust.
- **After adding or removing a Swift file,** or a change to `project.yml`, run
  `npm run dev:macos`, or `xcodegen` in `apps/macos`. The project file isn't
  committed: settings changed in Xcode are lost, and belong in `project.yml`.

**Fleet's surfaces:** this repository's build has none of Fleet's features, so the page
shows a note in place of the map. To work on how the map looks, run
`FLEETIFY_FLEET_PREVIEW=1 npm run dev:macos`, or set the variable in the scheme's
arguments. It shows the surfaces with nothing behind them, and a release build ignores
it.

`npm run build:macos` only builds. With `-- --release` it builds for Apple silicon
and Intel, which needs both Rust targets
(`rustup target add aarch64-apple-darwin x86_64-apple-darwin`). That app is signed
for this Mac only, and it refuses to start without `FLEETIFY_HOME`, so that it
can't open the installed app's database.

### What to look at first on a Mac

CI has built the app on one, started it and kept pictures of its window
(`macos-pictures`, at the end of a run of `macos-app.yml`). Nobody has used it there. In this order, since each step needs the one before:

1. `npm run dev:macos` builds.
2. The window opens in the middle of the main display, with the sidebar at its left
   and "Agents you start show up here, grouped by project." in it. A session made in
   this home appears by itself. Another terminal makes one, here in slot 0:

   ```bash
   curl -s http://127.0.0.1:8865/api/sessions -H 'Content-Type: application/json' \
       -d '{"title":"Hello","project_path":"/tmp","tool":"claude-code","use_worktree":false}'
   ```

3. `ls apps/macos/build/xcode/Build/Products/Debug/Fleetify.app/Contents/MacOS`
   lists the four `fleet-*-mcp` programs next to `Fleetify`.
4. ⌘Q ends the app within a moment, and the next start doesn't log "previous session
   ended without a clean shutdown". The red button closes the window only: the app
   stays in the Dock, whose icon opens the window again where it was.
5. The window next to the installed app's, in light and dark, at the same size. Most
   likely to be off, as each rests on how AppKit or SwiftUI behaves:
   - the window's three buttons in the sidebar's top row, also after resizing, after
     full screen, and when another app is in front;
   - the see-through sidebar and account menu, whose corners have to be round;
   - moving the window by the sidebar's top row and the page's top, and a double
     click there;
   - text: Geist rather than the system's font, and on the same line as today's;
   - a menu opened by a right click or a click with Control held, and closed by a press
     beside it, Escape and its letters;
   - dragging a session onto another, and onto "Drop here to pin", while a plain
     click still opens it;
   - folding a group and a session's nested ones, and the card beside a row;
   - Tab, Space and Return in a dialog, with Keyboard navigation on and off in the
     system's settings.
6. A chat. An agent that is installed fills it; without one,
   `scripts/native/macos-pictures/pictures.sh` puts sample messages into the home of a
   running app (and then takes over the mouse, for its pictures). Most likely to be off:
   - selecting text from one paragraph into the next, by letters, words (a double
     click) and whole texts (a third), also past the page's edge, and ⌘C;
   - the pointer over text, links and code: an I-beam, a hand, and back;
   - the wheel over a wide table or a long line of code, which has to move the page
     up and down and only its own content sideways;
   - the page following an answer as it grows, staying where it is once scrolled up,
     and the button that leads back down;
   - "Show earlier messages", which must not move what is being read;
   - a very long answer, which may be higher than what a layer can draw;
   - the name in the head: a click changes it, Return keeps it, Escape doesn't.
7. The composer under it. Most likely to be off:
   - the keyboard is in the field when a chat opens, also after a click in the sidebar;
   - the field's lines: as far apart as today's, the letters in the middle of them, the
     words of the empty field at the same place, growing up to 220 points and then
     scrolling;
   - Return, ⇧Return, Tab and ⇧Tab, the arrows in the lists and for earlier messages,
     ⌘Z, and an input method for Chinese or Japanese, whose Return only ends the word;
   - pasting a screenshot, a file copied in Finder and text, and dropping files on the
     field and beside it;
   - the menus over the two buttons at the end and the run panel over the line below:
     they lie over the messages, close with a press beside them, and none is cut off;
   - the wheel over the model and effort, which changes the effort by one step a time;
   - a permission and a question (ask the agent to run a command, or to ask you
     something): how the panels open, and their keys.
   - dictation, with the button at the end of an empty field: macOS asks for the
     microphone once, the button's bars move while the app listens, and a second press
     puts what was said into the field. The arrow beside it lists the microphones, a
     headset that was just plugged in too. After "Don't Allow" it says that it can't
     listen, until the app gets the permission in the system's settings.
8. A new session, with ⌘N. Most likely to be off:
   - the composer in the middle of the page under "What are we working on?", and how it
     moves down with the first message, its field in one piece all the way, and up
     again with the next ⌘N from a chat;
   - the row over it, which wraps in a narrow window, and the card with the last folder
     over "Pick folder";
   - "Pick folder", "Browse local folder" and "+", which open the system's window to
     pick a folder;
   - the menus over the row: none is cut off, each closes with a press beside it and
     with Escape, a long list scrolls in itself, and the branches' field has the
     keyboard as it opens.
9. The settings, with ⌘,. Most likely to be off:
   - the page over a chat: nothing of the chat shows, its I-beam doesn't come through,
     and after Escape the keyboard is back in the composer and the chat where it was;
   - "Bypass" in the run panel while it is locked: General opens, scrolls to its switch
     and lights it up;
   - switches: the thumb's way, and the ring around one with Keyboard navigation on;
   - General → "Default workspace folder", and Diagnostics → "Export logs", which open
     the system's windows;
   - Rules → "Edit": the field has the keyboard, its lines are as far apart as the
     text's before, quotes stay straight, and a long text scrolls in it;
   - Account: a device's menu at the end of the list stays in the window;
   - Providers: the picker under "Sessions Default" ends where the card does, its search
     field has the keyboard as it opens, and pressing a row doesn't take it away;
   - Providers: a key's field keeps the keyboard and what is typed when the eye shows it
     and hides it again, and the buttons beside a field are as high as it is;
   - Providers: the list of sizes under "Download a model", also at the window's bottom,
     where it opens upwards, and its arrow keys and Return;
   - Providers: a sign-in, an installation and a pull that goes on while its card is
     closed;
   - Remote: in the form Tab stays inside it, the arrow keys move "Server", "New
     sessions" and "Commands", Return saves, and Escape leaves it, or only the list of
     hosts while that is open;
   - Remote: a server whose key ssh doesn't know yet. "Cancel" has the keyboard, so that
     Return doesn't trust it. With a password, the field has it.
   - Tools & MCPs: "Install an MCP bundle" opens the system's window, which offers only
     `.mcpb` and `.dxt` files;
   - Tools & MCPs: in the form Tab goes from field to field and out of the arguments, the
     two fields of a variable share their row one to two, and a long form scrolls in
     itself;
   - Tools & MCPs: "Authenticate" opens the browser, the server says "Checking…" until the
     sign-in is over, and its tools are counted then.
10. Fleet's map, with `FLEETIFY_FLEET_PREVIEW=1` and a few sessions in two or three
    folders. Most likely to be off:
    - how it moves: a drag, a flick, two fingers, a mouse's wheel, a pinch and ⌘ with the
      wheel, all as smooth as the display allows, and nothing drawn while it rests
      (Activity Monitor shows the app at 0 %);
    - the pointer: an open hand on the page, a closed one while dragging, a pointing one
      over a card, a name and the hub, and an arrow over what lies on the map;
    - the hint of a card, of its line and of its servers, after the pointer rests;
    - the text on the cards, which keeps its size while the map zooms, on the same lines as
      today's, and the lines between a card and the hub, which don't show through each
      other;
    - the hub's name, which is wiped in, and its light while the hub is selected;
    - the keys: digits, arrows, Tab, `J`, `K`, `N`, `H`, `Z`, `0`, `+`, `-`, Return and Escape,
      also right after coming back from a chat, and Tab and Return with Keyboard navigation
      on;
    - an open card: how it unfolds and the others make room, that its text keeps its place
      while the map zooms, a click on a step and on a file, the wheel over a long command
      and over the rest, and the menu under a right click;
    - what an agent asks in one: the buttons, `A` and `D`, the digits, Tab into the field
      for an answer of one's own, typing there without the map hearing it, Return to send
      it and Escape to leave it;
    - the island at the top: how its rings grow and its mark breathes while an agent works,
      how one fact makes way for the next, its buttons under the pointer, the window
      dragged beside it but not by it, and the wheel over the activity, which doesn't
      reach the map;
    - the control centre: how it grows out of the island and shrinks again, that it opens
      while the pointer rests there but not over a button or while the map is dragged, that
      the search has the keyboard after a press in it or ⌘K, that a list which scrolls under
      a resting pointer picks nothing, the lists of its tiles, the budget with Return, Tab
      and Escape, and the editor of the rules, which fills the room and scrolls in itself;
    - the composer under it: that the map keeps clear of it as it grows, its shadow on the
      line at its end, a press in it and Escape back to the map, the map's keys while it is
      written in, the last exchange under a resting pointer, at a press and with the wheel
      over it, the wheel over the model, the menu over `…`, and the facts of a session with a
      long branch in a narrow window;
    - the page before there is an agent (a new `FLEETIFY_HOME`): its lines, which end at each
      item and meet in the middle, also as the window gets smaller;
    - going into an agent (Return on its card) and out again (Escape): that the map comes
      closer around the card and its page out of it without a jump or a stutter, that a
      card's texts stay sharp once the map is back, that the wheel, a press and a pinch on
      the page don't reach the map behind it, text that is selected there, and the keys:
      right after coming in, after a press on the page, and after Escape out of its field;
    - the header there: its buttons and the menu behind `…`, a new name with Return and
      Escape, and what is cut off with a long branch in a narrow window;
    - Fleet's chat, by the switch in the sidebar: how the map and the chat take each other's
      place while the composer glides, that its field has the keyboard then, and the greeting
      with its ways to start (a new `FLEETIFY_HOME`), whose composer goes down with the first
      message;
    - Fleet's panel, by the button at the top right: that the page beside it makes room without
      a stutter as it opens and closes, its edge under the pointer and while it is dragged, the
      page beside it at the panel's widest, the ring of a session that works and the bars of
      one that waits, a session's page and the way back to where the list was, its menu, the
      fields for a question and for what Fleet knows with Return and Escape, and how it comes
      in when Fleet's page is opened again;
    - "Co-pilot" and "Auto" under the composer's field: the note over the composer, and the box
      for a goal, that the map makes room for it, that a long plan scrolls and the map behind it
      doesn't, and that a double click on a task's `×` leaves out only one. Without a planner,
      as in the preview, the box offers a folder for a new agent.
11. The Library, from the sidebar. Most likely to be off:
    - the settings over it, by ⌘, and "Manage in Settings", and Escape back to where it was;
    - an item's menu, also in the last row of a long list, and its first three rows: Finder
      with the file selected, the editor, and the path in another app;
    - a form in a low window: that it scrolls and that Tab brings the next field in sight, the
      wheel over the text in it, and the corner that makes the text higher;
    - the list of agents: under its field as that grows by a line, over it near the window's
      bottom, and the arrow keys, Space and Escape in it;
    - "Import from file", "Choose folder…" and "Choose file…", and that a press beside the form
      closes it only while nothing was changed.
12. The plugins, from the sidebar. Most likely to be off:
    - a press on a card and on the button in it, which do different things, also with the
      keyboard, and the card's colours under the pointer;
    - the cards of a row, which are as high as the highest, and the row of picks with a wheel, a
      trackpad and its bar;
    - the dialogs, which darken the page but not the sidebar, and which a press on the sidebar
      doesn't close;
    - installing one that wants a secret: Tab, Return, and what is typed shown as dots;
    - the page of a plugin with a long README: its tables and its code, which scroll to the side,
      a picture, one that waits for a press, and links;
    - "Connect" of a server that isn't GitHub's: the browser, the way back to the app, and how
      the page goes on once the sign-in went through.
13. Connecting GitHub, from the page of GitHub's plugin: the browser and the way back, the
    question of the Keychain, an account with organizations, "Use GitHub CLI" with its code, and
    that closing the dialog doesn't stop a sign-in.
14. The routines: a card with its menu, running one now, the page of a run while its agent
    works, "Needs you" when it asks, and a scheduled one with every window closed. In the form:
    typing in the time with Tab and the arrows, and the folders under their field.
15. The command palette with ⌘K: the pointer and the arrows in its list, a task for an agent,
    and the same over the settings. Feedback from the account's menu, with a picture.
16. The first launch's tour, which comes again without `tourComplete` in
    `app-data/fleet.config.json`: the card's way from one part to the next, and its tip.
17. Signing in without `FLEETIFY_NOAUTH`: the launch's motion, the browser and the way back, the
    question of the Keychain, the window that grows, and "Log out".
18. The first set-up, in a home without `onboardingComplete`: signing in to an agent, a key, GitHub,
    and the way onto the map as the window grows.
19. The effects, next.

### The effects in SwiftUI

The `Effects` scheme draws the page that `apps/gpui/examples/effects.html` draws in
a browser. It takes a folder with Geist's fonts as its argument (the scheme's
*Arguments*), under the names `EffectsApp.swift` gives; fontTools' instancer makes
them from the variable font in `node_modules/@fontsource-variable/geist`. Without
one, text is in the system's font. Compare the two on the same screen, and write
what differs into
[ADR-0009](adr/0009-design-and-motion-tokens.md#amendment-2026-12-24-how-swiftui-draws-the-effects),
as M6 did for GPUI. SwiftUI has all of them but two, which `EffectsApp.swift` draws
itself:

- **A shadow under a see-through fill** shows through it, where CSS leaves it out.
- **Backdrop blur** with a radius of its own: SwiftUI's materials have a fixed
  look. The panel draws what is behind it a second time, blurred.

To find out there: whether SwiftUI's blur radius is CSS's, whether `tracking` gives
text the same width as `letter-spacing`, and whether macOS reads Geist's variable
font, so that one file serves every weight.

### Adding to the bridge

A new screen needs its view model in Swift. For each one:

1. Give its values UniFFI's derives behind the `uniffi` feature, as
   `crates/fleetify-viewmodel/src/sessions/list.rs` has them. Name a type for
   Swift (`uniffi(name = "…")`) when its Rust name says too little there.
2. Export the view model from `fleetify-ffi`, as `sessions.rs` does:
   `updates.rs` is what every subscription is made of. A crate that exports
   something for the first time is added to `export_to_swift!`.
3. Write its `@Observable` model in Swift, as `Model/SessionListModel.swift` is. What
   a window does with it goes in `Model/AppModel.swift`. Where a value changes in
   parts, as a chat does, send the parts (`chat/mod.rs`, `ChatChange`).
4. Draw it with the parts in `UI/`, and with colours from `@Environment(\.look)`.
   Text that can be selected is a `RichText`.
5. Without a Mac, add what is to be seen to `scripts/native/macos-pictures`: CI keeps
   the pictures.

**Checked,** on Linux:

- The Rust side for `aarch64-apple-darwin`, with an empty C compiler: it compiles,
  and says which of Apple's frameworks the app links.
- The generated Swift under Swift 6.4, in Swift 6 mode: it compiles, and it is the
  same from the Mac library as from the Linux one.
- M5's `SessionListModel.swift` over the real core, in a program without a window: the
  list is there within half a second of the start, a new session and a new title
  show up by themselves, a cancelled task ends its subscription, the core ends at
  once, and a second app on the same home is refused.
- The rest of the app's Swift, and `Effects`, against stand-ins for SwiftUI written
  for this: that finds a wrong type, not a wrong idea of what Apple's does.
- `project.yml` with XcodeGen 2.49.1, and the scripts with stand-ins for Apple's
  tools.

**Not checked,** for lack of a Mac: `xcodebuild`, the signature, every window, the
effects, and the Intel build.

**Fixed on the way:** the view models asked for the session list before the backend
was up, were refused, and waited five seconds to ask again. Both apps showed an
empty window for that long. They ask once it is up now
(`crates/fleetify-host/src/models.rs`).

## M7 progress

What the existing jobs already do for the native apps is unchanged: `ci.yml` checks
the format of every crate, the GPUI app's too, and runs clippy on all the others on
Windows, Linux and macOS; `deny.yml` covers every dependency in `Cargo.lock`. New,
none of them a required check:

| Workflow | What | When it is red |
|---|---|---|
| `gpui-app.yml` | Clippy and a build of the GPUI app on Linux and Windows. It starts the app on both, waits for its backend and its window, and on Windows closes that and expects a clean end | The change broke the app |
| `native-parity.yml` | The tokens against `ui/src/globals.css`, and the recorded answers against the React UI's modules (`parity-fixtures.mjs --check`) | The React UI moved on: record again, and port what the Rust tests then show |
| `macos-app.yml` | The macOS app, since [M5](#m5-progress) | The change broke the app |

- **The Linux job runs in an Ubuntu 22.04 container,** which settles the oldest
  glibc the app needs
  ([ADR-0013](adr/0013-minimum-os.md#amendment-2026-12-24-the-linux-floor)).
- **Clippy takes the GPUI app alone** (`--no-deps`), since GPUI changes how
  serde_json is compiled for the crates below it
  ([ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-24)).
- **Parity doesn't block a merge.** Whoever changes the React UI needn't know the
  native apps; the red check is for whoever ports the change.

**Checked,** on Linux:

- The Linux job's own steps in that container, one after another: clippy, the build,
  and the start, where the app opened its window on Mesa's software drawing. The
  program asks for glibc 2.35 at most.
- Clippy for `x86_64-pc-windows-msvc` on the GPUI app and on the crates below it, and
  for `aarch64-apple-darwin` on the latter, with empty C compilers: what CI will
  lint there is clean, but nothing was linked.
- Both parity scripts, and every workflow with actionlint.

**Not checked:** the jobs on GitHub, where none has run yet, and so the app's start
on Windows and everything on a Mac.

## Risks

1. **CI scope.** Settled in M6 and M7: `apps/gpui` is a workspace member outside
   `default-members`, the existing jobs leave it out, and it has a job of its own
   ([M7 progress](#m7-progress)). That one isn't required, so a pull request can
   still be merged with the app broken.
2. **Advisories.** Settled in M6: one crate of the GPUI tree, `ttf-parser`, is
   marked unmaintained and has a triaged ignore
   ([ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-24)).
3. **GPUI churn.** `gpui` is pre-1.0, its releases may break APIs, and it
   promises no minimum Rust version, while our toolchain is pinned; exact pins,
   reviewed bumps and a documented fallback ([ADR-0006](adr/0006-gpui-source.md)).
   Dependabot can still propose one of the three pins alone: they aren't on its
   ignore list, which `scripts/ci/check-github-config.test.mjs` fixes. Close such
   a pull request until the list may change.
4. **Linux Browser panel.** wry can't embed a web view in a GPUI window on
   Wayland; the panel may arrive later on Linux ([ADR-0008](adr/0008-webview-strategy.md)).
5. **macOS needs a Mac.** M5 was written on Linux. Its Rust, its generated Swift
   and its logic were checked there, its windows and its Xcode build weren't
   ([M5 progress](#m5-progress)). `.github/workflows/macos-app.yml` builds and
   starts it on GitHub's macOS machine, which it passed. How it looks and feels
   there is still to be checked.
6. **Two copies of the steps around the backend's start.** The start itself is
   shared since M2; the warm-up's order, `identity_changed` and the shutdown are
   not ([M2 progress](#m2-progress)).
7. **Wire types twice** (backend and client) until a shared protocol crate
   exists; the phase's test rule doesn't allow new contract tests, so drift is
   caught by the headless example and the parity tests only.
8. **Tests pinned to today's layout.** Some tests read source files by path
   or walk `src-tauri/src`: the ten tests in `src-tauri/src/lib.rs` (they read
   its source, `Cargo.lock` or `tauri.conf.json`), two in
   `shell/backend_ready.rs`, the `pty.rs` test that includes `ipc/github.rs`,
   the two walks in `shell/mod.rs` (`no_local_token_server`,
   `no_lookup_needs_a_window_with_a_single_webview`), walks in
   `shell/lifecycle.rs`, and the config and lockfile tests in
   `shell/updater.rs`. Moving code breaks or narrows them, and the rules forbid
   changing tests without approval: M1 and M2 list each affected test and stop
   for a decision before touching it.
9. **Test baseline.** CI's test step was advisory (`continue-on-error`) until all
   of this phase was in `main`, and at least one test can't pass at this commit
   as written (`updater::tests::the_updater_asks_fleetify_dev_then_github` expects
   two endpoints, and `tauri.conf.json` lists none). M1 recorded the full
   [test baseline](#m1-progress) before it moved anything, so "the existing
   tests pass unchanged" is measured against it.
10. **One runtime.** Settled in M2: `fleetify-host`'s modules spawn on the runtime
    the app names (`fleetify_desktop::runtime`), Tauri's in the legacy app and
    the host's own in a native one.
11. **The React UI moves on after its logic was ported.** M3's fixtures hold what
    its modules answered when they were recorded ([Parity](#parity)). A change
    to one of them on `main` reaches the native apps only when somebody records
    again and ports it. Since M7, `native-parity.yml` turns red on such a change,
    and on a changed design value.
12. **Protocol rough edges.** The client will meet them first: `send.images` is
    dropped by the backend, two WebSocket commands have no caller and one does
    nothing, markers travel inside `send.message`, most non-session routes return untyped JSON, and
    message paging by timestamp may skip rows that share a boundary timestamp
    (inferred from the SQL, not reproduced). M2 models what exists, flags the
    rest, and changes no API meaning ([INVENTORY.md](INVENTORY.md#4-the-protocol-the-renderer-uses)).
13. **Builds that compose these crates elsewhere** must repeat the root's
    `[patch.crates-io]`, profiles and lockfile changes; every milestone that
    touches them says so in its PR.
14. **Counts in the planning brief** (as of `9790702`; there are 150 commands
    now). The brief speaks of 145 Tauri commands.
    There are 143 (`src-tauri/src/app_commands.rs` and `generate_handler!`
    agree, and no commit ever had 145); 145 is the number of preload API members
    (14 on `window.fleetify`, 131 on `window.electronAPI`). 134 commands are
    reachable through preload and 9 only from the Browser panel's view; 6 of the
    143 have no caller in the renderer. The inventory uses the real lists.

## Open questions

- How many users are on macOS ([ADR-0001](adr/0001-ui-per-platform.md)).
- How the Linux Browser panel embeds ([ADR-0008](adr/0008-webview-strategy.md)).
- Whether client/backend contract tests may be added later (risk 7).
- Whether the host keeps pushing keys to the backend over loopback HTTP
  (`/api/internal/*`, as the shell does today) or calls it directly.
- Whether a macOS app signed differently from the Tauri build reads the
  existing keychain items without a prompt ([ADR-0011](adr/0011-identity-and-secrets.md)).
- Whether file I/O is allowed in `fleetify-viewmodel` (the window size and the
  close policy would need it), or stays in desktop services.
- Whether the backend's pure helpers that the renderer mirrors in TypeScript
  (URL policy, directive neutralising, terminal-session rules, branch names)
  move into a shared crate the view models can link, instead of being ported.
- The parity standard for highlighting (tokens and colours rather than HTML).
- Whether the native apps need the Fleet "looks", the demo fleet and Studio
  (flagged off today). For now the map has one look, today's default "Metro". Today's
  other five, and the command that switches between them, can be added later.
- From when the Tauri app gets fixes only, and what a native app must cover on a
  platform before it replaces the Tauri app there. This is the plan's largest
  risk: the renderer grew from about 105k to 118k lines between 2026-12-07 and
  2026-12-10 alone, and every new screen there has to be built again natively.

## Out of scope

- Real screens, animation and the Fleet scene (they follow the Tauri app's
  design, [rule 10](#rules-for-this-phase), in [Phase 2](SCREENS.md)).
- Redesigning anything.
- Moving features beyond M3's reference modules.
- Deleting, moving or changing the behaviour of `ui/`, `src-tauri/` or `vendor/`:
  they go once the native apps replace the Tauri app.
- Moving releases, packaging or the update channel to the native apps.
- Changing the meaning of the backend's HTTP or WebSocket API (additions are
  allowed).
- Changing the toolchain.

## Definition of done

- [ ] 13 ADRs and the inventory under `docs/native/`
- [ ] The new crates are in the workspace and follow [ADR-0002](adr/0002-crate-boundaries.md)
- [ ] `fleetify-desktop` is split out; the Tauri app works the same and its tests pass
- [ ] The headless example boots the core and prints live events
- [ ] The macOS and GPUI skeletons show the live session list
- [ ] Tokens are generated from one source into Rust and Swift
- [ ] CI runs the new jobs; the old ones are green
