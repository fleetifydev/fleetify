# ADR-0001: One native UI per platform

- **Status:** Accepted
- **Date:** 2026-12-07, amended 2026-12-23 (the Tauri app is retired)
- **Related:** [0002](0002-crate-boundaries.md), [0006](0006-gpui-source.md), [0013](0013-minimum-os.md)

> **2027-01-01:** the Tauri app is removed, and 0.5.0 is the first release of the native apps. What is
> said of it below is as it was.

## Context

Fleetify is one Tauri v2 process: the Rust shell (`src-tauri/`, about 34k lines,
143 commands) starts the embedded axum backend (`crates/fleetify-backend`) on
loopback, and a React renderer (`ui/src`, about 105k lines of TypeScript and TSX
without tests) draws everything in the platform webview: WKWebView on macOS,
WebView2 on Windows, WebKitGTK on Linux.

The webview has cost us real work. Two of the three patches we carry in
`vendor/tauri-runtime-wry` exist only to keep a frame or the Browser panel's
webview from using the app's IPC, and the third repositions child webviews that
WebKitGTK would otherwise stack below the content
(`vendor/tauri-runtime-wry/FLEETIFY_PATCH.md`).
Smooth scenes such as the Fleet map ([FLEET_SCENE.md](../../FLEET_SCENE.md))
need two Rive runtimes because the Linux webview can't run the full one.

We want native rendering and platform behaviour, without giving up the shared
Rust core that already holds the backend, the agent bridges and the session
runtime.

## Options

1. **Stay on Tauri + React.** Cheapest; keeps every webview limitation above.
2. **GPUI everywhere.** One UI codebase in Rust. On macOS the app would not feel
   native (GPUI draws its own controls), and Apple-specific surfaces (menu bar
   extras, widgets, system settings integration) would need Swift anyway.
3. **GPUI everywhere, plus SwiftUI surfaces on macOS.** GPUI draws the whole
   window into its own Metal layer; SwiftUI can't take part in that window in
   any meaningful way and could live only in separate surfaces (menu bar,
   widgets). We would build and maintain a Swift toolchain while the Mac's main
   experience stays GPUI.
4. **SwiftUI on macOS, GPUI on Windows and Linux, one Rust core under both.**
   Two UI codebases, each native to its platforms.

## Decision

Option 4.

- **macOS:** a SwiftUI app. Where SwiftUI falls short, AppKit (long lists, rich
  text) and Metal (the Fleet scene). GPUI may be compiled on macOS for
  development convenience only; it is not a macOS product.
- **Windows and Linux:** a GPUI app ([ADR-0006](0006-gpui-source.md) picks the
  GPUI source).
- **One design:** both apps look and move like the Tauri app does today
  ([ADR-0009](0009-design-and-motion-tokens.md#the-same-design)). "Native" is
  about rendering, input, accessibility and system integration, not about a new
  look: the SwiftUI app draws Fleetify's own controls, not the system's.
- **Shared Rust core:** business logic, UI logic (view models), content
  processing and desktop services. Both UIs only draw and send commands
  ([ADR-0002](0002-crate-boundaries.md)).
- **Tauri is retired** (decided 2026-12-23). The native apps replace the Tauri +
  React app; the two are not kept side by side for good. Until a native app
  covers what users need on a platform, the Tauri app is what ships there and
  keeps working as it does today. After that, `ui/`, `src-tauri/` and `vendor/`
  are removed, in a change of their own.

## Consequences

- Two UI codebases. Phase 1's main job is therefore to move UI logic into Rust
  (`fleetify-viewmodel`, `fleetify-content`) so each UI is a thin drawing layer.
  Anything left in a UI is written twice.
- A Swift toolchain, Xcode and a macOS CI runner join the project
  ([ADR-0005](0005-swift-bridge.md), M7).
- Until the Tauri app is removed there are three UIs. Code that only it uses
  (Tauri windows, the tray, the IPC layer) gets no refactoring beyond what
  moving shared code out of it needs.
- macOS 11 to 13 lose their app when the Tauri app goes: the SwiftUI app needs
  macOS 14 ([ADR-0013](0013-minimum-os.md)).
- Accessibility comes from each platform: SwiftUI's own, and AccessKit through
  GPUI ([ADR-0006](0006-gpui-source.md)).
- A throwaway prototype rebuilt the onboarding screens in GPUI 0.2.2 and matched
  the design closely (about 2.9k lines of Rust for about 5.2k lines of React),
  but surfaced gaps the GPUI app will have to fill: no text input element, no
  letter-spacing, no radial gradients, and CSS-incompatible shadow and auto-margin
  behaviour ([ADR-0006](0006-gpui-source.md) records which of these the chosen
  GPUI still has).

## Open questions

- **How many users are on macOS?** The decision is most clearly right when the
  Mac share is high. Dashboard sync's `device_heartbeat` carries each device's
  `platform` ([ANALYTICS.md](../../ANALYTICS.md)); the share should be read from
  there before the macOS app is staffed beyond its skeleton.
- From when the Tauri app gets fixes only, and what a native app must cover on a
  platform before it replaces the Tauri app there.
