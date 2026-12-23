# ADR-0013: Minimum operating systems

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0001](0001-ui-per-platform.md), [0006](0006-gpui-source.md), [0008](0008-webview-strategy.md), [0010](0010-packaging-signing-updates.md)

## Context

The Tauri app supports macOS 11.0 and later (`bundle.macOS.minimumSystemVersion`),
Windows 10 and 11 (WebView2), and Linux with WebKitGTK. The native apps are new
and can choose their floor; each OS version supported costs testing.

## Options

- **macOS:** 13 (the view model bridge would use `ObservableObject` instead of
  Observation, and no Metal shader effects) or 14.
- **Windows:** 10 and 11, or 11 only.
- **Linux:** Vulkan only (what GPUI 0.2.2 needed) or Vulkan with a GLES
  fallback (what the chosen GPUI's wgpu renderer offers).

## Decision

### macOS: 14 (Sonoma) and later, Apple silicon and Intel

- The Observation framework (`@Observable`), which the view model bridge relies
  on ([ADR-0004](0004-state-and-threads.md)), needs macOS 14.
- SwiftUI's Metal shader effects (`colorEffect`, `layerEffect`,
  `distortionEffect`), which the Fleet scene can use, need macOS 14.
- Universal binary: `arm64` and `x86_64` ([ADR-0005](0005-swift-bridge.md)).
- macOS 11–13 users keep the Tauri app until it is retired
  ([ADR-0001](0001-ui-per-platform.md)).

### Windows: 10 and 11, x64

- GPUI's Windows backend renders with Direct3D 11 and DirectWrite
  ([ADR-0006](0006-gpui-source.md)).
- The embedded browser uses WebView2 through wry, as Tauri does today: present
  on Windows 11, installed by the Evergreen bootstrapper on Windows 10
  ([ADR-0008](0008-webview-strategy.md)).
- The exact Windows 10 build floor, and Windows on Arm, are measured in M6 and
  recorded here.

### Linux: x86_64, Wayland or X11

What GPUI needs, from the `gpui-pre` 0.3.16 build, and to be confirmed with `gpui`
0.3.0 in M6 ([ADR-0006](0006-gpui-source.md)):

- **Graphics:** wgpu, with Vulkan or OpenGL ES 3 (through EGL) as the backend,
  so a machine without a Vulkan driver can still run on GLES. The 0.2.2 GPUI we
  prototyped with needed Vulkan; the newer renderer widens this.
- **Windowing and input:** Wayland (xdg-shell; client-side decorations on GNOME,
  which has no server-side decorations) or X11; xkbcommon for keyboards.
- **Run-time libraries, not build-time ones:** the probe binary links only
  libc, libm and libgcc_s, and loads the windowing, input and graphics
  libraries when it starts. Packages declare them as run-time dependencies
  (Vulkan or EGL/GLES drivers, libxkbcommon and libxkbcommon-x11, wayland-client,
  libxcb, fontconfig and freetype where used).
- **Embedded browser:** WebKitGTK 4.1 and GTK 3 through wry, as the Tauri app
  needs today ([ADR-0008](0008-webview-strategy.md)).
- **glibc floor:** set by the oldest distribution the release is built on; M7
  picks the build image and records the floor here.

## Consequences

- Fewer macOS versions to test natively, and modern SwiftUI APIs from the start.
- The Tauri app remains the answer for older macOS until it is retired.
- Linux packaging lists GPUI's run-time dependencies; building needs one
  package, `libxkbcommon-x11-dev`.
- Three measurements are owed to this ADR: Windows build floor (M6), Windows on
  Arm (M6), glibc floor (M7).
