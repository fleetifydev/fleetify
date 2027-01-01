# ADR-0007: Content processing

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0004](0004-state-and-threads.md), [0009](0009-design-and-motion-tokens.md)

## Context

Agent output is mostly markdown with code, diffs, tool output and terminal
sessions. Today the renderer does all of it with JavaScript libraries:

| Job | Today (`ui/src`, `package.json`) |
|---|---|
| Markdown | `react-markdown` 10 + `remark-gfm` 4 (an mdast tree) |
| Math | `remark-math` 6 + `rehype-katex` 7 + `katex` 0.19 |
| Code highlighting | `shiki` 1.24 (TextMate grammars, one shared highlighter in `ui/src/lib/shiki.ts`, theme `github-dark`) |
| Code editing | CodeMirror 6 (`@codemirror/*`, `@lezer/highlight`) |
| Terminal | `@xterm/xterm` 5.5 |

Both native UIs need the same results. Rule 7 of this phase applies: only
licences on `deny.toml`'s allow list; GPL is not on it, so Zed's editor and
terminal crates (GPL-3.0) can't be used.

## Options

For each job: process in each UI (Swift libraries on macOS, Rust crates in
GPUI), or process once in the core and let each UI draw the result.

## Decision

Process in the core (`fleetify-content`); the UIs only draw.
`fleetify-content` does no I/O and depends on no UI framework.

| Job | Crate (licence) | Output |
|---|---|---|
| Markdown | `markdown` 1.x, i.e. markdown-rs (MIT): CommonMark + GFM into an **mdast** tree, the same tree model remark gives the renderer today, which keeps the port's behaviour close; gpui-component's markdown view uses the same crate | Our own `ContentNode` tree, mapped from mdast: flat, FFI-friendly, with links checked against an allowed-scheme list as the renderer's link components do |
| Highlighting | Shiki's own TextMate grammars and its two GitHub themes (MIT), run by a small engine in `fleetify-content` (`code/`) on `fancy-regex` (MIT), so colours are today's to the letter. See [what changed](#what-changed) | The stretches of each line that look alike, with their colour and weight |
| Diff | `similar` 3.x (Apache-2.0) | Hunks with line and word-level changes |
| Terminal | `alacritty_terminal` 0.26 (Apache-2.0, MSRV 1.85): VT parsing and the grid | Grid snapshots (cells with colours and flags, cursor, a scrollback window), published per frame like other view model changes ([ADR-0004](0004-state-and-threads.md)). The PTY itself stays where it is today (backend and desktop services). |
| Math | RaTeX 0.1.16 (`ratex-parser`, `ratex-layout`, `ratex-types`, `ratex-font`; MIT), which sets TeX by KaTeX's rules and with its measures. See [what changed](#what-changed) | Pieces between which a line can end, each with its letters, bars and shapes in place. The UIs draw them with KaTeX's fonts (OFL-1.1) |

- **Code editor:** chosen per UI. GPUI: gpui-base's code editor, which
  takes its highlighter from the app (`InputHighlighter`). macOS: an AppKit text view based editor,
  chosen in a later phase with the same licence rule. Read-only code (chat,
  tool cards, diffs) uses the core's spans in both UIs, so highlighting looks
  the same on every platform.
- **Languages:** the set the renderer highlights today (`ui/src/lib/shiki.ts`)
  is the minimum; `scripts/native/code-grammars.mjs` lists it.

## Consequences

- One parser and one highlighter for both UIs; a fix to how agent output reads
  lands once, with tests in Rust (M3 starts with markdown → AST).
- The UIs map `ContentNode`s and spans to their own text systems
  (`AttributedString` / NSAttributedString on macOS, GPUI's styled text).
- Highlighting runs on core threads; long files are highlighted incrementally
  and published as changes, so the UI thread never parses.

## What changed

### Highlighting

Highlighting was to be `syntect` with `two-face`. When it was built, two things spoke
against it: `syntect` needs `bincode` 1, which is unmaintained, and its grammars are
others than Shiki's, so many words would have had another colour than today.

The grammars and themes that `ui/src/lib/shiki.ts` loads are collected by
`scripts/native/code-grammars.mjs` into one packed file of 0.3 MB instead, and
`crates/fleetify-content/src/code` goes through a text with them as VS Code's
`vscode-textmate` does. For real files and samples in all 34 languages, in both themes,
it gave the same colours as Shiki on every line.

It is slower than Shiki once both are warm: 1,340 lines of TSX take 0.45 s instead of
0.15 s, 1,550 of Rust 0.09 s instead of 0.08 s. That is beside the window's thread, so the
text shows at once and its colours come a little later.

### Math

What replaces KaTeX was open. It is **RaTeX**, a rewrite of KaTeX in Rust: it reads the same
TeX, and its tables of letters and gaps are KaTeX's. It needs no JavaScript and no web view, and
says where each letter goes instead of drawing a picture, so a formula has the text's
colour, stays sharp, and can wrap, be selected and be copied as TeX. The other ways were
a JavaScript engine or a hidden web view with KaTeX in it, for the sake of a few formulas,
and showing the source, which is worse than today.

`crates/fleetify-content/src/math.rs` is the only place that knows RaTeX.
What it gives the UIs are types of its own, so another renderer could take its place.

**The risk:** RaTeX is young (0.1.x), and most of it is one person's work. So:

- The version is pinned exactly, and each new one is looked at before it is taken.
- A formula that it can't read shows as it is written, in red, as KaTeX shows one. That is
  also what is left if it had to go.
- What an agent writes reaches it unseen. Over 3.6 million random and broken formulas brought
  no panic, and it refuses what is nested too deeply or grows too large.

The fonts are KaTeX's own, from its npm package. `scripts/native/math-fonts.py` makes each a
family of its own: they don't say which of them are bold or slanted, and GPUI leaves out a
font without an "m" on Linux. The OFL wants another name for such a copy, so they are
called FleetifyMath.

With all of it the GPUI app's release build on Linux is 2.1 MB larger: 70.7 MB instead of
68.6.

**Where it differs from today's**, seen side by side in both themes: a bracket that
`\left` and `\right` stretch is a size larger for a few heights; `\ce` shows its chemistry
where today shows a red command; the rows of `align` are numbered 1, 2, 3 where
today numbers each 1; and a formula that is wider than the text can be scrolled to
its end.

## Open questions

- Whether the macOS editor and the GPUI editor should also share
  highlighting with the core (tree-sitter in the core) once editing is in scope.
