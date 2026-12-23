# ADR-0005: Swift bridge

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0004](0004-state-and-threads.md), [0010](0010-packaging-signing-updates.md), [0013](0013-minimum-os.md)

## Context

The SwiftUI app ([ADR-0001](0001-ui-per-platform.md)) must boot the Rust core,
observe view models and send commands ([ADR-0004](0004-state-and-threads.md)).
It needs a C-compatible library for two architectures, Swift bindings that
stay in step with the Rust API, and a way to ship the MCP sidecars inside the
`.app`.

## Options

1. **UniFFI** (Mozilla, MPL-2.0): Rust proc-macros generate the scaffolding and
   the Swift bindings; supports objects, records, enums, errors, callback
   interfaces and async functions.
2. **swift-bridge** (MIT/Apache-2.0): more control over Swift types; smaller
   community, async support more limited.
3. **Hand-written C ABI + Swift wrapper** (cbindgen): full control; every type,
   callback and async boundary written and kept in step by hand.

## Decision

UniFFI.

- **Version:** the current release is 0.33.0 (MPL-2.0, which `deny.toml`
  already allows: no new licence exception). The version is pinned in M5 after
  checking it builds with Rust 1.100.0.
- **Proc-macro style** (`#[uniffi::export]`, `#[derive(uniffi::Record)]`,
  `uniffi::Object`, `uniffi::Enum`, `uniffi::Error`), no UDL files.
- **UniFFI only in `fleetify-ffi` by default.** The view model, content, client
  and desktop crates carry their UniFFI derives behind an optional `uniffi`
  feature that only `fleetify-ffi` enables ([ADR-0002](0002-crate-boundaries.md)).
- **Event streams:** callback interfaces (`trait ...Observer` implemented in
  Swift), bridged into `AsyncStream` on the Swift side ([ADR-0004](0004-state-and-threads.md)).
- **Async:** Rust async functions are exported as Swift `async` functions.
  Futures that need tokio run on the host's runtime (UniFFI's tokio async
  runtime support), never on a UniFFI-created thread.
- **Entry points:** `fleetify-ffi` exposes `boot(parts)` in Rust only (an
  `AppParts`, [ADR-0002](0002-crate-boundaries.md)).
  The static library Swift links is built from a thin entry crate that depends
  on `fleetify-ffi`, re-exports its scaffolding and exports `boot()` calling it
  with `BasicIntelligence` and no session backends. Another build makes its own
  entry crate the same way with its own parts, and the Xcode project takes the library's path
  as a build setting, so the Swift sources don't change between builds.
- **Build script:** one script (a Node `.mjs` under `scripts/native/`, like the
  repository's other cross-platform scripts) that:
  1. builds the entry crate as a static library for `aarch64-apple-darwin` and
     `x86_64-apple-darwin`, and joins them with `lipo`;
  2. runs `uniffi-bindgen` in library mode on the result to generate the Swift
     sources and the module map;
  3. packages a universal `.xcframework` with `xcodebuild -create-xcframework`;
  4. writes a Swift package (`binaryTarget` + the generated sources) that
     `apps/macos` depends on.
  Generated files are build output, not committed.
- **Project:** `apps/macos/project.yml` (XcodeGen) generates the Xcode project;
  the `.xcodeproj` isn't committed.
- **MCP sidecars** are built universal by the existing
  `scripts/build-sidecars.mjs` and copied into `Fleetify.app/Contents/MacOS/`,
  beside the app's executable: the backend resolves them relative to the running
  executable, as it does today. They are signed with the app (nested code,
  hardened runtime; [ADR-0010](0010-packaging-signing-updates.md)).

## Consequences

- One Rust API, Swift bindings regenerated on every build; a Rust change that
  breaks Swift fails the macOS build, not at run time.
- MPL-2.0 is file-level copyleft: UniFFI's own files stay MPL. M5 confirms how
  the generated binding files are licensed and records it in this ADR.
- The macOS build needs Xcode and a macOS machine; CI gets a macOS runner (M7).
- Two UniFFI questions are verified in M5 and recorded here: the exact
  scaffolding re-export mechanism for the entry crate, and the generated Swift's
  behaviour under Swift 6 strict concurrency.
