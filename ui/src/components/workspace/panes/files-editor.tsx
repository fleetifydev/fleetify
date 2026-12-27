/**
 * The Files pane's editor: the open file in CodeMirror, editable as in an
 * IDE, with word wrap, tab size and auto save from the pane's settings. It
 * follows the file on disk while there are no unsaved edits (an agent writing
 * it shows at once), jumps to a line on request, and a "+" by the hovered
 * line puts a reference to it (or to the selected lines) in the composer.
 * A save never replaces a file that changed on disk since it was loaded or
 * last saved: the edit stays unsaved and a note offers reload or overwrite.
 *
 * A server session's file (`session`) is read and saved on its server. While
 * that connection is down (`connected` false) the editor keeps its edits and
 * sends nothing, and [`ServerFileBanner`] above it says why.
 */
import { useEffect, useRef, useState, useImperativeHandle, forwardRef } from "react";
import type { EditorView as View } from "@codemirror/view";
import type { Compartment } from "@codemirror/state";
import { Plus } from "lucide-react";
import { useThemeStore } from "@/stores/theme-store";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { useFilesSettings } from "@/lib/files-settings";
import { MONO, SANS } from "@/components/workspace/typography";
import type { RunServer } from "@/components/workspace/use-run-server";
import { paneGateCopy, retryNote } from "@/components/remote/status";
import { connectServer, type ConnState } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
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

/* Calm IDE colours, one set per appearance: keywords violet, control flow
   blue, strings green, numbers amber, comments grey. */
const DARK = { kw: "#c4a1ff", ctl: "#7fb4ff", str: "#b5d98a", num: "#f2b97a", fn: "#82b8ff", type: "#79d4c8", prop: "#e6e6e6", com: "#6b6f76", punc: "#9aa0a8", tag: "#ff9b8f" };
const LIGHT = { kw: "#7c3aed", ctl: "#1d63d8", str: "#2f7d32", num: "#b45309", fn: "#1f5fbf", type: "#0f766e", prop: "#24292f", com: "#8b949e", punc: "#57606a", tag: "#c2410c" };

/* The file's line break, so a save writes back the endings it read: CRLF
   only when every line has it, else "\n". The buffer splits lines on any
   break (what is pasted or dropped included), and a save joins them with it. */
function lineBreakOf(text: string): string {
  const lf = text.split("\n").length - 1;
  return lf > 0 && text.split("\r\n").length - 1 === lf ? "\r\n" : "\n";
}

/* Unsaved edits of a file that was closed (or whose write failed as it
   closed), with the disk text they started from: reopening it brings them back. */
const drafts = new Map<string, { text: string; base: string | null }>();

/* The saves a closed editor still had on their way, by file: the file opens
   again once they are done, since one landing moves its draft's base on. */
const closing = new Map<string, Promise<void>>();

type Note = "conflict" | "unreadable" | "failed" | "restored";

export const FilesEditor = forwardRef<FilesEditorApi, {
  path: string;
  root?: string;
  /** a line to show, with a nonce so the same line can be asked for twice */
  jump?: { line: number; n: number } | null;
  onDirty: (dirty: boolean) => void;
  /** the text as it loads and as it changes (typed or from disk) */
  onText?: (text: string) => void;
  /** a server session's id: the file is read and saved on its server */
  session?: string;
  /** false while that server's connection is down: nothing is read or saved */
  connected?: boolean;
}>(function FilesEditor({ path, root, jump, onDirty, onText, session, connected = true }, ref) {
  const host = useRef<HTMLDivElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const view = useRef<View | null>(null);
  const comps = useRef<{
    wrap: Compartment; tab: Compartment; theme: Compartment;
    themeOf: (dark: boolean) => import("@codemirror/state").Extension;
    EditorView: typeof View; EditorState: typeof import("@codemirror/state").EditorState; indentUnit: typeof import("@codemirror/language").indentUnit;
  } | null>(null);
  const dirty = useRef(false);
  const remote = useRef(false);
  const saveTimer = useRef<number | null>(null);
  /** the disk text the buffer was loaded from, last saved as, or last followed */
  const base = useRef<string | null>(null);
  /** counts edits and saves, so a disk read that started before one is dropped */
  const edits = useRef(0);
  /** saves run one at a time */
  const chain = useRef<Promise<void>>(Promise.resolve());
  const [note, setNote] = useState<Note | null>(null);
  const [err, setErr] = useState("");
  const [loading, setLoading] = useState(true);
  const [reloadKey, setReloadKey] = useState(0);
  const connectedRef = useRef(connected);
  useEffect(() => { connectedRef.current = connected; });
  const [hover, setHover] = useState<{ line: number; top: number; h: number } | null>(null);
  const isDark = useThemeStore(s => s.theme) === "dark";
  const { wrap, tab, autosave } = useFilesSettings();
  const autosaveRef = useRef(autosave);
  autosaveRef.current = autosave;
  const onTextRef = useRef(onText);
  onTextRef.current = onText;
  const sid = usePaneSessionId();
  const ext = (path.split(/[\\/]/).pop() ?? "").split(".").pop()?.toLowerCase() ?? "";
  // the same path on another server, or here, is another file
  const fileKey = `${session ?? ""}\0${path}`;

  const setDirty = (d: boolean) => { if (dirty.current !== d) { dirty.current = d; onDirty(d); } };

  /** the file's line break, which a save joins the buffer's lines with */
  const br = useRef("\n");
  const textOf = (st: View["state"]) => st.doc.sliceString(0, undefined, br.current);

  // Put disk text in the buffer as is, with its own line break, without marking it edited.
  const replaceDoc = (v: View, text: string) => {
    br.current = lineBreakOf(text);
    const doc = v.state.toText(text);
    remote.current = true;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: doc }, selection: { anchor: Math.min(v.state.selection.main.head, doc.length) } });
    remote.current = false;
  };

  // Write the buffer, unless the file changed on disk since it was loaded or
  // last saved: then it stays unsaved and the note offers reload or overwrite.
  const write = async (force: boolean) => {
    const v = view.current;
    // a server file whose connection is down keeps its edits, unsent
    if (!v || !connectedRef.current) return;
    edits.current++;
    const text = textOf(v.state);
    // the disk text this edit started from, as it stands when the save is
    // sent: a Reload meanwhile doesn't make the disk it reads one to write over
    const was = base.current;
    // the draft this buffer was restored from goes with the save; one kept as
    // the editor closed while the save was on its way holds newer edits
    // (unless it holds just this text), so it stays, and now starts from this text
    const had = drafts.get(fileKey);
    const saved = () => {
      base.current = text; setNote(null);
      const d = drafts.get(fileKey);
      if (d === had || d?.text === text) drafts.delete(fileKey);
      else if (d) d.base = text;
      // edits typed while the save was on its way stay unsaved
      if ((view.current ? textOf(view.current.state) : null) === text) setDirty(false);
    };
    if (!force) {
      const disk = await apiFile(path, session);
      // gone, moved or past the read cap: Overwrite writes it anyway
      if (typeof disk.content !== "string") { setNote("unreadable"); return; }
      if (disk.content !== was) {
        if (disk.content !== text) { setNote("conflict"); return; }
        // the disk already holds this text
        saved();
        return;
      }
    }
    if (await apiSave(path, text, session)) saved();
    else setNote("failed");
  };
  const save = (force = false) => {
    if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
    const run = chain.current.then(() => write(force));
    chain.current = run.catch(() => {});
    return run;
  };
  const saveRef = useRef(save);
  saveRef.current = save;

  // Drop the edits here for what is on disk now, once the saves already on
  // their way are done (one waiting to go is dropped with the edits). What
  // is typed while it reads is newer than the click, so that stays instead.
  const reload = () => {
    const v = view.current;
    if (!v) return;
    if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
    const doc = v.state.doc;
    const run = chain.current.then(async () => {
      const r = await apiFile(path, session);
      if (view.current !== v || v.state.doc !== doc) return;
      if (typeof r.content !== "string") { setNote("failed"); return; }
      edits.current++;
      replaceDoc(v, r.content);
      base.current = r.content; drafts.delete(fileKey);
      setDirty(false); setNote(null);
    });
    chain.current = run.catch(() => {});
  };

  useImperativeHandle(ref, () => ({
    save: () => { void saveRef.current(); },
    find: () => {
      const v = view.current;
      if (v) void import("@codemirror/search").then(m => m.openSearchPanel(v));
    },
    text: () => (view.current ? textOf(view.current.state) : ""),
  }), []);

  // Build the editor for this file.
  useEffect(() => {
    let gone = false;
    setLoading(true); setErr(""); setHover(null); setNote(null);
    dirty.current = false; onDirty(false);
    (async () => {
      // saves the editor this file last closed in still had on their way land first
      await closing.get(fileKey);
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
        import("@lezer/highlight"), language(ext), apiFile(path, session),
      ]);
      if (gone || !host.current) return;
      if (file.error) { setErr(file.error); setLoading(false); return; }
      const themeOf = (dark: boolean) => {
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
      const wrapC = new Compartment();
      const tabC = new Compartment();
      const themeC = new Compartment();
      const s = useFilesSettings.getState();
      // edits left unsaved when this file last closed come back
      const draft = drafts.get(fileKey);
      const disk = file.content ?? "";
      const doc = draft ? draft.text : disk;
      base.current = draft ? draft.base : disk;
      br.current = lineBreakOf(doc);
      const state = EditorState.create({
        doc,
        extensions: [
          lineNumbers(), foldGutter({ openText: "⌄", closedText: "›" }), highlightActiveLineGutter(), highlightActiveLine(), highlightSpecialChars(),
          drawSelection(), dropCursor(), rectangularSelection(), crosshairCursor(), history(), indentOnInput(), bracketMatching(),
          highlightSelectionMatches(), search({ top: true }),
          keymap.of([
            { key: "Mod-s", preventDefault: true, run: () => { void saveRef.current(); return true; } },
            ...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, indentWithTab,
          ]),
          wrapC.of(s.wrap ? EditorView.lineWrapping : []),
          tabC.of([EditorState.tabSize.of(s.tab), indentUnit.of(" ".repeat(s.tab))]),
          themeC.of(themeOf(isDark)),
          EditorView.updateListener.of(u => {
            if (!u.docChanged) return;
            onTextRef.current?.(textOf(u.state));
            if (remote.current) return;
            edits.current++;
            setDirty(true);
            if (autosaveRef.current) {
              if (saveTimer.current) window.clearTimeout(saveTimer.current);
              saveTimer.current = window.setTimeout(() => {
                saveTimer.current = null;
                if (autosaveRef.current) void saveRef.current();
              }, 700);
            }
          }),
          ...(lang ? [lang as import("@codemirror/state").Extension] : []),
        ],
      });
      try { view.current?.destroy(); } catch { /* gone */ }
      host.current.innerHTML = "";
      const v = new EditorView({ state, parent: host.current });
      view.current = v;
      comps.current = { wrap: wrapC, tab: tabC, theme: themeC, themeOf, EditorView, EditorState, indentUnit };
      v.scrollDOM.addEventListener("scroll", () => setHover(null), { passive: true });
      if (draft) { setDirty(true); setNote("restored"); }
      onTextRef.current?.(textOf(v.state));
      setLoading(false);
    })().catch(e => { if (!gone) { setErr(String(e)); setLoading(false); } });
    return () => {
      gone = true;
      if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
      // unsaved edits are kept for when the file opens again; with auto save
      // on they are written now too, unless the file changed on disk meanwhile.
      // That is checked when the write's turn comes: a save still on its way
      // moves the draft's base on as it lands, and a draft dropped or replaced
      // by then isn't written.
      const v = view.current;
      if (v && dirty.current) {
        const draft = { text: textOf(v.state), base: base.current };
        drafts.set(fileKey, draft);
        if (autosaveRef.current && connectedRef.current) {
          chain.current = chain.current.then(async () => {
            const disk = await apiFile(path, session);
            if (drafts.get(fileKey) !== draft || typeof disk.content !== "string" || disk.content !== draft.base) return;
            if (await apiSave(path, draft.text, session) && drafts.get(fileKey) === draft) drafts.delete(fileKey);
          }).catch(() => {});
        }
      }
      // with the saves of the editor this file closed in before, which one
      // closed while it was still loading hasn't waited for yet
      const prior = closing.get(fileKey);
      const last = prior ? Promise.all([prior, chain.current]).then(() => {}) : chain.current;
      closing.set(fileKey, last);
      void last.then(() => { if (closing.get(fileKey) === last) closing.delete(fileKey); });
      try { view.current?.destroy(); } catch { /* gone */ }
      view.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, session, reloadKey]);

  // The theme changes on the open editor, keeping what is typed in it.
  useEffect(() => {
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    v.dispatch({ effects: c.theme.reconfigure(c.themeOf(isDark)) });
  }, [isDark, loading]);

  // Back from a drop: a file that couldn't be read is read again, and auto
  // save writes what waited. A file that did load is left as it is, edits
  // and all.
  const wasConnected = useRef(connected);
  useEffect(() => {
    const back = connected && !wasConnected.current;
    wasConnected.current = connected;
    if (!back) return;
    if (err) setReloadKey(k => k + 1);
    else if (autosaveRef.current && dirty.current) void saveRef.current();
  }, [connected, err]);

  // Settings change live.
  useEffect(() => {
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    v.dispatch({ effects: [
      c.wrap.reconfigure(wrap ? c.EditorView.lineWrapping : []),
      c.tab.reconfigure([c.EditorState.tabSize.of(tab), c.indentUnit.of(" ".repeat(tab))]),
    ] });
  }, [wrap, tab, loading]);

  // Turning auto save on writes what is waiting; turning it off drops a write
  // still waiting to go, and the edit stays unsaved.
  useEffect(() => {
    if (!autosave) {
      if (saveTimer.current) { window.clearTimeout(saveTimer.current); saveTimer.current = null; }
      return;
    }
    if (dirty.current) void saveRef.current();
  }, [autosave]);

  // Follow the file on disk while nothing here is unsaved. On a server each
  // read costs ssh round trips, so it looks every 10 s there, and not at
  // all while the connection is down.
  useEffect(() => {
    const id = window.setInterval(async () => {
      const v = view.current;
      if (!v || dirty.current || !connectedRef.current) return;
      const n = edits.current;
      const r = await apiFile(path, session);
      const now = view.current;
      // an edit or save since the read began makes what it read stale
      if (!now || now !== v || dirty.current || n !== edits.current || r.error || typeof r.content !== "string") return;
      base.current = r.content;
      br.current = lineBreakOf(r.content);
      // the same lines (a file of mixed breaks reads back as one break)
      if (r.content === textOf(now.state) || now.state.toText(r.content).eq(now.state.doc)) return;
      replaceDoc(now, r.content);
    }, session ? 10_000 : 2500);
    return () => window.clearInterval(id);
  }, [path, session]);

  // Jump to a line.
  useEffect(() => {
    if (!jump || loading) return;
    const v = view.current, c = comps.current;
    if (!v || !c) return;
    const n = Math.max(1, Math.min(jump.line, v.state.doc.lines));
    const line = v.state.doc.line(n);
    v.dispatch({ selection: { anchor: line.from }, effects: c.EditorView.scrollIntoView(line.from, { y: "center" }) });
    v.focus();
    requestAnimationFrame(() => {
      const dom = v.domAtPos(line.from).node;
      const el = (dom instanceof HTMLElement ? dom : dom.parentElement)?.closest(".cm-line");
      if (el) { el.classList.add("fx-flash"); window.setTimeout(() => el.classList.remove("fx-flash"), 1200); }
    });
  }, [jump, loading]);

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
    const base = root?.replace(/[\\/]+$/, "");
    const rel = base && path.startsWith(base + "/") ? path.slice(base.length + 1) : path;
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
      <div ref={host} className="fx-code__host" />
      {note && !loading && (
        <div className="fx-code__note" role="status">
          <span>{note === "conflict" ? "Changed on disk since you opened it."
            : note === "unreadable" ? "Couldn’t read this file on disk: it may have been moved, deleted or grown too large."
            : note === "failed" ? "Couldn’t save this file." : "Unsaved edits from before."}</span>
          {note === "unreadable" && <>
            <button type="button" onClick={() => void saveRef.current()}>Retry</button>
            <button type="button" onClick={() => void saveRef.current(true)}>Overwrite</button>
          </>}
          {note === "conflict" && <>
            <button type="button" onClick={() => void reload()}>Reload</button>
            <button type="button" onClick={() => void saveRef.current(true)}>Overwrite</button>
          </>}
          {note === "failed" && <button type="button" onClick={() => void saveRef.current()}>Retry</button>}
          {note === "restored" && <button type="button" onClick={() => void reload()}>Discard</button>}
        </div>
      )}
      {hover && !loading && (
        <button type="button" className="fx-addref" style={{ top: hover.top + (hover.h - 18) / 2 }}
          title="Add to chat" aria-label={`Add line ${hover.line} to chat`} onMouseDown={e => e.preventDefault()} onClick={addRef}>
          <Plus size={12} strokeWidth={2.5} />
        </button>
      )}
    </div>
  );
});

/* Above a server file while its connection is down: what's wrong, that the
   edits are kept (or `kept`, what stays meanwhile), and the button that
   brings the connection back. */
export function ServerFileBanner({ server, state, kept = "Your edits are kept. Saving works again once it's connected." }: {
  server: RunServer;
  state: ConnState;
  kept?: string;
}) {
  const focusPrompt = useRemoteStore(s => s.focusPrompt);
  const copy = paneGateCopy(state, server.name);
  if (!copy) return null;
  const note = retryNote(state);
  const act = () => {
    if (state.kind === "needs_you") focusPrompt(state.prompt_id);
    else connectServer(server.connectionId).catch(() => {});
  };
  return (
    <div role="status" style={{
      flexShrink: 0,
      display: "flex", alignItems: "center", gap: 10,
      padding: "6px 12px",
      borderBottom: "1px solid var(--c-brd)",
      background: "var(--c-srf2)",
      fontSize: 11.5, fontFamily: SANS, color: "var(--c-dim)",
    }}>
      <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 2 }}>
        <span style={{ color: "var(--c-med)" }}>{copy.line}</span>
        {note && <span>{note}</span>}
        <span>{kept}</span>
      </div>
      {copy.action && (
        <button type="button" onClick={act} style={{
          flexShrink: 0,
          background: "transparent",
          color: "var(--c-med)",
          border: "1px solid var(--c-brd2, var(--c-brd))",
          borderRadius: 6,
          padding: "3px 9px",
          cursor: "pointer",
          fontSize: 11.5,
          fontWeight: 500,
          fontFamily: "inherit",
        }}>{copy.action}</button>
      )}
    </div>
  );
}
