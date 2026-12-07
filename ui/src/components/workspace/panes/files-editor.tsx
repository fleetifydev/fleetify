/**
 * The Files pane's editor: the open file in CodeMirror, editable as in an
 * IDE, with word wrap, tab size and auto save from the pane's settings. It
 * follows the file on disk while there are no unsaved edits (an agent writing
 * it shows at once), never saves over a change made there since it read the
 * file (it asks first), keeps unsaved edits for when the file opens again,
 * jumps to a line on request, and a "+" by the hovered line puts a reference
 * to it (or to the selected lines) in the composer.
 */
import { useEffect, useRef, useState, useImperativeHandle, forwardRef } from "react";
import type { EditorView as View } from "@codemirror/view";
import type { Compartment, Extension } from "@codemirror/state";
import { Plus } from "lucide-react";
import { useThemeStore } from "@/stores/theme-store";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { useFilesSettings } from "@/lib/files-settings";
import { MONO } from "@/components/workspace/typography";
import { apiFile, apiSave } from "./fs-api";

export interface FilesEditorApi {
  save: () => void;
  find: () => void;
  text: () => string;
}

async function language(ext: string) {
  const js = () => import("@codemirror/lang-javascript");
  const map: Record<string, () => Promise<unknown>> = {
    js: () => js().then(m => m.javascript()), mjs: () => js().then(m => m.javascript()), cjs: () => js().then(m => m.javascript()),
    jsx: () => js().then(m => m.javascript({ jsx: true })),
    ts: () => js().then(m => m.javascript({ typescript: true })), mts: () => js().then(m => m.javascript({ typescript: true })),
    tsx: () => js().then(m => m.javascript({ jsx: true, typescript: true })),
    json: () => import("@codemirror/lang-json").then(m => m.json()), jsonc: () => import("@codemirror/lang-json").then(m => m.json()),
    md: () => import("@codemirror/lang-markdown").then(m => m.markdown()), mdx: () => import("@codemirror/lang-markdown").then(m => m.markdown()),
    html: () => import("@codemirror/lang-html").then(m => m.html()), htm: () => import("@codemirror/lang-html").then(m => m.html()),
    css: () => import("@codemirror/lang-css").then(m => m.css()), scss: () => import("@codemirror/lang-css").then(m => m.css()),
    rs: () => import("@codemirror/lang-rust").then(m => m.rust()),
    py: () => import("@codemirror/lang-python").then(m => m.python()),
    c: () => import("@codemirror/lang-cpp").then(m => m.cpp()), h: () => import("@codemirror/lang-cpp").then(m => m.cpp()),
    cpp: () => import("@codemirror/lang-cpp").then(m => m.cpp()), hpp: () => import("@codemirror/lang-cpp").then(m => m.cpp()),
    java: () => import("@codemirror/lang-java").then(m => m.java()),
    sql: () => import("@codemirror/lang-sql").then(m => m.sql()),
    yml: () => import("@codemirror/lang-yaml").then(m => m.yaml()), yaml: () => import("@codemirror/lang-yaml").then(m => m.yaml()),
  };
  const fn = map[ext];
  return fn ? fn() : null;
}

/** The line break a file uses most. CodeMirror ends a line at any of them
 *  and joins lines with "\n" unless told otherwise, which turned a CRLF
 *  file's text into LF: it never matched the file again, and a save
 *  rewrote every line. */
function lineBreakOf(text: string): "\r\n" | "\n" {
  let crlf = 0, lf = 0;
  for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) {
    if (text.charCodeAt(i - 1) === 13) crlf++; else lf++;
  }
  return crlf > lf ? "\r\n" : "\n";
}

/** Whether a file indents with tabs: a Makefile must, another file does
 *  when more of its lines start with a tab than with spaces. */
function indentsWithTabs(name: string, text: string): boolean {
  if (/^(gnu)?makefile(\.(am|in))?$|\.mk$/i.test(name)) return true;
  let tabs = 0, spaces = 0;
  for (const line of text.split("\n", 2000)) {
    if (line.startsWith("\t")) tabs++;
    else if (line.startsWith("  ")) spaces++;
  }
  return tabs > spaces;
}

type SaveResult = "saved" | "failed" | "changed" | "deleted";

/** Writes `text` to the file only if the file still holds `base`, the text
 *  it was edited from: a save must not undo what an agent wrote meanwhile,
 *  nor bring back a file it removed. */
async function saveOver(path: string, base: string, text: string): Promise<SaveResult> {
  const now = await apiFile(path);
  if (typeof now.content !== "string") return /no such file|cannot find/i.test(now.error ?? "") ? "deleted" : "changed";
  if (now.content === text) return "saved";
  if (now.content !== base) return "changed";
  return (await apiSave(path, text)) ? "saved" : "failed";
}

/* Saves to a file, from any editor, run one after another in the order they
   were asked for: each sees what the one before wrote, and the last asked
   for is the last written (the backend writes each request as it comes). */
const saving = new Map<string, Promise<unknown>>();
function inTurn<T>(path: string, run: () => Promise<T>): Promise<T> {
  const next = (saving.get(path) ?? Promise.resolve()).then(run);
  const tail = next.catch(() => {});
  saving.set(path, tail);
  void tail.then(() => { if (saving.get(path) === tail) saving.delete(path); });
  return next;
}

/* What editors left unsaved when they closed (auto save off, or its last
   save refused or failed), by path: the text and the disk text it was made
   from. The file opens with it again, still unsaved. */
const unsaved = new Map<string, { text: string; disk: string }>();

/* The bar that says what the last save ran into, and what can be done. */
const ISSUE_BAR: React.CSSProperties = {
  position: "absolute", top: 8, left: 12, right: 12, zIndex: 4,
  display: "flex", alignItems: "center", gap: 6, padding: "6px 6px 6px 12px",
  borderRadius: 9, border: "1px solid var(--c-brd)", background: "var(--card)",
  boxShadow: "0 6px 20px rgba(0, 0, 0, .18)", color: "var(--c-high)", fontSize: 12.5,
};

/* Calm IDE colours, one set per appearance: keywords violet, control flow
   blue, strings green, numbers amber, comments grey. */
const DARK = { kw: "#c4a1ff", ctl: "#7fb4ff", str: "#b5d98a", num: "#f2b97a", fn: "#82b8ff", type: "#79d4c8", prop: "#e6e6e6", com: "#6b6f76", punc: "#9aa0a8", tag: "#ff9b8f" };
const LIGHT = { kw: "#7c3aed", ctl: "#1d63d8", str: "#2f7d32", num: "#b45309", fn: "#1f5fbf", type: "#0f766e", prop: "#24292f", com: "#8b949e", punc: "#57606a", tag: "#c2410c" };

/** The editor's parts that change in place, and the CodeMirror pieces they are made of. */
interface Cm {
  wrap: Compartment;
  tab: Compartment;
  eol: Compartment;
  look: Compartment;
  EditorView: typeof View;
  EditorState: typeof import("@codemirror/state").EditorState;
  indentUnit: typeof import("@codemirror/language").indentUnit;
  /** the line break the editor keeps: "\r\n" is kept only when asked for */
  eolOf: (nl: string) => Extension;
  /** the colours and chrome for a dark or light appearance */
  lookOf: (dark: boolean) => Extension;
}

export const FilesEditor = forwardRef<FilesEditorApi, {
  path: string;
  root?: string;
  /** a line to show in the file at `path`, with a nonce so the same line can be asked for twice */
  jump?: { path: string; line: number; n: number } | null;
  /** told once the line asked for is shown */
  onJumped?: (n: number) => void;
  onDirty: (dirty: boolean) => void;
  /** the text it shows, each time it reads the file (on opening, and from disk later) */
  onLoad?: (text: string) => void;
}>(function FilesEditor({ path, root, jump, onJumped, onDirty, onLoad }, ref) {
  const host = useRef<HTMLDivElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const view = useRef<View | null>(null);
  const comps = useRef<Cm | null>(null);
  /** the file's text as last read from disk or saved to it */
  const disk = useRef("");
  /** the file indents with tabs: Enter and Tab indent with one too */
  const tabs = useRef(false);
  const dirty = useRef(false);
  const remote = useRef(false);
  /** counts edits and saves: a disk read begun before the last of them is out of date */
  const edits = useRef(0);
  const saveTimer = useRef<number | null>(null);
  const [err, setErr] = useState("");
  const [loading, setLoading] = useState(true);
  const [hover, setHover] = useState<{ line: number; top: number; h: number } | null>(null);
  /** what the last save ran into: the file changed (or went) on disk under unsaved
   *  edits, and nothing is saved until the user picks a side; or the write failed */
  const [issue, setIssue] = useState<"changed" | "deleted" | "failed" | null>(null);
  const issueRef = useRef(issue);
  const isDark = useThemeStore(s => s.theme) === "dark";
  const { wrap, tab, autosave } = useFilesSettings();
  const autosaveRef = useRef(autosave);
  autosaveRef.current = autosave;
  /** the nonce of the jump shown last: a rebuild doesn't show it again */
  const jumped = useRef(0);
  const onJumpedRef = useRef(onJumped);
  onJumpedRef.current = onJumped;
  const onLoadRef = useRef(onLoad);
  onLoadRef.current = onLoad;
  const sid = usePaneSessionId();
  const name = path.split(/[\\/]/).pop() ?? "";
  const ext = name.split(".").pop()?.toLowerCase() ?? "";

  const setDirty = (d: boolean) => { if (dirty.current !== d) { dirty.current = d; onDirty(d); } };
  const showIssue = (i: typeof issue) => { issueRef.current = i; setIssue(i); };
  /** a change on disk waits for the user's pick (a failed write is simply tried again) */
  const waiting = () => issueRef.current === "changed" || issueRef.current === "deleted";

  /** Saves the buffer (auto save, Mod-s), unless the file changed on disk since
   *  it was read or saved; `overwrite` writes it all the same. */
  const save = (overwrite = false) => {
    if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
    edits.current++;
    return inTurn(path, async () => {
      const v = view.current;
      if (!v || (waiting() && !overwrite)) return;
      // the text with the file's own line breaks (`doc.toString()` joins with "\n")
      const text = v.state.sliceDoc();
      const r: SaveResult = overwrite
        ? ((await apiSave(path, text)) ? "saved" : "failed")
        : await saveOver(path, disk.current, text);
      if (r === "saved") disk.current = text;
      if (view.current !== v) return;
      if (r === "saved") {
        showIssue(null);
        // edits typed while the save was on its way stay unsaved
        if (v.state.sliceDoc() === text) setDirty(false);
      } else showIssue(r);
    });
  };
  const saveRef = useRef(save);
  saveRef.current = save;

  /** Shows `content`, the file as just read from disk, in place of the buffer. */
  const fromDisk = (v: View, c: Cm, content: string) => {
    disk.current = content;
    remote.current = true;
    try {
      // an agent may have rewritten it with other line breaks
      const nl = lineBreakOf(content);
      if (nl !== v.state.lineBreak) v.dispatch({ effects: c.eol.reconfigure(c.eolOf(nl)) });
      const doc = v.state.toText(content);
      v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: doc }, selection: { anchor: Math.min(v.state.selection.main.head, doc.length) } });
    } finally {
      remote.current = false;
    }
    onLoadRef.current?.(content);
  };

  /** "Reload": the file as it is on disk now, in place of the unsaved edits. */
  const reload = async () => {
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    const r = await apiFile(path);
    if (view.current !== v) return;
    if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
    showIssue(null);
    setDirty(false);
    if (typeof r.content === "string") fromDisk(v, c, r.content);
    else setErr(r.error ?? "Failed");
  };

  useImperativeHandle(ref, () => ({
    save: () => { void saveRef.current(); },
    find: () => {
      const v = view.current;
      if (v) void import("@codemirror/search").then(m => m.openSearchPanel(v));
    },
    text: () => view.current?.state.sliceDoc() ?? "",
  }), []);

  // Build the editor for this file.
  useEffect(() => {
    let gone = false;
    setLoading(true); setErr(""); setHover(null);
    dirty.current = false; onDirty(false);
    (async () => {
      const [
        { EditorView, keymap, lineNumbers, highlightActiveLine, highlightActiveLineGutter, drawSelection, dropCursor, rectangularSelection, crosshairCursor, highlightSpecialChars },
        { EditorState, Compartment },
        { defaultKeymap, history, historyKeymap, indentWithTab },
        { syntaxHighlighting, HighlightStyle, bracketMatching, indentOnInput, foldGutter, foldKeymap, indentUnit },
        { search, searchKeymap, highlightSelectionMatches },
        { tags: t },
        lang,
        file,
      ] = await Promise.all([
        import("@codemirror/view"), import("@codemirror/state"), import("@codemirror/commands"),
        import("@codemirror/language"), import("@codemirror/search"),
        import("@lezer/highlight"), language(ext), apiFile(path),
      ]);
      if (gone || !host.current) return;
      const kept = unsaved.get(path);
      if (file.error && !kept) { setErr(file.error); setLoading(false); return; }
      unsaved.delete(path);
      // the colours change in place with the appearance (see below)
      const lookOf = (dark: boolean): Extension => {
        const c = dark ? DARK : LIGHT;
        const style = HighlightStyle.define([
          { tag: [t.keyword, t.definitionKeyword, t.modifier, t.operatorKeyword], color: c.kw },
          { tag: [t.controlKeyword, t.moduleKeyword], color: c.ctl },
          { tag: [t.string, t.special(t.string), t.regexp, t.character], color: c.str },
          { tag: [t.number, t.bool, t.null, t.atom], color: c.num },
          { tag: [t.function(t.variableName), t.function(t.propertyName), t.macroName], color: c.fn },
          { tag: [t.typeName, t.className, t.namespace, t.self], color: c.type },
          { tag: [t.propertyName, t.attributeName], color: c.prop },
          { tag: [t.variableName, t.labelName], color: "var(--c-high)" },
          { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: c.com },
          { tag: [t.operator, t.punctuation, t.separator, t.bracket], color: c.punc },
          { tag: [t.tagName, t.angleBracket], color: c.tag },
          { tag: [t.heading], color: c.fn, fontWeight: "600" },
          { tag: t.link, color: c.ctl, textDecoration: "underline" },
          { tag: t.url, color: c.str },
          { tag: t.emphasis, fontStyle: "italic" },
          { tag: t.strong, fontWeight: "600" },
          { tag: t.invalid, color: "#ff5f57" },
        ]);
        const sel = dark ? "rgba(122,170,255,.26)" : "rgba(29,99,216,.18)";
        const chrome = EditorView.theme({
          "&": { height: "100%", background: "transparent", color: "var(--c-high)" },
          "&.cm-focused": { outline: "none" },
          ".cm-scroller": { fontFamily: MONO, fontSize: "12.5px", lineHeight: "1.7", overflow: "auto" },
          ".cm-content": { padding: "10px 0 40vh", caretColor: "var(--c-high)" },
          ".cm-line": { padding: "0 16px 0 6px" },
          ".cm-gutters": { background: "transparent", border: "none", color: "var(--c-ghost)" },
          ".cm-lineNumbers .cm-gutterElement": { minWidth: "4ch", padding: "0 10px 0 18px", fontSize: "11.5px", textAlign: "right" },
          ".cm-foldGutter .cm-gutterElement": { width: "14px", color: "var(--c-dim)", opacity: "0", transition: "opacity .15s" },
          ".cm-gutters:hover .cm-foldGutter .cm-gutterElement": { opacity: "1" },
          ".cm-activeLine": { background: "rgba(var(--fg-rgb), .035)" },
          ".cm-activeLineGutter": { background: "transparent", color: "var(--c-med)" },
          ".cm-cursor": { borderLeft: "1.5px solid var(--c-high)" },
          "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { background: `${sel} !important` },
          ".cm-selectionMatch": { background: "rgba(var(--fg-rgb), .09)" },
          ".cm-matchingBracket": { background: "rgba(var(--fg-rgb), .1)", outline: "1px solid rgba(var(--fg-rgb), .22)", borderRadius: "2px" },
          ".cm-searchMatch": { background: "rgba(255, 200, 80, .22)", borderRadius: "2px" },
          ".cm-searchMatch-selected": { background: "rgba(255, 200, 80, .45)" },
          ".cm-panels": { background: "var(--card)", color: "var(--c-high)", border: "none" },
          ".cm-panels-top": { borderBottom: "1px solid var(--c-brd)" },
          ".cm-foldPlaceholder": { background: "rgba(var(--fg-rgb), .08)", border: "none", color: "var(--c-dim)", padding: "0 6px", borderRadius: "4px" },
          ".fx-flash": { background: dark ? "rgba(255, 214, 102, .14)" : "rgba(255, 196, 0, .18)", transition: "background 1s" },
        }, { dark });
        return [chrome, syntaxHighlighting(style)];
      };
      const lookC = new Compartment();
      const wrapC = new Compartment();
      const tabC = new Compartment();
      const eolC = new Compartment();
      const eolOf = (nl: string): Extension => nl === "\r\n"
        // then only "\r\n" ends a line: what is pasted or dropped gets it too
        ? [EditorState.lineSeparator.of(nl), EditorView.clipboardInputFilter.of(t => t.replace(/\r\n?|\n/g, nl))]
        : [];
      const s = useFilesSettings.getState();
      const content = kept?.text ?? file.content ?? "";
      disk.current = kept ? kept.disk : file.content ?? "";
      tabs.current = indentsWithTabs(name, content);
      const state = EditorState.create({
        doc: content,
        extensions: [
          eolC.of(eolOf(lineBreakOf(content))),
          lineNumbers(), foldGutter({ openText: "⌄", closedText: "›" }), highlightActiveLineGutter(), highlightActiveLine(), highlightSpecialChars(),
          drawSelection(), dropCursor(), rectangularSelection(), crosshairCursor(), history(), indentOnInput(), bracketMatching(),
          highlightSelectionMatches(), search({ top: true }),
          keymap.of([
            { key: "Mod-s", preventDefault: true, run: () => { void saveRef.current(); return true; } },
            ...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, indentWithTab,
          ]),
          wrapC.of(s.wrap ? EditorView.lineWrapping : []),
          tabC.of([EditorState.tabSize.of(s.tab), indentUnit.of(tabs.current ? "\t" : " ".repeat(s.tab))]),
          lookC.of(lookOf(useThemeStore.getState().theme === "dark")),
          EditorView.updateListener.of(u => {
            if (!u.docChanged || remote.current) return;
            edits.current++;
            setDirty(true);
            if (autosaveRef.current) {
              if (saveTimer.current) window.clearTimeout(saveTimer.current);
              saveTimer.current = window.setTimeout(() => { void saveRef.current(); }, 700);
            }
          }),
          ...(lang ? [lang as import("@codemirror/state").Extension] : []),
        ],
      });
      try { view.current?.destroy(); } catch { /* gone */ }
      host.current.innerHTML = "";
      const v = new EditorView({ state, parent: host.current });
      view.current = v;
      comps.current = { wrap: wrapC, tab: tabC, eol: eolC, look: lookC, EditorView, EditorState, indentUnit, eolOf, lookOf };
      v.scrollDOM.addEventListener("scroll", () => setHover(null), { passive: true });
      setLoading(false);
      onLoadRef.current?.(content);
      if (kept) {
        // what was left unsaved here is back, still unsaved, and auto save tries it again
        setDirty(true);
        if (autosaveRef.current) void saveRef.current();
      }
    })().catch(e => { if (!gone) { setErr(String(e)); setLoading(false); } });
    return () => {
      gone = true;
      if (saveTimer.current) window.clearTimeout(saveTimer.current);
      saveTimer.current = null;
      const v = view.current;
      if (v && dirty.current) {
        // unsaved edits outlive the editor: the file opens with them again,
        // and auto save still writes them, over the text they were made from only
        const kept = { text: v.state.sliceDoc(), disk: disk.current };
        unsaved.set(path, kept);
        if (autosaveRef.current && !waiting()) {
          void inTurn(path, async () => {
            kept.disk = disk.current;
            if (await saveOver(path, kept.disk, kept.text) === "saved" && unsaved.get(path) === kept) unsaved.delete(path);
          });
        }
      }
      try { v?.destroy(); } catch { /* gone */ }
      view.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  // The appearance changes in place: building the editor anew dropped
  // unsaved edits, the undo history, the cursor and the scroll.
  useEffect(() => {
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    v.dispatch({ effects: c.look.reconfigure(c.lookOf(isDark)) });
  }, [isDark, loading]);

  // Settings change live.
  useEffect(() => {
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    v.dispatch({ effects: [
      c.wrap.reconfigure(wrap ? c.EditorView.lineWrapping : []),
      c.tab.reconfigure([c.EditorState.tabSize.of(tab), c.indentUnit.of(tabs.current ? "\t" : " ".repeat(tab))]),
    ] });
  }, [wrap, tab, loading]);

  // Turning auto save on writes what is waiting; turning it off drops the save
  // about to run, and the edits wait for Mod-s.
  useEffect(() => {
    if (autosave) { if (dirty.current) void saveRef.current(); }
    else if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
  }, [autosave]);

  // Follow the file on disk while nothing here is unsaved.
  useEffect(() => {
    const id = window.setInterval(async () => {
      const v = view.current;
      if (!v || dirty.current) return;
      const at = edits.current;
      const r = await apiFile(path);
      const now = view.current, c = comps.current;
      // an edit or a save since the read began: what it read may be older than the buffer
      if (!now || now !== v || !c || dirty.current || edits.current !== at || r.error || typeof r.content !== "string") return;
      // against what was read, not the buffer: CodeMirror may have changed a stray line break
      if (r.content === disk.current) return;
      fromDisk(now, c, r.content);
    }, 2500);
    return () => window.clearInterval(id);
  }, [path]);

  // Jump to a line: once, and only in the file it was asked for.
  useEffect(() => {
    if (!jump || loading || jump.path !== path || jumped.current === jump.n) return;
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    jumped.current = jump.n;
    const n = Math.max(1, Math.min(jump.line, v.state.doc.lines));
    const line = v.state.doc.line(n);
    v.dispatch({ selection: { anchor: line.from }, effects: c.EditorView.scrollIntoView(line.from, { y: "center" }) });
    v.focus();
    onJumpedRef.current?.(jump.n);
    requestAnimationFrame(() => {
      const dom = v.domAtPos(line.from).node;
      const el = (dom instanceof HTMLElement ? dom : dom.parentElement)?.closest(".cm-line");
      if (el) { el.classList.add("fx-flash"); window.setTimeout(() => el.classList.remove("fx-flash"), 1200); }
    });
  }, [jump, loading, path]);

  const onMove = (e: React.MouseEvent) => {
    const v = view.current, box = wrapRef.current;
    if (!v || !box) return;
    const gutter = v.dom.querySelector(".cm-gutters")?.getBoundingClientRect();
    if (!gutter || e.clientX > gutter.right + 40) { if (hover) setHover(null); return; }
    const block = v.lineBlockAtHeight(e.clientY - v.documentTop);
    const top = block.top + v.documentTop - box.getBoundingClientRect().top;
    const line = v.state.doc.lineAt(block.from).number;
    if (!hover || hover.line !== line || hover.top !== top) setHover({ line, top, h: Math.min(block.height, 22) });
  };

  const addRef = () => {
    const v = view.current;
    if (!v || !hover) return;
    const r = v.state.selection.main;
    let a = hover.line, b = hover.line;
    if (!r.empty) {
      const s = v.state.doc.lineAt(r.from).number, t = v.state.doc.lineAt(r.to).number;
      if (hover.line >= s && hover.line <= t) { a = s; b = t; }
    }
    // compared with "/" between the parts: on Windows the paths come with "\"
    const top = root?.replace(/\\/g, "/").replace(/\/+$/, ""), p = path.replace(/\\/g, "/");
    const rel = top && p.startsWith(top + "/") ? p.slice(top.length + 1) : path;
    const text = `\`${rel}:${a === b ? a : `${a}-${b}`}\` `;
    window.dispatchEvent(new CustomEvent("fleet:focus-input", { detail: { text, sessionId: sid ?? null } }));
  };

  if (err) {
    return (
      <div className="fx-empty">
        <div className="fx-empty__title">Can’t show this file</div>
        <div className="fx-empty__text">{/binary|utf|invalid/i.test(err) ? "It isn’t a text file." : err}</div>
      </div>
    );
  }
  return (
    <div ref={wrapRef} className="fx-code" onMouseMove={onMove} onMouseLeave={() => setHover(null)}>
      {loading && <div className="fx-code__loading" />}
      {issue && (
        <div role="alert" style={ISSUE_BAR}>
          <span style={{ flex: 1, minWidth: 0 }}>
            {issue === "failed" ? "Your edits couldn’t be saved." : `The file ${issue === "deleted" ? "was deleted" : "changed"} on disk. Your edits aren’t saved.`}
          </span>
          {issue === "failed" ? (
            <button type="button" className="sd-btn" title="Save again" onClick={() => void save()}>Retry</button>
          ) : (
            <>
              <button type="button" className="sd-btn" title="Show the file as it is on disk, without your edits" onClick={() => void reload()}>Reload</button>
              <button type="button" className="sd-btn" title="Save your version over it" onClick={() => void save(true)}>Overwrite</button>
            </>
          )}
        </div>
      )}
      <div ref={host} className="fx-code__host" />
      {hover && !loading && (
        <button type="button" className="fx-addref" style={{ top: hover.top + (hover.h - 18) / 2 }}
          title="Add to chat" aria-label={`Add line ${hover.line} to chat`} onMouseDown={e => e.preventDefault()} onClick={addRef}>
          <Plus size={12} strokeWidth={2.5} />
        </button>
      )}
    </div>
  );
});
