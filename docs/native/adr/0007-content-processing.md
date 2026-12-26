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
| Math | **open question** (below) | — |

- **Code editor:** chosen per UI. GPUI: gpui-base's code editor, which
  takes its highlighter from the app (`InputHighlighter`). macOS: an AppKit text view based editor,
  chosen in a later phase with the same licence rule. Read-only code (chat,
  tool cards, diffs) uses the core's spans in both UIs, so highlighting looks
  the same on every platform.
- **Languages:** the set the renderer highlights today (`ui/src/lib/shiki.ts`)
  is the minimum; the [inventory](../INVENTORY.md) lists it.

## Consequences

- One parser and one highlighter for both UIs; a fix to how agent output reads
  lands once, with tests in Rust (M3 starts with markdown → AST).
- The UIs map `ContentNode`s and spans to their own text systems
  (`AttributedString` / NSAttributedString on macOS, GPUI's styled text).
- Highlighting runs on core threads; long files are highlighted incrementally
  and published as changes, so the UI thread never parses.

## What changed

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

## Open questions

- **Math (KaTeX's replacement).** Candidates: render TeX math to SVG or
  glyph runs in Rust, or to images through a hidden web view, or show the source
  in a monospace block until a renderer is chosen. To be decided before the chat
  screen is built natively.
- Whether the macOS editor and the GPUI editor should also share
  highlighting with the core (tree-sitter in the core) once editing is in scope.
