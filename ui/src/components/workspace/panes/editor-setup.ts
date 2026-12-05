/**
 * CodeMirror for the file pane: the language extension for a file's
 * extension, and the editor's extension list (theme, keymaps, search, save).
 */
import type { ViewUpdate } from "@codemirror/view";
import type { Extension } from "@codemirror/state";
import { MONO, SANS } from "@/components/workspace/typography";
import { getTheme } from "@/lib/themes";

/* ─── CodeMirror Editor ─── */
async function getLanguageExtension(ext: string) {
  const map: Record<string, () => Promise<unknown>> = {
    py:   () => import("@codemirror/lang-python").then(m => m.python()),
    pyw:  () => import("@codemirror/lang-python").then(m => m.python()),
    js:   () => import("@codemirror/lang-javascript").then(m => m.javascript()),
    mjs:  () => import("@codemirror/lang-javascript").then(m => m.javascript()),
    jsx:  () => import("@codemirror/lang-javascript").then(m => m.javascript({ jsx: true })),
    ts:   () => import("@codemirror/lang-javascript").then(m => m.javascript({ typescript: true })),
    tsx:  () => import("@codemirror/lang-javascript").then(m => m.javascript({ jsx: true, typescript: true })),
    json: () => import("@codemirror/lang-json").then(m => m.json()),
    jsonc:() => import("@codemirror/lang-json").then(m => m.json()),
    md:   () => import("@codemirror/lang-markdown").then(m => m.markdown()),
    mdx:  () => import("@codemirror/lang-markdown").then(m => m.markdown()),
    html: () => import("@codemirror/lang-html").then(m => m.html()),
    htm:  () => import("@codemirror/lang-html").then(m => m.html()),
    css:  () => import("@codemirror/lang-css").then(m => m.css()),
    scss: () => import("@codemirror/lang-css").then(m => m.css()),
    sass: () => import("@codemirror/lang-css").then(m => m.css()),
    rs:   () => import("@codemirror/lang-rust").then(m => m.rust()),
    cpp:  () => import("@codemirror/lang-cpp").then(m => m.cpp()),
    c:    () => import("@codemirror/lang-cpp").then(m => m.cpp()),
    h:    () => import("@codemirror/lang-cpp").then(m => m.cpp()),
    java: () => import("@codemirror/lang-java").then(m => m.java()),
    sql:  () => import("@codemirror/lang-sql").then(m => m.sql()),
    yml:  () => import("@codemirror/lang-yaml").then(m => m.yaml()),
    yaml: () => import("@codemirror/lang-yaml").then(m => m.yaml()),
  };
  const fn = map[ext];
  return fn ? fn() : null;
}

/* ── Per-Fleet-theme CodeMirror skin ──
   Uses oneDark highlight style (syntax colors) on all dark themes,
   but overrides the background/gutter/cursor to match the active Fleet theme.
   Exported for tests.
*/
export async function buildEditorExtensions(
  colorThemeId: string,
  isDark: boolean,
  ext: string,
  onUpdate: (update: ViewUpdate) => void,
) {
  const themeDef = getTheme(colorThemeId);
  const accent   = themeDef.preview.accent;
  const sidebarBg= themeDef.preview.sidebar;

  // All CM modules imported together in one Promise.all so Vite always
  // resolves to the SAME module instance. Mixing dynamic imports from
  // multiple call-sites causes "Unrecognized extension value" errors
  // because instanceof checks break when two copies of @codemirror/state
  // are loaded.
  const [
    { EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter,
      drawSelection, dropCursor, rectangularSelection, crosshairCursor },
    { EditorState, Compartment },
    { defaultKeymap, history, historyKeymap, indentWithTab },
    { syntaxHighlighting, HighlightStyle, defaultHighlightStyle, bracketMatching, indentOnInput, foldGutter },
    ,
    { search, searchKeymap, SearchQuery, setSearchQuery, findNext, findPrevious, closeSearchPanel },
    { tags: t },
    langExt,
  ] = await Promise.all([
    import("@codemirror/view"),
    import("@codemirror/state"),
    import("@codemirror/commands"),
    import("@codemirror/language"),
    import("@codemirror/theme-one-dark"),
    import("@codemirror/search"),
    import("@lezer/highlight"),
    getLanguageExtension(ext),
  ]);

  // Vesper theme by Raunofreiberg — warm dark, orange accents, mint strings
  const V = {
    bg:      "#101010",
    fg:      "#FFFFF0",
    orange:  "#FFC799",
    mint:    "#99FFE4",
    comment: "#4B4B4B",
    muted:   "#8D8D8D",
  };
  const darkHighlightStyle = HighlightStyle.define([
    // Headings + markers → Vesper orange
    { tag: [t.heading1, t.heading2, t.heading3, t.heading4, t.heading5, t.heading6],
      color: V.orange, fontWeight: "bold" },
    { tag: t.heading,               color: V.orange, fontWeight: "bold" },
    { tag: t.processingInstruction, color: V.orange },
    { tag: t.contentSeparator,      color: V.comment },
    { tag: t.meta,                  color: V.orange },
    // Strings, URLs, inline code → mint
    { tag: [t.string, t.special(t.string)], color: V.mint },
    { tag: t.monospace,             color: V.mint },
    { tag: t.url,                   color: V.mint, textDecoration: "underline" },
    { tag: t.link,                  color: V.orange, fontWeight: "bold" },
    // Keywords, types, numbers → orange
    { tag: [t.keyword, t.modifier], color: V.orange },
    { tag: [t.typeName, t.className, t.namespace], color: V.orange },
    { tag: [t.number, t.bool, t.null], color: V.orange },
    { tag: [t.atom, t.self],        color: V.orange },
    { tag: [t.angleBracket, t.tagName], color: V.orange },
    { tag: t.attributeName,         color: V.mint },
    // Identifiers, functions → foreground (ivory)
    { tag: [t.variableName, t.function(t.variableName)], color: V.fg },
    { tag: [t.propertyName, t.function(t.propertyName)], color: V.fg },
    // Operators, punctuation → muted gray
    { tag: [t.operator, t.punctuation, t.separator], color: V.muted },
    // Comments → dark gray italic
    { tag: [t.comment, t.lineComment, t.blockComment, t.docComment],
      color: V.comment, fontStyle: "italic" },
    // Emphasis
    { tag: t.emphasis,   fontStyle: "italic", color: V.fg },
    { tag: t.strong,     fontWeight: "bold",  color: V.fg },
    { tag: t.strikethrough, textDecoration: "line-through" },
    { tag: t.invalid,    color: "#ff5c57", textDecoration: "underline dotted" },
  ]);

  const syntaxExt = isDark
    ? syntaxHighlighting(darkHighlightStyle, { fallback: true })
    : syntaxHighlighting(defaultHighlightStyle, { fallback: true });

  const readonlyComp = new Compartment();

  const editorBg = isDark ? V.bg : sidebarBg;
  const chromeTheme = EditorView.theme({
    "&":            { height: "100%", background: `${editorBg} !important` },
    ".cm-editor":   { background: `${editorBg} !important` },
    ".cm-scroller": {
      fontFamily: MONO, fontSize: "12px", lineHeight: "1.5",
      background: `${editorBg} !important`,
    },
    ".cm-content": {
      caretColor: isDark ? V.orange : accent, padding: "6px 0",
      // No background here — CodeMirror's .cm-selectionLayer renders
      // BEHIND .cm-content (z-index: -1), so painting an opaque bg on
      // .cm-content would hide the selection rectangle. The editor's
      // bg is already applied via &, .cm-editor, and .cm-scroller.
      ...(isDark ? { color: V.fg } : {}),
    },
    // Gutter — same bg as editor, no border, seamless
    ".cm-gutters": {
      background:  `${editorBg} !important`,
      borderRight: "none !important",
      color:       isDark ? "#3a3a3a" : "rgba(0,0,0,0.22)",
    },
    ".cm-lineNumbers .cm-gutterElement": {
      minWidth: "3em", paddingRight: "14px", textAlign: "right",
      fontSize: "11.5px",
    },
    ".cm-foldGutter": { width: "10px" },
    // Active line
    ".cm-activeLine":       { backgroundColor: isDark ? "rgba(255,199,153,0.04) !important" : "rgba(0,0,0,0.03) !important" },
    ".cm-activeLineGutter": {
      backgroundColor: isDark ? "rgba(255,199,153,0.04) !important" : "rgba(0,0,0,0.03) !important",
      color: isDark ? "#555" : "rgba(0,0,0,0.5)",
    },
    // Selection — CM6 paints two rules: idle and focused. Both need
    // an !important override or the library's default rule wins.
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, ::selection": {
      background: isDark ? "rgba(255,199,153,0.30) !important" : "rgba(0,0,0,0.18) !important",
    },
    ".cm-selectionBackground": {
      background: isDark ? "rgba(255,199,153,0.22) !important" : "rgba(0,0,0,0.12) !important",
    },
    // Cursor
    ".cm-cursor": { borderLeftColor: isDark ? V.orange : accent },
    // Bracket matching
    ".cm-matchingBracket": {
      backgroundColor: isDark ? "rgba(255,199,153,0.12)" : `${accent}30`,
      outline: isDark ? "1px solid rgba(255,199,153,0.35)" : `1px solid ${accent}60`,
    },
    // Search panel container
    ".cm-panels": {
      background: `${editorBg} !important`,
      borderTop: `1px solid ${isDark ? "rgba(255,255,255,0.07)" : "rgba(0,0,0,0.10)"}`,
      color: isDark ? "#c8c8c8" : "#333",
    },
    ".cm-panel": {
      background: `${editorBg} !important`,
      padding: "7px 10px",
      display: "flex",
      flexWrap: "wrap",
      gap: "5px",
      alignItems: "center",
    },
    ".cm-panel.cm-search": {
      padding: "7px 10px",
      gap: "5px",
      flexWrap: "wrap",
    },
    // Find / Replace inputs
    ".cm-textfield": {
      background: isDark ? "rgba(255,255,255,0.05)" : "rgba(0,0,0,0.06)",
      border: `1px solid ${isDark ? "rgba(255,255,255,0.10)" : "rgba(0,0,0,0.18)"}`,
      borderRadius: "4px",
      padding: "3px 8px",
      color: isDark ? V.fg : "#111",
      fontSize: "12px",
      fontFamily: MONO,
      outline: "none",
      height: "24px",
      boxSizing: "border-box",
      minWidth: "140px",
    },
    ".cm-textfield:focus": {
      borderColor: isDark ? V.orange : accent,
      boxShadow: isDark ? `0 0 0 2px rgba(255,199,153,0.15)` : `0 0 0 2px ${accent}22`,
    },
    // Buttons (next / previous / all / replace / replace all)
    ".cm-button": {
      background: isDark ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.06)",
      border: `1px solid ${isDark ? "rgba(255,255,255,0.09)" : "rgba(0,0,0,0.16)"}`,
      borderRadius: "4px",
      padding: "0 10px",
      height: "24px",
      color: isDark ? "#888" : "#444",
      fontSize: "11.5px",
      fontFamily: SANS,
      cursor: "pointer",
      lineHeight: "24px",
      whiteSpace: "nowrap",
    },
    ".cm-button:hover": {
      background: isDark ? "rgba(255,199,153,0.10)" : "rgba(0,0,0,0.12)",
      color: isDark ? V.orange : "#111",
      borderColor: isDark ? "rgba(255,199,153,0.30)" : "rgba(0,0,0,0.20)",
    },
    ".cm-button:active": {
      background: `${accent}22`,
      borderColor: `${accent}55`,
      color: accent,
    },
    // Labels — match case / regexp / by word
    ".cm-panel label": {
      fontSize: "11px",
      color: isDark ? "#888" : "#666",
      display: "inline-flex",
      alignItems: "center",
      gap: "3px",
      cursor: "pointer",
      whiteSpace: "nowrap",
    },
    ".cm-panel label:hover": { color: isDark ? "#c0c0c0" : "#222" },
    // Close button
    "button[name=close]": {
      background: "transparent",
      border: "none",
      color: isDark ? "#666" : "#999",
      cursor: "pointer",
      fontSize: "14px",
      padding: "0 2px",
      lineHeight: "1",
      marginLeft: "auto",
    },
    "button[name=close]:hover": { color: "#e06c75" },
  }, { dark: isDark });

  const extensions: Extension[] = [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightActiveLine(),
    drawSelection(),
    dropCursor(),
    rectangularSelection(),
    crosshairCursor(),
    history(),
    indentOnInput(),
    bracketMatching(),
    foldGutter(),
    keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
    readonlyComp.of(EditorState.readOnly.of(true)),
    chromeTheme,
    syntaxExt,
    search({
      createPanel: (v) => {
        const bg = isDark ? V.bg : sidebarBg;
        const fg = isDark ? V.fg : "#111";
        const dim = isDark ? "#4a4a4a" : "#aaa";
        const ora = isDark ? V.orange : accent;

        const s = (el: HTMLElement, props: Record<string, string>) =>
          Object.assign(el.style, props);

        const wrap = document.createElement("div");
        s(wrap, {
          display: "flex", alignItems: "center", gap: "5px",
          padding: "5px 10px", background: bg,
          borderBottom: `1px solid ${isDark ? "rgba(255,255,255,0.07)" : "rgba(0,0,0,0.08)"}`,
          boxSizing: "border-box",
        });

        const inp = document.createElement("input");
        inp.placeholder = "Find in file...";
        s(inp, {
          flex: "1", minWidth: "0",
          background: isDark ? "rgba(255,255,255,0.05)" : "rgba(0,0,0,0.05)",
          border: `1px solid ${isDark ? "rgba(255,255,255,0.09)" : "rgba(0,0,0,0.14)"}`,
          borderRadius: "4px", padding: "2px 8px",
          color: fg, fontSize: "12px", fontFamily: MONO,
          outline: "none", height: "24px", boxSizing: "border-box",
        });
        inp.addEventListener("focus", () => {
          inp.style.borderColor = ora;
          inp.style.boxShadow = `0 0 0 2px ${isDark ? "rgba(255,199,153,0.15)" : `${accent}22`}`;
        });
        inp.addEventListener("blur", () => {
          inp.style.borderColor = isDark ? "rgba(255,255,255,0.09)" : "rgba(0,0,0,0.14)";
          inp.style.boxShadow = "none";
        });
        inp.addEventListener("input", () =>
          v.dispatch({ effects: setSearchQuery.of(new SearchQuery({ search: inp.value })) })
        );
        inp.addEventListener("keydown", (e) => {
          if (e.key === "Enter") { e.preventDefault(); if (e.shiftKey) { findPrevious(v); } else { findNext(v); } }
          else if (e.key === "Escape") closeSearchPanel(v);
        });

        const mkBtn = (icon: string, title: string, action: () => void) => {
          const b = document.createElement("button");
          b.textContent = icon; b.title = title;
          s(b, {
            flexShrink: "0", width: "22px", height: "22px",
            display: "flex", alignItems: "center", justifyContent: "center",
            background: "transparent", border: "none",
            borderRadius: "3px", color: dim,
            fontSize: "13px", cursor: "pointer", padding: "0", lineHeight: "1",
          });
          b.addEventListener("mouseenter", () => { b.style.background = isDark ? "rgba(255,199,153,0.10)" : "rgba(0,0,0,0.08)"; b.style.color = isDark ? ora : "#333"; });
          b.addEventListener("mouseleave", () => { b.style.background = "transparent"; b.style.color = dim; });
          b.addEventListener("click", action);
          return b;
        };

        wrap.append(
          inp,
          mkBtn("↑", "Previous match (Shift+Enter)", () => findPrevious(v)),
          mkBtn("↓", "Next match (Enter)", () => findNext(v)),
          mkBtn("×", "Close (Esc)", () => closeSearchPanel(v)),
        );
        return { dom: wrap, top: true, mount: () => inp.focus() };
      },
    }),
    keymap.of(searchKeymap),
    EditorView.updateListener.of(onUpdate),
    ...(langExt ? [langExt as Extension] : []),
  ];

  return { extensions, EditorView, EditorState, readonlyComp };
}
