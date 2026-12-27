# ADR-0006: Where GPUI comes from

- **Status:** Proposed
- **Date:** 2026-12-07, amended 2026-12-23 and 2026-12-24
- **Related:** [0001](0001-ui-per-platform.md), [0002](0002-crate-boundaries.md), [0013](0013-minimum-os.md)

> **Amended on 2026-12-23:** the source is now Zed's own `gpui` 0.3 from
> crates.io, not the `gpui-pre` snapshots. See the
> [amendment](#amendment-2026-12-23); where it and the text below differ, the
> amendment holds. **On 2026-12-24** M6 took
> [gpui-base instead of gpui-component](#amendment-2026-12-24) and measured the
> CPU.

## Context

The Windows and Linux app is built on GPUI, Zed's UI framework (Apache-2.0),
with gpui-component for ready-made widgets ([ADR-0002](0002-crate-boundaries.md)).
GPUI has no stable release line: Zed develops it inside its own repository.
The choice of source has to satisfy:

- **Rust 1.100.0**, the toolchain pinned in `rust-toolchain.toml` (rule: don't
  move the toolchain for GPUI).
- **`deny.toml`:** licences on the allow list, and **crates.io as the only
  source** (`unknown-git = "deny"`, `allow-git = []`). A git source is a policy
  change and needs this ADR to justify it.
- **Accessibility** through AccessKit.
- **CPU in continuous animation** (the Fleet scene, streaming text): idle must
  cost nothing, animation must stay within budget.
- **Mature Windows and Linux backends.**
- **gpui-component compatibility.**

## Options

| | crates.io `gpui` 0.2.2 | Zed `main` at a pinned git rev | `gpui-pre` 0.3.x | `gpui-fast` 0.1.x |
|---|---|---|---|---|
| What | Zed's last crates.io release | Zed's repository, pinned | Weekly crates.io snapshots of Zed `main`, the whole GPUI family (`gpui-pre`, `-platform`, `-linux`, `-windows`, `-macos`, `-wgpu`, `-d3d11`…) | A fork of the snapshots with rendering and layout optimizations |
| Age | 2025-10-22 | today | 0.3.16 = `zed@344bcda`, published 2026-12-07 | 0.1.22, published 2026-12-07 |
| Published by | Zed | — | the gpui-component maintainer | the gpui-component maintainer |
| Rust 1.100.0 | builds, with two local fixes (below) | Zed pins 1.100.0 today | **builds with no patches** (measured) | not measured |
| Sources | crates.io | git: Zed **and** Zed's own git pin of `wgpu` (gfx-rs) | crates.io (`wgpu` 30 from crates.io) | crates.io |
| `deny.toml` | not measured | needs two `allow-git` entries | **licences ok, sources ok, bans ok** with today's file (measured) | not measured |
| AccessKit | no | yes (`accesskit`, `accesskit_unix`, `accesskit_windows`) | yes (`accesskit` 0.25, `accesskit_unix`, `accesskit_windows`) | as gpui-pre |
| Linux renderer | blade (Vulkan only) | wgpu (Vulkan or GLES) | wgpu (Vulkan or GLES) | as gpui-pre |
| Windows renderer | DirectX (HLSL shaders, DirectWrite) | Direct3D 11 | Direct3D 11 | as gpui-pre |
| gpui-component | not compatible with current releases | no guarantee at an arbitrary rev | **gpui-component 0.13.0 pins `gpui-pre =0.3.16`** | optional backend of gpui-component |

What was measured on 2026-12-07, on Linux (x86_64, Intel Meteor Lake, GNOME on
Wayland):

- A throwaway app on crates.io `gpui` 0.2.2 needed a `[patch.crates-io]` copy of
  `xattr` 0.2.3 (it uses `libc::ENOATTR`, which libc 0.2.191 dropped on Linux)
  and a link shim for `libxkbcommon-x11`. It also showed gaps the GPUI app will
  have to fill: no text input element, no letter-spacing, no radial gradients,
  shadows painted under the element, and `gap` ignored next to an auto margin.
- A probe depending on `gpui-component` 0.13.0, `gpui-pre` and
  `gpui-pre-platform` 0.3.16 built on Rust 1.100.0 with no patches (cold debug
  build with dependencies optimized: about 7 minutes on a 14-thread laptop
  CPU). The binary links
  only libc, libm and libgcc_s: the windowing, input and graphics libraries are
  loaded at run time, so the Linux build needs no `-dev` packages. It opened a
  window on Wayland and under an X server without errors. `xattr` is no longer in
  the tree. `gpui-pre` 0.3.16 has inset shadows; it still has no letter-spacing
  and no radial gradients.
- `cargo deny check` with today's `deny.toml` on that probe: licences, sources
  and bans pass. Advisories fail on four crates marked unmaintained:
  `instant` (RUSTSEC-2024-0384, via gpui-component), `paste`
  (RUSTSEC-2024-0436, via gpui-component), `ttf-parser` (RUSTSEC-2026-0192, via
  gpui-pre) and `rustls-pemfile` (RUSTSEC-2025-0134, on another target).
- CPU: GPUI stops drawing when its window is hidden (0% CPU measured with the
  0.2.2 app occluded while its backdrop animated). Continuous animation in a
  visible window has not been measured yet: see Consequences.

## Decision

Use the **`gpui-pre` family with gpui-component**, from crates.io:

- `gpui = { package = "gpui-pre", version = "=0.3.16" }`,
  `gpui_platform = { package = "gpui-pre-platform", version = "=0.3.16" }` and
  `gpui-component = "=0.13.0"`, pinned with `=` and moved together, in a PR of
  their own (`deps:`) that names the Zed commit the snapshot comes from.
- No change to `deny.toml`'s sources. When `apps/gpui` joins the workspace (M6),
  the four unmaintained advisories get triaged `ignore` entries with reasons,
  like the existing ones, or are fixed upstream first.
- **Fallback:** if the snapshots stop or fall far behind, switch to Zed `main` at
  a pinned rev. That needs `allow-git` entries for `zed-industries/zed` and for
  the `wgpu` rev Zed pins, and an amendment to this ADR. Vendoring is the last
  resort.
- `gpui-fast` stays an option if the M6 measurements show GPUI's own rendering
  costs too much.

## Consequences

- No git sources and no new licence exceptions today; Zed's current Windows
  (Direct3D 11) and Linux (wgpu) backends and AccessKit come with the snapshot.
- **Supply chain:** the snapshots are republished by one maintainer outside Zed.
  Exact pins, `Cargo.lock`, `cargo deny` advisories and a review of the Zed
  commit range at every bump keep that visible; the fallback keeps it reversible.
- Weekly pre-1.0 snapshots break APIs. We move deliberately (roughly monthly or
  when a fix is needed), not every week. The probe already hit one change:
  `open_window` now returns a task.
- **M6 measures CPU** in a release build with a visible window: idle (must be
  about 0%), a continuous animation like the Fleet scene's glow, and streaming
  text, on Wayland, X11 and Windows. The results are added to this ADR; if they
  are out of budget, `gpui-fast` is evaluated.
- Design tokens that GPUI can't render yet (letter-spacing, radial gradients)
  are recorded in [ADR-0009](0009-design-and-motion-tokens.md#the-same-design).
  The design doesn't change to suit GPUI: M6 finds a way to draw them.

## Amendment (2026-12-23)

Two days after this decision, on 2026-12-09, Zed published `gpui` 0.3.0 and
`gpui_platform` 0.3.0 on crates.io, from a repository of their own
([zed-industries/gpui](https://github.com/zed-industries/gpui)). `gpui-pre` has
had no release since 0.3.16 (2026-12-07), after one a week until then.
gpui-component 1.0.0 (2026-12-14) and 1.1.0 (2026-12-21) pin `gpui =0.3.0`.

**Decision:** `gpui = "=0.3.0"`,
`gpui_platform = { version = "=0.3.0", features = ["wayland", "x11"] }` and
`gpui-component = "=1.1.0"`, pinned and moved together as above. The reason for
the snapshots, that Zed had no current release, is gone, and so is most of their
supply-chain risk.

Measured on 2026-12-23, with a throwaway app on the same kind of machine as
above (Linux, x86_64):

- **Rust 1.100.0:** builds with no patches (a cold debug build without debug
  info: about 4 minutes).
- **It draws:** under a headless X server (Xvfb, no DRI3) the window showed its
  text and shapes. A prototype had found that `gpui-pre` opened windows there
  and drew nothing.
- **`deny.toml`:** licences, sources and bans pass. Advisories fail on two
  crates marked unmaintained, `paste` and `ttf-parser`; `instant` and
  `rustls-pemfile` are no longer in the tree.
- **Linux features are off by default:** without `wayland` or `x11`,
  `gpui_platform` opens no visible window.
- **One build package is needed again:** linking wants `libxkbcommon-x11`'s
  development package (`libxkbcommon-x11-dev` on Debian and Ubuntu).
- **Still missing:** letter-spacing and radial gradients.

What to watch:

- gpui-component 1.1.0 still takes its macros from `gpui-pre-macros =0.3.16`.
- `gpui` promises no minimum Rust version and follows the latest stable one. If
  a bump needs a newer toolchain than the pinned one, stop and ask.
- Its README lists fixes that exist only as git patches (`calloop`,
  `khronos-egl`). We don't take them: they'd need `allow-git` entries. If M6
  meets one of those bugs, this ADR is amended first.
- **Fallback:** Zed's repository at a pinned rev, as above. `gpui-fast` stays an
  option on the same terms.

Not measured then: Windows, CPU, and a Wayland session (M6).

## Amendment (2026-12-24)

What M6 changed and measured.

**Decision:** `gpui-base = "=1.1.0"` takes gpui-component's place, next to the
same `gpui` and `gpui_platform`. Both come from
[gpui-kit](https://github.com/longbridge/gpui-kit): gpui-base has the behaviour
(text fields, the code editor, text selection, popovers, dialogs, virtual lists,
focus, accessibility) without a look, and gpui-component puts a design of its own
on top. Ours has to be [the same as today's](0009-design-and-motion-tokens.md#the-same-design),
so that design would only be in the way. The tree gets about 60 crates smaller.
The crate `gpui-kit` itself only re-exports these at
matching versions; exact pins do that here.

**Advisories:** `ttf-parser` (RUSTSEC-2026-0192) is the only one left in what is
built. `paste` (RUSTSEC-2024-0436) stays in `Cargo.lock`, through a feature of
`image` that nothing turns on. Both have a triaged ignore in `deny.toml` and
`osv-scanner.toml`.

**Other sources, looked at for backdrop blur,** which stock GPUI doesn't have:

- `gpui-fast` 0.1.24 doesn't have it either.
- `gpui-ce` 0.3.0, a community fork, has it, blur filters and letter-spacing as
  well, and drew them close to Chromium in the same test. But gpui-kit doesn't
  build on it, so every field, list and editor would be ours to write.
- Zed closed two pull requests that add it, without a decision to take it later.

Stock GPUI stays: M6 found a way to draw each effect with it
([ADR-0009](0009-design-and-motion-tokens.md#amendment-2026-12-24-how-gpui-draws-the-effects)).
If that turns out too slow or too much work for the screens that blur a whole
window, `gpui-ce` is the first to look at again.

**CPU,** as a share of one core, in a release build (`apps/gpui/examples/effects.rs`,
900 × 560, scale 1) on Linux with an Intel Meteor Lake GPU, under a GNOME Shell 50
without a screen:

| | Wayland | X11 (Xwayland) |
|---|---|---|
| At rest | 0.0 % | 0.4 % |
| A light that moves and a ring that turns | 4.8 % at 28 frames a second | 9.6 % at 60 |
| Text streaming into 24 rows | 10.0 % at 27 frames a second | 16.4 % at 60 |

The Wayland window had no focus there, and GPUI draws a window without focus
about 30 times a second, so count on twice as much for one that has it. That is
within budget; `gpui-fast` isn't needed. The GPU's own load wasn't measured.

**GPUI turns on serde_json's `preserve_order`** for the whole binary, so in this
app the core writes a JSON object's keys in the order they were set, and in the
Tauri app sorted. Nothing may depend on that order:

- What is stored and compared doesn't. A request's digest sorts the keys itself,
  and the session log's chain hashes the text it stored. The key of an "Always
  allow" answer did, and would have asked again for the same input in another
  order; it sorts them now (`bridges/permission.rs`).
- With the feature on, two of the core's tests fail that compare a prompt's
  printed text: `the_question_prompt`, by the order only, and
  `the_permission_prompts_of_each_bridge`, which
  [already failed on `main`](../README.md#m1-progress) for another reason. So CI
  has to test the core apart from `fleetify-gpui`, as it does now.
- `Value` is larger that way, which sets off a clippy lint in
  `fleetify-session-runtime`: `fleetify-gpui` is linted with `--no-deps`.

**Not measured:** Windows, which needs a Windows machine.
