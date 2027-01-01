# ADR-0009: Design and motion tokens

- **Status:** Proposed
- **Date:** 2026-12-07, amended 2026-12-23 (the same design) and 2026-12-24
  ([what M4 settled](#amendment-2026-12-24-what-m4-settled),
  [how GPUI draws the effects](#amendment-2026-12-24-how-gpui-draws-the-effects),
  [how SwiftUI draws them](#amendment-2026-12-24-how-swiftui-draws-the-effects),
  [what the first screen settled](#amendment-2026-12-24-what-the-first-gpui-screen-settled))
- **Related:** [0002](0002-crate-boundaries.md), [0006](0006-gpui-source.md), [0007](0007-content-processing.md)

> **2027-01-01:** the Tauri app is removed. The reference is that app as it was at `fc318862`, the
> commit it was removed from, and as its last release, v0.4.0. `token-parity.mjs`, which compared the
> tokens with its stylesheet, is gone too: `crates/fleetify-tokens/tokens` is the only source now.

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

  | Effect | Uses | Files | In GPUI 0.3.0, before M6 |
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
- The SwiftUI app draws the same list in M5
  ([below](#amendment-2026-12-24-how-swiftui-draws-the-effects)).

### Amendment 2026-12-24: what M4 settled

- **Two themes, not fifteen.** The app shows only `light` and `dark`: nothing
  calls `setColorTheme`, and a rule at the end of the palettes gives all dark
  colour themes the same colours anyway. So `color.json` holds those two. The
  other palettes stay in `ui/src/globals.css`; a theme the user can pick would
  be a new design, and gets a group of its own then.
- **Only what is drawn.** Many of the root's variables are used by nothing (most
  of `--m-*`, and `--tool-row-*` among them) and are no tokens. Variables
  that hold the same colour in both themes are one token, which names them all.
  Colours that are only close to each other stay apart.
- **A token names its CSS variable** (`$extensions`, `dev.fleetify`), so whoever
  ports a screen finds the token for `var(--c-dim)`, and
  `scripts/native/token-parity.mjs` can compare the two.
- **Scales are named by their values** (`size.s11-5`, `radius.r7`,
  `duration.ms120`). The React UI writes these numbers in place, without roles,
  and inventing roles for them would be a redesign. A step is a value that at
  least five of its files use (twenty for `space.json`). A value of one screen
  comes with that screen, as do the variables a screen sets for itself.
- **The Fleet map's motion is today's** (a spring without bounce, 0.48 s for a
  card to come in), not the ranges of [FLEET_SCENE.md](../../FLEET_SCENE.md),
  which are for a scene that isn't built.
- **The motion policy is code,** `MotionLevel` in `crates/fleetify-tokens`: the
  token format has no type for it, and one implementation serves both apps. Low
  Power Mode selects `reduced`. Today's app knows only Reduce Motion, which stops
  everything, as `static` does.
- **The format** is the Community Group's 2025.10 version. It writes a colour as
  three fractions; `hex`, which it leaves optional, is required here because it
  is what people read, and the generator fails when the two disagree.

### Amendment 2026-12-24: how GPUI draws the effects

M6 drew each effect once with stock GPUI, in `apps/gpui/examples/effects.rs`,
and compared the picture with Chromium's of the same page (900 × 560, scale 1,
dark, Linux). The last column is the mean difference of a pixel's strongest
channel, of 255. Plain text is 4.7 off: the edges of its letters
([allowed](#the-same-design)).

| Effect | How | Off by |
|---|---|---|
| Letter-spacing | Shape the line, then paint its glyphs one by one (`Window::paint_glyph`), each moved by the spaces before it | 4 to 6, as all text |
| Drop shadow under a see-through fill | GPUI paints a shadow under the element too, and CSS doesn't: an image of the shadow with the box cut out | 0.4 |
| Inset shadow | GPUI's own, with **half** of CSS's blur: its radius is the Gaussian's deviation | 0.8 |
| Radial gradient | An image, drawn once; it can move, scale and fade | 0.5 |
| Conic gradient (the turning rings) | An image with a frame for each step of the turn | 1.1 |
| Mask that fades an edge | The background painted over the content, as a gradient | 2.3 |
| Mask that moves over text | Each glyph in the colour the mask gives it at its place | 2.9 |
| Blur filter on text | The text drawn as an SVG with `feGaussianBlur` by resvg, which GPUI brings along | 1.5 to 1.8 |
| Backdrop blur | See below | 1.2 to 1.5 |

- **Backdrop blur.** GPUI can't read back what it has drawn, but the app knows
  what is there: a frosted panel hides its content, draws it a second time
  blurred, and lays its tint on top. Text is blurred as above, boxes by GPUI's
  own shadows, and `saturate()` goes into the colours, since both are linear. So
  whatever can lie under a frosted panel (the chat's messages under its header,
  the Fleet map under the composer) needs a blurred way to draw itself, and gets
  it with its screen. Behind the two dialogs that blur the whole window, that is
  every element on it: the most work of all these, for the last screens.
  The example takes 17 ms to blur one line (release build), so an app does this
  off the UI thread and keeps the result, and text that streams under a panel
  needs something faster, such as a blur of the glyphs' own masks.
- **Text's height.** Chromium rounds a font's ascent and descent to whole pixels
  and rounds down the space above the text; GPUI doesn't, and sits up to a pixel
  lower. The app's text element does what Chromium does.
- **Text's edges.** GPUI on Linux always smooths text with coloured subpixels.
  The Tauri app follows the desktop's setting, so the GPUI app has to read it
  (`font-antialiasing`) and call `App::set_text_rendering_mode`.
- **Geist** has to be shipped as TrueType: GPUI reads no WOFF2. One file
  for each weight: from the variable font, GPUI on Linux draws every weight as
  400.
- **Not compared yet:** scale 2, the light theme, Windows, and the drawing on a
  real GPU, which the pictures above don't show (Xvfb, Mesa's llvmpipe).

### Amendment 2026-12-24: how SwiftUI draws the effects

M5 wrote the same page in SwiftUI, in `apps/macos/Effects/EffectsApp.swift`. It was
written without a Mac, so **nothing in this table has been seen or compared yet**:
it says what to compare
([how](../README.md#the-effects-in-swiftui)).

| Effect | How |
|---|---|
| Letter-spacing | `tracking`, in points: CSS's em times the font's size |
| Drop shadow under a see-through fill | SwiftUI's own with half of CSS's blur, and the box cut out of it (`blendMode(.destinationOut)`) |
| Inset shadow | `ShadowStyle.inner`, with half of CSS's blur |
| Radial gradient | `EllipticalGradient` |
| Conic gradient (the turning rings) | `AngularGradient`, turned by -90°: CSS starts at the top |
| Mask that fades an edge, mask that moves over text | `mask` with a `LinearGradient`, its ends placed as CSS places them for an angle |
| Blur filter on text | `blur`, with CSS's radius |
| Backdrop blur | What is behind the panel, drawn a second time with `blur` and `saturation`: SwiftUI's materials have a fixed look |

The halves are an assumption: that SwiftUI's shadow radius is the Gaussian's
deviation, as GPUI's is. If one of these can't be matched, stop and ask, as for
GPUI.

### Amendment 2026-12-24: what the first GPUI screen settled

Found while the window layout and the sidebar
were laid over today's. Each is done once, in `apps/gpui/src/ui` or `theme.rs`.

- **Parts of a pixel.** GPUI rounds every length to whole device pixels before
  it lays anything out, and a browser only what it draws. Rows of 18.75 px would
  drift apart, a pixel every few rows. Proportions aren't rounded, so an exact
  height is a one-pixel sliver with an aspect ratio (`ui::strut`), and text takes
  its exact width and height the same way.
- **Halves.** GPUI rounds half a pixel down, Chromium up. Each view's content is
  moved by a fifty-thousandth of its size (`ui::nudged`), which decides it.
- **Drop shadows** take **half** of CSS's blur too, as inset ones do
  (`theme::cast`).
- **Rings of 0.5 px** (`box-shadow: 0 0 0 .5px`) are a shadow of one device pixel
  in half the strength at scale 1, as Chromium draws them (`Palette::ring`).
- **Focus rings.** A control without a style of its own gets the ring Chromium
  gives it: 2 px of `#101010` inside its edge, 1 px of white outside
  (`ui::button::own_ring`). It shows only when the keyboard brought the focus, and
  a control that gets the focus back when a menu closes keeps what it had.
- **Tab** goes by what is drawn first. A control that is drawn over others but
  comes before them needs a tab group (`ui::in_turn`).
- **Text smoothing** follows the desktop's setting, read from the settings portal
  (`text_edges.rs`).
- **Scaling** an element isn't possible, so menus and dialogs fade and move in, but
  don't grow by the 1.5 to 2 % they do today.
- **Other scales than 1:** at a fractional scale the rounding of each length may
  still show. Not compared yet.

## Consequences

- One place to change a colour or a duration for both native UIs.
- The legacy React app keeps its CSS. Until it is retired, a token change that
  should reach it is made in both places; the JSON is the source for native
  work.
- Some tokens can't be drawn by GPUI as it comes: letter-spacing and radial
  gradients ([ADR-0006](0006-gpui-source.md)). They stay in the source, and the
  GPUI app draws them itself
  ([above](#amendment-2026-12-24-how-gpui-draws-the-effects)).
