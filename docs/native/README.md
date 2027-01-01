# The apps

Fleetify has two apps over one Rust core: **SwiftUI on macOS** (`apps/macos`, with AppKit
where SwiftUI falls short), and **GPUI on Windows and Linux** (`apps/gpui`). They show the
same screens in the same design. Up to 0.4.0, Fleetify was one Tauri and React app. 0.5.0
is the first release of these two, and the old app isn't in this repository any more.

- [Decisions](#decisions)
- [Architecture](#architecture)
- [Rules](#rules)
- [The GPUI app](#the-gpui-app): [running it](#running-the-gpui-app), [how fast it draws](#how-fast-it-draws)
- [The macOS app](#the-macos-app): [running it](#running-the-macos-app),
  [the effects](#the-effects-in-swiftui), [adding to the bridge](#adding-to-the-bridge)
- [Packages](#packages)
- [CI](#ci)
- [What 0.4.0 had and these don't](#what-040-had-and-these-dont)

## Decisions

Each decision is an ADR under [`adr/`](adr/): context, options, decision,
consequences. They are records: an ADR is changed by a later ADR or an amendment in the same
file, never silently. Most were written while the Tauri app was still there, and say "today"
of it.

| ADR | Decision |
|---|---|
| [0001](adr/0001-ui-per-platform.md) | SwiftUI on macOS, GPUI on Windows and Linux, one Rust core |
| [0002](adr/0002-crate-boundaries.md) | Four layers, and enforced dependency rules |
| [0003](adr/0003-process-model.md) | One process; the core on its own tokio runtime; the backend stays on loopback; UIs talk to it through `fleetify-client` |
| [0004](adr/0004-state-and-threads.md) | View models own state; snapshots plus fine-grained changes, coalesced per frame (≤ 16 ms) |
| [0005](adr/0005-swift-bridge.md) | UniFFI (proc-macros, async, updates asked for one at a time); a script builds a universal XCFramework and a Swift package |
| [0006](adr/0006-gpui-source.md) | Zed's own `gpui` 0.3 from crates.io with gpui-base 1.x, pinned exactly |
| [0007](adr/0007-content-processing.md) | Markdown (markdown-rs), highlighting (Shiki's grammars), diffs (similar) and terminal grids (alacritty_terminal) in the core |
| [0008](adr/0008-webview-strategy.md) | Web content never gets the app's capabilities or tokens; WKWebView on macOS |
| [0009](adr/0009-design-and-motion-tokens.md) | The design, and its tokens in JSON, generated to Rust and Swift and checked in CI |
| [0010](adr/0010-packaging-signing-updates.md) | The packages and their signatures, and one updater for all three systems, which verifies the signature and the checksum |
| [0011](adr/0011-identity-and-secrets.md) | OIDC in `fleetify-desktop`; the platform only opens the browser; secrets stay in the OS store |
| [0012](adr/0012-telemetry.md) | Product events belong in the core; consent gates and ANALYTICS.md unchanged |
| [0013](adr/0013-minimum-os.md) | macOS 14+, Windows 10/11, Linux on Wayland or X11 with Vulkan or GLES |
| [0014](adr/0014-settings-of-the-tauri-app.md) | At its first start, a native app takes what the page of 0.4.0 kept into `ui-state.json` |

## Architecture

UIs only observe view models and send commands; they never touch HTTP, SQLite
or child processes directly. The backend stays on loopback because the MCP
sidecars connect to it.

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
  subgraph core["the core"]
    backend["fleetify-backend<br/>axum on loopback"]
    runtime["fleetify-session-runtime"]
    agents["fleetify-agents"]
    fcore["fleetify-core"]
  end
  sidecars["fleet-*-mcp sidecars"]
  macos --> ffi
  ffi --> host & vm & tokens
  gpui --> host & vm & tokens
  host --> backend & desktop & client & vm
  vm --> client & content & tokens
  desktop --> backend & fcore
  backend --> runtime & agents & fcore
  client -. "HTTP + WebSocket, X-Fleetify-Token" .-> backend
  sidecars -. "loopback + internal secret" .-> backend
```

[ARCHITECTURE.md](../ARCHITECTURE.md) says what each crate is for. The dependency rules
are in [ADR-0002](adr/0002-crate-boundaries.md#dependency-rules). In short: the view model,
content, client and desktop crates depend on no UI framework; UniFFI sits behind an optional
feature; view models reach the network and files only through the client and desktop crates;
the host takes an `AppParts` (the intelligence and the session backends); this repository's
build and any other use the same crates and differ only in the parts passed at the entry
point.

**How an app starts:** `main` calls `services::remote::askpass::run_if_requested` first, then
`environment::prepare`, then `Host::boot`, which takes the home's lock, makes the runtime, and
starts the log, sign-in, the backend and the warm-up. The lock refuses a second app on the same
home, which hands what it was started with to the first and ends.
`crates/fleetify-host/examples/headless.rs` does the same without a window.

**An app that can't start** says "Fleetify couldn't start: …" and why, and adds a line to the
log (`fleetify_host::failed_start`). The macOS app says it in its window. The GPUI app has none
by then, so the system shows it (`apps/gpui/src/failed_start.rs`): a message box on Windows, and
a notification on Linux, besides what it prints. That covers a panic on the window's thread too.

**`FleetMapVm` is not a task.** The camera moves with every frame, so the map belongs to its
window's thread, and the screen passes the time in. It publishes no snapshots.

## Rules

1. **One design.** The reference is Fleetify as its last Tauri app had it: release
   [v0.4.0](https://github.com/fleetifydev/fleetify/releases), and its code at commit
   `fc318862`, which it was removed from. Layout, sizes, type, colours, themes, icons, motion
   and wording come from there, and a toolkit's stock look doesn't replace them
   ([ADR-0009](adr/0009-design-and-motion-tokens.md#the-same-design)).
2. **Both apps.** A change to a screen of one is made in the other too. What both need (state,
   wording rules, colours, sizes) goes into the shared crates, once.
3. **No hardcoded ports or paths.** Every value comes from the environment with a default.
   Development instances take a slot with a `FLEETIFY_HOME` and a port of their own
   (`scripts/dev-slot.mjs`).
4. **Fleet's boundary:** Fleet's orchestration is reached only through the
   `FleetIntelligence` trait (`crates/fleetify-backend/src/intelligence.rs`). Every entry
   point takes an `AppParts`; this repository's build passes `BasicIntelligence` and no session
   backends. New Fleet surfaces follow the `GET /api/features` gates (only an explicit `false`
   hides one).
5. **Licences:** dependencies stay on `deny.toml`'s allow list and pass `cargo deny check`.
   GPL isn't on it, so Zed's editor and terminal crates are out; GPUI (Apache-2.0) is in.
   Every new licence exception is justified in an ADR.
6. **Web content** in the app never gets the app's permissions or its token
   ([ADR-0008](adr/0008-webview-strategy.md)).
7. **An address goes to the system through one check,** `fleetify_desktop::system::link_to_open`:
   web and email links only, whoever wrote them. The GPUI app opens them with `open_page`
   (`state.rs`), and the macOS app with `openPage` (`Chat/Parts.swift`).

## The GPUI app

| Where | What |
|---|---|
| `apps/gpui/src/lib.rs` | `fleetify_gpui::run(AppParts, …)`, the entry point; the binary passes `BasicIntelligence` and no session backends |
| `launch/` | What is before the app: the splash, signing in, the first set-up, and the banners. Also the window itself, and `notification_area/`: Fleetify's icon on Windows, and the window out of view while it stays there |
| `shell.rs`, `title_bar.rs`, `sidebar/` | The window: its title bar, the sidebar, the page |
| `chat/`, `fleet/`, `workspace/`, `library/`, `plugins/`, `routines/`, `settings/`, `github/`, `remote/` | The screens |
| `overlays.rs` | What opens over the window: one menu, the dialogs, the card. Gives the keyboard back afterwards |
| `ui/` | The parts all screens are drawn with: text, icons, buttons, menus, dialogs, motion, scrolling |
| `state.rs` | What the views share, and the commands on the core's runtime |
| `apps/gpui/assets` | The fonts, icons and logos that both apps show. `scripts/native/gpui-icons.mjs`, `geist-fonts.py` and `math-fonts.py` write the icons and the fonts |
| `apps/gpui/examples/effects.rs` | The design's effects that GPUI has no call for, each drawn once ([ADR-0009](adr/0009-design-and-motion-tokens.md#amendment-2026-12-24-how-gpui-draws-the-effects)) |
| `apps/gpui/packaging` | What the packages are made from |

The core runs beside GPUI, on its own runtime. A foreground task awaits the view models'
updates and redraws; the core shuts down after GPUI's `run` has returned, because GPUI gives
its own quit handlers 200 ms.

### Running the GPUI app

```bash
npm run dev          # build it, and run it in this checkout's slot
npm run dev -- 17    # in slot 17
```

That builds the MCP servers next to the app's program, where the backend looks for them, and
runs `cargo run -p fleetify-gpui` without a sign-in, in a folder (`~/.fleetify-native-<slot>`)
and on a port (`8865 + slot`) of its own, so an installed Fleetify isn't touched. By hand,
`FLEETIFY_HOME` has to be set: only a package's app opens `~/.fleetify`
([ADR-0010](adr/0010-packaging-signing-updates.md#the-packages)). Its settings and its log are
in that folder too. [CONTRIBUTING.md](../../CONTRIBUTING.md#development-setup) lists what a
build needs. Of that, CMake and libclang are for the on-device speech engine, which
`--no-default-features` leaves out.

The gates' clippy leaves the crate out, so run it by hand, as the crate's own CI job does:

```bash
cargo clippy -p fleetify-gpui --all-targets --no-deps -- -D warnings
```

## How fast it draws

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

## The macOS app

| Where | What |
|---|---|
| `crates/fleetify-ffi` | What Swift sees of the core: start and end it, wait for the backend, follow the view models |
| `apps/macos/core` (`fleetify-macos`) | The library Swift links: `fleetify-ffi` with `BasicIntelligence` and no session backends; in a debug build also [Fleet's surfaces](#running-the-macos-app) |
| `crates/fleetify-bindgen` | UniFFI's generator, which writes the Swift side from that library |
| `scripts/native/macos-core.mjs` | Builds both and the MCP servers into `apps/macos/build`, as a Swift package |
| `scripts/native/macos-app.mjs` | That, then XcodeGen, `xcodebuild`, and the app in a development slot |
| `apps/macos/project.yml` | The Xcode project's source |
| `apps/macos/Fleetify` | The app: `Model/` has what follows the view models, `UI/` the parts all screens are drawn with, and the other folders the screens |
| `apps/macos/Effects` | The design's effects in SwiftUI, to compare ([below](#the-effects-in-swiftui)) |

What was decided on the way is in
[ADR-0005](adr/0005-swift-bridge.md#amendment-2026-12-24-what-m5-settled).

### Running the macOS app

It needs a Mac with **Xcode 26 or newer**, **XcodeGen** (`brew install xcodegen`),
**Node** 22 to 24, **CMake** (`brew install cmake`) for the speech engine, and
**Rust** through [rustup](https://rustup.rs), which installs the release that
`rust-toolchain.toml` names by itself. In the repository's root:

```bash
npm run dev          # or: npm run dev:macos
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

**What to look at on a Mac** after a change that could touch much is listed in
[macos-checklist.md](macos-checklist.md). Without one, look at the pictures of the window
that CI keeps (`macos-pictures`, at the end of a run of `macos-app.yml`).

### The effects in SwiftUI

The `Effects` scheme draws the page that `apps/gpui/examples/effects.html` draws in
a browser. It takes a folder with Geist's fonts as its argument (the scheme's
*Arguments*), under the names `EffectsApp.swift` gives; fontTools' instancer makes
them from the variable font in `node_modules/@fontsource-variable/geist`. Without
one, text is in the system's font. Compare the two on the same screen, and write
what differs into
[ADR-0009](adr/0009-design-and-motion-tokens.md#amendment-2026-12-24-how-swiftui-draws-the-effects),
as was done for GPUI. SwiftUI has all of them but two, which `EffectsApp.swift` draws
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

## Packages

`node scripts/native/package.mjs <deb|rpm|appimage|nsis|dmg>` makes a package from a release
build, on the system it is for. [ADR-0010](adr/0010-packaging-signing-updates.md#the-packages)
says what is in them and what the script needs. The icons are in
[`assets/icons`](../../assets/icons/README.md).

## CI

| Workflow | What |
|---|---|
| `ci.yml` | The format of every crate, the GPUI app's too; clippy on all the others on Windows, Linux and macOS; their tests on Windows; the scripts' tests |
| `gpui-app.yml` | Clippy and a build of the GPUI app on Linux and Windows. It starts the app on both, waits for its backend and its window, and on Windows closes that: it has to keep running in the notification area, and to end with its window once the setting is off. Then it makes the packages, and installs and starts them |
| `macos-app.yml` | Builds the macOS app, starts it, and keeps pictures of its window |
| `deny.yml` | Licences, advisories and sources of every dependency in `Cargo.lock` |

- **The apps' workflows aren't required checks,** so a pull request can be merged with an app
  broken: look at them.
- **The Linux job runs in an Ubuntu 22.04 container,** which settles the oldest glibc the app
  needs ([ADR-0013](adr/0013-minimum-os.md#amendment-2026-12-24-the-linux-floor)).
- **Clippy takes the GPUI app alone** (`--no-deps`), since GPUI changes how serde_json is
  compiled for the crates below it
  ([ADR-0006](adr/0006-gpui-source.md#amendment-2026-12-24)).
- **GPUI's three pins** (`gpui`, `gpui_platform`, `gpui-base`) move together. Dependabot can
  propose one of them alone: close such a pull request.

Much of what the view models and the content crate do was ported from the web UI of 0.4.0, and
tests hold it to that UI's recorded answers
([TESTING.md](../TESTING.md#the-recorded-answers)).

## What 0.4.0 had and these don't

- **A web page beside the chat** in the GPUI app: a page opens in the user's own browser, and
  agents use the browser that nobody sees
  ([ADR-0008](adr/0008-webview-strategy.md)). The macOS app has it.
- **On Fleet's map,** the other looks, the demo, and the blur behind what lies over the map.
  In its panel, decisions, reports and what Fleet itself spent.
- **In the files beside a chat,** folding code.
- **Product events of the interface** ([ANALYTICS.md](../ANALYTICS.md#product-analytics-posthog)).
- **Growing and blurring** as something opens, in the GPUI app: GPUI can do neither to an
  element.
