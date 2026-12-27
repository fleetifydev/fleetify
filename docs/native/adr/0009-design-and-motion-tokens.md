# ADR-0009: Design and motion tokens

- **Status:** Proposed
- **Date:** 2026-12-07, amended 2026-12-23 (the same design)
- **Related:** [0002](0002-crate-boundaries.md), [0006](0006-gpui-source.md), [0007](0007-content-processing.md)

## Context

The renderer's design lives in CSS: `ui/src/globals.css` holds about 377
custom property definitions across a light theme, a dark theme and thirteen
colour themes (`data-color-theme`: catppuccin, dracula, github-light, nord, obsidian,
one-dark, pure-black, slate, tokyo-night, vesper, viper, warm, zinc). The brand
colour and its rules are in [BRAND.md](../../BRAND.md); the motion budget of the
Fleet scene is in [FLEET_SCENE.md](../../FLEET_SCENE.md); easing curves are
repeated inline across components (`cubic-bezier(.2,.7,.2,1)`,
`(0.22,1,0.36,1)`, `(0.32,0.72,0,1)` and others), and reduced motion is a CSS
media query.

Two native UIs need the same values, and copying hex codes into Swift and Rust
by hand would drift on the first change.

## Options

1. **Copy values into each UI.** Drifts.
2. **Parse `globals.css` at build time.** Keeps CSS as the source, but CSS isn't
   structured for this (themes by selector, values by cascade), and motion
   isn't in it.
3. **One structured source, generated outputs.**

## Decision

Option 3.

- **Source:** `crates/fleetify-tokens/tokens/*.json`, in the W3C Design Tokens
  Community Group format (`$value`, `$type`, groups), split by kind:
  `color.json` (light, dark and each colour theme; semantic names such as
  `text.primary`, `surface.secondary`, `border.default`, `status.running`,
  `brand`), `typography.json` (Geist family, sizes, weights, line heights,
  tracking), `space.json`, `radius.json`, `shadow.json`, `motion.json`.
- **Initial values** come from `ui/src/globals.css` and [BRAND.md](../../BRAND.md)
  (colours, type) and [FLEET_SCENE.md](../../FLEET_SCENE.md) (motion: spawn
  0.4–0.5 s with bounce 0–0.1; check 0.3–0.4 s; focus spring 0.45–0.6 s, bounce
  0; nothing moves at idle), plus the easing curves used in the renderer, named.
- **Generators:** a binary in `fleetify-tokens` writes
  - a Rust module (`crates/fleetify-tokens/src/generated.rs`): plain structs and
    constants with no UI dependency; `apps/gpui` converts them to GPUI colours
    and durations;
  - a Swift file in the macOS app (`Color`, `Font`, `Animation` values).
  Both outputs are committed, so a reviewer sees the effect of a token change.
- **CI check (M4):** the generator runs in check mode and fails when a committed
  output differs from what the sources produce.
- **Motion policy** is part of the tokens: three levels, `full`, `reduced` and
  `static`. The system's Reduce Motion setting and the app's "Pause motion"
  switch select `static` (final frames, no movement); Low Power Mode drops
  ambient glow; a hidden or minimised window stops all scene motion. This is the
  policy [FLEET_SCENE.md](../../FLEET_SCENE.md) already states, made machine-readable.
- **Brand rules hold:** one brand colour, never a status colour, read from the
  token, never copied ([BRAND.md](../../BRAND.md#rules)).

### The same design

Decided 2026-12-23: the GPUI and SwiftUI apps reproduce today's design exactly.
The Tauri app is the reference, not the tokens alone: a screen is done when it
matches the Tauri app's side by side, at the same window size, in the light and
dark themes and at the same scale, including its hover, focus, empty, loading
and error states and its motion.

- **Tokens carry today's values unchanged.** Rounding a size or merging two
  near-equal colours is a design change, and needs its own decision.
- **Allowed differences** are the ones the Tauri app already has between
  platforms (window buttons, system dialogs, `SF Mono` where it is installed),
  and how each text engine rasterises glyphs: line breaks, sizes and positions
  must match, single pixels of a letter's edge can't.
- **What the design draws with** (`ui/src` without tests at `e4a04c0a`, lines
  that match):

  | Effect | Uses | Files | In GPUI 0.3.0 |
  |---|---|---|---|
  | Letter-spacing | 283 | 84 | missing |
  | `color-mix()` | 185 | 8 | computed into tokens or in Rust |
  | Inset shadows | 92 | 7 | to check in M6 |
  | Blur filters | 46 | 11 | to check in M6 |
  | Backdrop blur | 35 | 4 | to check in M6 |
  | Masks | 22 | 2 | to check in M6 |
  | Radial gradients | 16 | 4 | missing |
  | Conic gradients | 7 | 3 | to check in M6 |

  Letter-spacing matters most: without it, text all over the app has another
  width. M6 finds out how to draw each of these before any real screen is built,
  for example by placing glyphs one by one, or with pre-rendered images for
  gradients that don't change. If one can't be matched, stop and ask.
- The SwiftUI app checks the same list in M5.

## Consequences

- One place to change a colour or a duration for both native UIs.
- The legacy React app keeps its CSS. Until it is retired, a token change that
  should reach it is made in both places; the JSON is the source for native
  work.
- Some tokens can't be drawn by GPUI as it comes: letter-spacing and radial
  gradients ([ADR-0006](0006-gpui-source.md)). They stay in the source, and the
  GPUI app draws them itself ([above](#the-same-design)).
