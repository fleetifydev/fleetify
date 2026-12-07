/**
 * The Files pane, laid out like an IDE: the open file's editor and, beside
 * it, the folder's tree. The bar carries the file's path, collapse all, the
 * tree toggle and the settings menu. The tree marks what git sees changed
 * (M, U), folders holding changes, and the open file; its filter finds files
 * by name across the project, and "?" before a word searches inside files.
 */
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ChevronRight, ChevronLeft, Folder, Search, X, Check, FoldVertical, List, MoreHorizontal,
  File as FileIcon, Code, StickyNote, FileImage, Eye, Code2,
} from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { usePaneSessionId, useIsInPane } from "@/components/chat/pane-session-context";
import { useFilesSettings, type TreePos } from "@/lib/files-settings";
import { searchProjectFiles, type FileSearchEntry } from "@/lib/api/session-info";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { apiDir, apiGit, apiGrep, entriesEqual, sortEntries, type FsEntry, type GrepHit } from "./fs-api";
import { FilesEditor, type FilesEditorApi } from "./files-editor";
import { MarkdownPreview } from "./markdown-preview";
import { PaneEmpty } from "./pane-kit";

/* ── where the pane is rooted: the session's worktree, else its folder ── */
function useFilesRoot(): string | undefined {
  const sidPane = usePaneSessionId();
  const worktree = useAppStore(s => {
    const id = sidPane ?? s.activeSessionId;
    return id ? s.sessions.find(x => x.id === id)?.worktree_path || undefined : undefined;
  });
  const project = useAppStore(s => {
    const id = sidPane ?? s.activeSessionId;
    return id ? s.sessions.find(x => x.id === id)?.project_path || undefined : undefined;
  });
  const preferred = worktree || project;
  const [root, setRoot] = useState(preferred);
  useEffect(() => { setRoot(preferred); }, [preferred]);
  // a worktree that lists empty (removed under us) falls back to the project folder
  useEffect(() => {
    if (!worktree || !project || worktree === project) return;
    let off = false;
    apiDir(worktree).then(r => { if (!off && r.length === 0) setRoot(project); });
    return () => { off = true; };
  }, [worktree, project]);
  return root?.replace(/[\\/]+$/, "");
}

/* ── git marks: M / U per file, and the folders that hold them ── */
type Mark = "M" | "U";
interface GitMarks { files: Map<string, Mark>; dirs: Map<string, Mark>; untrackedDirs: string[] }
const NO_MARKS: GitMarks = { files: new Map(), dirs: new Map(), untrackedDirs: [] };

function useGitMarks(root: string | undefined): GitMarks {
  const [marks, setMarks] = useState<GitMarks>(NO_MARKS);
  const last = useRef("");
  useEffect(() => {
    if (!root) { setMarks(NO_MARKS); return; }
    let off = false;
    const pull = () => apiGit(root).then(g => {
      if (off) return;
      const files = new Map<string, Mark>(), dirs = new Map<string, Mark>(), untrackedDirs: string[] = [];
      // git names files from the repository's top, which this folder may be below
      const prefix = g.prefix ?? "";
      const put = (full: string, m: Mark) => {
        if (!full.startsWith(prefix) || full.length === prefix.length) return;
        const raw = full.slice(prefix.length);
        const isDir = raw.endsWith("/");
        const rel = isDir ? raw.slice(0, -1) : raw;
        if (isDir) untrackedDirs.push(rel); else files.set(rel, m);
        const parts = rel.split("/");
        // every folder above it (and an untracked folder itself) holds a change
        for (let i = 1; i <= parts.length - (isDir ? 0 : 1); i++) {
          const d = parts.slice(0, i).join("/");
          if (m === "M" || dirs.get(d) !== "M") dirs.set(d, m);
        }
      };
      for (const f of g.untracked ?? []) put(f, "U");
      for (const f of g.staged ?? []) put(f, "M");
      for (const f of g.modified ?? []) put(f, "M");
      const sig = JSON.stringify([[...files], [...dirs], untrackedDirs]);
      if (sig !== last.current) { last.current = sig; setMarks({ files, dirs, untrackedDirs }); }
    });
    void pull();
    const id = window.setInterval(pull, 4000);
    return () => { off = true; window.clearInterval(id); };
  }, [root]);
  return marks;
}

/** A path with "/" between its parts, to compare by: on Windows the backend's come with "\". */
const slash = (p: string) => p.replace(/\\/g, "/");
const relOf = (root: string | undefined, p: string) => {
  const r = root && slash(root), q = slash(p);
  return r && q.startsWith(r + "/") ? q.slice(r.length + 1) : p;
};
const CODE = /^(m?[jt]sx?|cjs|mts|rs|py|go|rb|java|kt|swift|c|h|cc|cpp|hpp|cs|php|sh|zsh|bash|toml|ya?ml|json5?|jsonc|xml|html?|css|scss|sass|less|vue|svelte|sql|graphql|gql|lua|dart|ex|exs|zig|nix|gradle)$/;
function FileGlyph({ name }: { name: string }) {
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  if (/^(md|mdx|markdown|txt|rst)$/.test(ext)) return <StickyNote size={14} strokeWidth={1.6} />;
  if (/^(png|jpe?g|gif|webp|svg|ico|icns|avif|bmp)$/.test(ext)) return <FileImage size={14} strokeWidth={1.6} />;
  if (CODE.test(ext)) return <Code size={14} strokeWidth={1.75} />;
  return <FileIcon size={14} strokeWidth={1.6} />;
}

/* ── the tree's shared state ── */
interface TreeCtxT {
  root: string;
  /** open folders, and the open file, by their slash() path */
  open: Set<string>;
  toggle: (p: string) => void;
  marks: GitMarks;
  active: string | null;
  openFile: (p: string) => void;
  menu: (e: React.MouseEvent, entry: FsEntry) => void;
}
const TreeCtx = createContext<TreeCtxT | null>(null);
const ROW_INDENT = 12;

/* ── a small menu with pages, under a button or at the pointer ── */
type MenuItem =
  | { label: string; run?: () => void; on?: boolean; note?: string; keys?: string; disabled?: boolean; page?: MenuItem[] }
  | "sep";
function FloatMenu({ at, items, onClose, width = 250 }: { at: { top: number; left?: number; right?: number }; items: MenuItem[]; onClose: () => void; width?: number }) {
  const [stack, setStack] = useState<{ title: string; items: MenuItem[] }[]>([]);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const down = (e: MouseEvent) => { if (box.current && !box.current.contains(e.target as Node)) onClose(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); if (stack.length) setStack(s => s.slice(0, -1)); else onClose(); } };
    document.addEventListener("mousedown", down, true);
    document.addEventListener("keydown", esc, true);
    return () => { document.removeEventListener("mousedown", down, true); document.removeEventListener("keydown", esc, true); };
  }, [onClose, stack.length]);
  const page = stack[stack.length - 1];
  const list = page ? page.items : items;
  const top = Math.min(at.top, window.innerHeight - 40);
  const left = at.left !== undefined ? Math.min(at.left, window.innerWidth - width - 8) : undefined;
  return createPortal(
    <div ref={box} role="menu" className="ctx-menu chat-panel-menu fx-menu" style={{ top, left, right: at.right, width }} onClick={e => e.stopPropagation()}>
      {page && (
        <button type="button" className="ctx-row fx-menu__back" onClick={() => setStack(s => s.slice(0, -1))}>
          <ChevronLeft size={14} /><span className="ctx-row__label">{page.title}</span>
        </button>
      )}
      {page && <div className="ctx-sep" role="separator" />}
      {list.map((it, i) => it === "sep"
        ? <div key={`s${i}`} className="ctx-sep" role="separator" />
        : (
          <button key={it.label} type="button" role="menuitem" className="ctx-row" disabled={it.disabled}
            onClick={() => { if (it.page) { const sub = it.page; setStack(s => [...s, { title: it.label, items: sub }]); return; } onClose(); it.run?.(); }}>
            <span className="ctx-row__label">{it.label}</span>
            {it.on && <Check size={15} className="fx-menu__tick" />}
            {it.note && <span className="ctx-row__note">{it.note}</span>}
            {it.keys && <span className="fx-menu__keys">{it.keys}</span>}
            {it.page && <ChevronRight size={14} className="fx-menu__chev" />}
          </button>
        ))}
    </div>,
    document.body,
  );
}

/* ══════════════════════════════════════════════════════════ */
export function FilesView() {
  const root = useFilesRoot();
  // a split pane's Files has its own open file; the main panel's is openFilePath
  const inPane = useIsInPane();
  const sidPane = usePaneSessionId();
  const paneKey = inPane && sidPane ? sidPane : null;
  const path = useAppStore(s => (paneKey ? s.paneOpenFiles[paneKey] ?? null : s.openFilePath));
  const openFileStore = useCallback((p: string | null) => {
    const st = useAppStore.getState();
    if (paneKey) st.paneOpenFile(paneKey, p);
    else if (p) st.openFile(p);
    else useAppStore.setState({ openFilePath: null });
  }, [paneKey]);
  const settings = useFilesSettings();
  const marks = useGitMarks(root);
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  const [filter, setFilter] = useState("");
  const [dirty, setDirty] = useState(false);
  const [jump, setJump] = useState<{ path: string; line: number; n: number } | null>(null);
  // the markdown page: whether it shows, for which file, and its text (null until the editor has it)
  const [md, setMd] = useState<{ path: string | null; on: boolean; src: string | null }>({ path: null, on: false, src: null });
  const [menuAt, setMenuAt] = useState<{ top: number; right: number } | null>(null);
  const [rowMenu, setRowMenu] = useState<{ at: { top: number; left: number }; entry: FsEntry } | null>(null);
  const [width, setWidth] = useState(0);
  const pane = useRef<HTMLDivElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);
  const editor = useRef<FilesEditorApi>(null);
  const inRoot = !!(path && root && slash(path).startsWith(slash(root) + "/"));
  const active = path ? slash(path) : null;
  const ext = path ? (path.split(".").pop() ?? "").toLowerCase() : "";
  const isMd = ext === "md" || ext === "mdx" || ext === "markdown";

  useEffect(() => {
    const el = pane.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setWidth(e?.contentRect.width ?? 0));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // A file opened from anywhere (the chat, Changes) shows in the tree: its folders open.
  useEffect(() => {
    if (!path || !root) return;
    const r = slash(root), f = slash(path);
    if (!f.startsWith(r + "/")) return;
    const parts = f.slice(r.length + 1).split("/").slice(0, -1);
    if (!parts.length) return;
    setOpen(prev => {
      const next = new Set(prev);
      let cur = r, changed = false;
      for (const p of parts) { cur = `${cur}/${p}`; if (!next.has(cur)) { next.add(cur); changed = true; } }
      return changed ? next : prev;
    });
  }, [path, root]);
  // …and scrolls into view once drawn
  useEffect(() => {
    if (!path) return;
    const t = window.setTimeout(() => {
      pane.current?.querySelector<HTMLElement>(`.fx-row[data-path="${CSS.escape(slash(path))}"]`)?.scrollIntoView({ block: "nearest" });
    }, 160);
    return () => window.clearTimeout(t);
  }, [path]);

  // markdown opens as its page, unless it opened at a search hit's line; the
  // page reads what the editor holds, saved or not, each time it reads the disk
  useEffect(() => { setMd(m => (m.path === path ? m : { path, on: isMd, src: null })); }, [path, isMd]);
  const onEditorLoad = useCallback((t: string) => setMd(m => (m.src === t ? m : { ...m, src: t })), []);

  // folders by their slash() path
  const toggle = useCallback((p: string) => setOpen(prev => {
    const next = new Set(prev);
    const k = slash(p);
    if (next.has(k)) next.delete(k); else next.add(k);
    return next;
  }), []);
  const openFile = useCallback((p: string, line?: number) => {
    openFileStore(p);
    if (line) { setMd(m => ({ path: p, on: false, src: m.path === p ? m.src : null })); setJump({ path: p, line, n: Date.now() }); }
  }, [openFileStore]);
  // a line is shown once: the file opening again later doesn't jump to it
  const onJumped = useCallback((n: number) => setJump(j => (j?.n === n ? null : j)), []);

  const copy = (t: string) => { void navigator.clipboard?.writeText(t).catch(() => {}); };
  const reveal = (p: string) => { void window.electronAPI?.showItemInFolder?.(p).catch(() => {}); };
  const focusFilter = () => {
    if (!settings.tree) settings.set({ tree: true });
    requestAnimationFrame(() => { filterRef.current?.focus(); filterRef.current?.select(); });
  };

  const onKey = (e: React.KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.shiftKey && !e.altKey && (e.key === "p" || e.key === "P")) { e.preventDefault(); e.stopPropagation(); focusFilter(); }
  };

  // "Automatic" puts the tree on the right, and over the editor when the pane is too narrow for both
  const side: "left" | "right" = settings.pos === "left" ? "left" : "right";
  const overlay = settings.pos === "auto" && !!path && width > 0 && width < 480;
  const treeW = overlay ? Math.min(280, width - 40) : Math.min(settings.treeWidth, Math.max(180, width - 280));

  const startResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const x0 = e.clientX, w0 = treeW;
    const move = (ev: PointerEvent) => {
      const d = side === "right" ? x0 - ev.clientX : ev.clientX - x0;
      settings.set({ treeWidth: Math.round(Math.max(160, Math.min(520, w0 + d))) });
    };
    const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); document.body.style.cursor = ""; };
    document.body.style.cursor = "col-resize";
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const crumbs = path ? relOf(root, path).split(/[\\/]/) : [];
  const posLabel: Record<TreePos, string> = { auto: "Automatic", left: "Left", right: "Right" };
  const menuItems: MenuItem[] = [
    { label: "Go to file or search", keys: formatShortcut(["Mod", "P"]), run: focusFilter },
    "sep",
    { label: "Show file tree", on: settings.tree, run: () => settings.set({ tree: !settings.tree }) },
    { label: "File tree position", note: posLabel[settings.pos], page: (["auto", "left", "right"] as TreePos[]).map(p => ({ label: posLabel[p], on: settings.pos === p, run: () => settings.set({ pos: p, tree: true }) })) },
    "sep",
    { label: "Collapse all folders", disabled: open.size === 0, run: () => setOpen(new Set()) },
    "sep",
    { label: "Word wrap", on: settings.wrap, run: () => settings.set({ wrap: !settings.wrap }) },
    { label: "Auto save", on: settings.autosave, run: () => settings.set({ autosave: !settings.autosave }) },
    { label: "Tab size", note: String(settings.tab), page: [2, 4, 8].map(n => ({ label: `${n} spaces`, on: settings.tab === n, run: () => settings.set({ tab: n }) })) },
    { label: "More settings", page: [
      { label: "Save now", keys: formatShortcut(["Mod", "S"]), disabled: !path || !dirty, run: () => editor.current?.save() },
      { label: "Find in file", keys: formatShortcut(["Mod", "F"]), disabled: !path || md.on, run: () => editor.current?.find() },
      "sep",
      { label: "Copy path", disabled: !path, run: () => path && copy(path) },
      { label: "Copy relative path", disabled: !path, run: () => path && copy(relOf(root, path)) },
      { label: "Reveal in Finder", disabled: !path && !root, run: () => reveal(path ?? root!) },
      "sep",
      { label: "Close file", disabled: !path, run: () => openFileStore(null) },
    ] },
  ];

  const tree = root && (
    <aside className={`fx-tree${overlay ? " is-over" : ""}`} style={{ width: treeW }} aria-label="Files">
      <div className="fx-filter">
        <Search size={14} className="fx-filter__icon" />
        <input ref={filterRef} className="fx-filter__input" value={filter} spellCheck={false}
          placeholder="Filter, or ? to search" aria-label="Filter files, or ? and a word to search inside them"
          onChange={e => setFilter(e.target.value)}
          onKeyDown={e => {
            if (e.key === "Escape") { if (filter) { e.stopPropagation(); setFilter(""); } else filterRef.current?.blur(); }
            if (e.key === "ArrowDown") { e.preventDefault(); pane.current?.querySelector<HTMLElement>(".fx-tree__list .fx-row")?.focus(); }
          }} />
        {filter && <button type="button" className="fx-filter__x" title="Clear" aria-label="Clear filter" onClick={() => setFilter("")}><X size={12} /></button>}
      </div>
      <div className="fx-tree__list scroll-subtle" role="tree" onKeyDown={treeKeys}>
        {filter.trim()
          ? filter.trimStart().startsWith("?")
            ? <GrepResults root={root} q={filter.trimStart().slice(1).trim()} onOpen={openFile} />
            : <NameResults root={root} q={filter.trim()} marks={marks} active={active} onOpen={p => openFile(p)} />
          : (
            <TreeCtx.Provider value={{ root, open, toggle, marks, active, openFile: p => openFile(p), menu: (e, entry) => { e.preventDefault(); setRowMenu({ at: { top: e.clientY, left: e.clientX }, entry }); } }}>
              {/* keyed: another root's rows go at once, not when its listing comes */}
              <Dir key={root} path={root} depth={0} />
            </TreeCtx.Provider>
          )}
      </div>
    </aside>
  );

  return (
    <div ref={pane} className="pk-cf-pane fx" onKeyDownCapture={onKey}>
      <div className="fx-bar">
        <div className="fx-crumbs" title={path ?? undefined}>
          {crumbs.map((c, i) => {
            const last = i === crumbs.length - 1;
            const dirPath = root ? `${slash(root)}/${crumbs.slice(0, i + 1).join("/")}` : "";
            return (
              <span key={i} className={`fx-crumbs__seg${last ? " is-last" : ""}`}>
                {last
                  ? <span className="fx-crumbs__file">{c}</span>
                  : <button type="button" className="fx-crumbs__dir" disabled={!inRoot} title="Show in the tree"
                      onClick={() => { setOpen(prev => new Set(prev).add(dirPath)); if (!settings.tree) settings.set({ tree: true }); }}>{c}</button>}
                {!last && <span className="fx-crumbs__sep">/</span>}
              </span>
            );
          })}
          {path && dirty && <span className="fx-dot" title="Unsaved changes" aria-label="Unsaved changes" />}
        </div>
        <div className="fx-bar__actions">
          {path && isMd && (
            <button type="button" className="pk-btn" title={md.on ? "Edit source" : "Show the page"} aria-label={md.on ? "Edit source" : "Show the page"}
              onClick={() => setMd(m => ({ ...m, on: !m.on, src: editor.current?.text() ?? m.src }))}>
              {md.on ? <Code2 size={15} strokeWidth={1.75} /> : <Eye size={15} strokeWidth={1.75} />}
            </button>
          )}
          <button type="button" className="pk-btn" title="Collapse all folders" aria-label="Collapse all folders" disabled={open.size === 0 || !settings.tree}
            onClick={() => setOpen(new Set())}>
            <FoldVertical size={15} strokeWidth={1.75} />
          </button>
          <button type="button" className={`pk-btn${settings.tree ? " is-on" : ""}`} title={settings.tree ? "Hide file tree" : "Show file tree"} aria-label={settings.tree ? "Hide file tree" : "Show file tree"} aria-pressed={settings.tree}
            onClick={() => settings.set({ tree: !settings.tree })}>
            <List size={15} strokeWidth={1.75} />
          </button>
          <button type="button" className={`pk-btn${menuAt ? " is-on" : ""}`} title="More" aria-label="More" aria-haspopup="menu"
            onClick={e => { if (menuAt) { setMenuAt(null); return; } const r = e.currentTarget.getBoundingClientRect(); setMenuAt({ top: r.bottom + 6, right: window.innerWidth - r.right }); }}>
            <MoreHorizontal size={15} strokeWidth={1.75} />
          </button>
        </div>
      </div>

      {!root ? (
        <PaneEmpty icon={<Folder size={18} />} title="No folder" text="Open a session to browse its files." />
      ) : (
        <div className={`fx-body is-${side}`}>
          <div className="fx-editor">
            {path ? (
              <>
                <FilesEditor key={path} ref={editor} path={path} root={root} jump={jump} onJumped={onJumped} onDirty={setDirty} onLoad={onEditorLoad} />
                {isMd && md.on && md.path === path && md.src !== null && <div className="fx-md scroll-subtle"><MarkdownPreview source={md.src} /></div>}
              </>
            ) : (
              <div className="fx-empty">
                <Folder size={22} strokeWidth={1.5} className="fx-empty__icon" />
                <div className="fx-empty__title">Open files appear here</div>
                <div className="fx-empty__text">Pick a file in the tree, or click a file path in the conversation.</div>
              </div>
            )}
          </div>
          {settings.tree && !overlay && <div className="fx-split" onPointerDown={startResize} role="separator" aria-orientation="vertical" aria-label="Resize file tree" />}
          {settings.tree && tree}
        </div>
      )}

      {menuAt && <FloatMenu at={menuAt} items={menuItems} onClose={() => setMenuAt(null)} />}
      {rowMenu && root && (
        <FloatMenu at={rowMenu.at} width={220} onClose={() => setRowMenu(null)} items={[
          rowMenu.entry.type === "file"
            ? { label: "Open", run: () => openFile(rowMenu.entry.path) }
            : { label: open.has(slash(rowMenu.entry.path)) ? "Collapse" : "Expand", run: () => toggle(rowMenu.entry.path) },
          "sep",
          { label: "Copy path", run: () => copy(rowMenu.entry.path) },
          { label: "Copy relative path", run: () => copy(relOf(root, rowMenu.entry.path)) },
          { label: "Reveal in Finder", run: () => reveal(rowMenu.entry.path) },
        ]} />
      )}
    </div>
  );
}

/* Arrow keys walk the rows; → opens a folder, ← closes it or goes up. */
function treeKeys(e: React.KeyboardEvent<HTMLDivElement>) {
  if (!["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
  const rows = [...e.currentTarget.querySelectorAll<HTMLElement>(".fx-row")];
  const i = rows.indexOf(document.activeElement as HTMLElement);
  if (i < 0) return;
  e.preventDefault();
  const row = rows[i]!;
  const expanded = row.getAttribute("aria-expanded");
  if (e.key === "ArrowDown") rows[i + 1]?.focus();
  else if (e.key === "ArrowUp") rows[i - 1]?.focus();
  else if (e.key === "Home") rows[0]?.focus();
  else if (e.key === "End") rows[rows.length - 1]?.focus();
  else if (e.key === "ArrowRight") { if (expanded === "false") row.click(); else rows[i + 1]?.focus(); }
  else {
    if (expanded === "true") { row.click(); return; }
    const depth = Number(row.dataset.depth ?? 0);
    for (let j = i - 1; j >= 0; j--) if (Number(rows[j]!.dataset.depth ?? 0) < depth) { rows[j]!.focus(); break; }
  }
}

/* A folder's children, loaded when it first opens and polled while shown. */
function Dir({ path, depth }: { path: string; depth: number }) {
  const [entries, setEntries] = useState<FsEntry[] | null>(null);
  const req = useRef(0);
  useEffect(() => {
    const pull = () => {
      const id = ++req.current;
      apiDir(path).then(res => {
        if (id !== req.current) return;
        const sorted = sortEntries(res);
        setEntries(prev => (entriesEqual(prev, sorted) ? prev : sorted));
      });
    };
    pull();
    const t = window.setInterval(pull, 4000);
    return () => window.clearInterval(t);
  }, [path]);
  if (entries === null) return depth === 0 ? <div className="fx-note">Loading…</div> : null;
  if (entries.length === 0) {
    return depth === 0
      ? <div className="fx-note">This folder is empty.</div>
      : <div className="fx-note fx-note--row" style={{ paddingLeft: 10 + depth * ROW_INDENT + 22 }}><Guides depth={depth} />Empty</div>;
  }
  return <>{entries.map(e => <Row key={e.path} entry={e} depth={depth} />)}</>;
}

function Guides({ depth }: { depth: number }) {
  if (!depth) return null;
  return <>{Array.from({ length: depth }, (_, i) => <span key={i} className="fx-guide" style={{ left: 17 + i * ROW_INDENT }} />)}</>;
}

function Row({ entry, depth }: { entry: FsEntry; depth: number }) {
  const ctx = useContext(TreeCtx)!;
  const rel = relOf(ctx.root, entry.path);
  const folder = entry.type === "folder";
  const isOpen = folder && ctx.open.has(slash(entry.path));
  const underUntracked = ctx.marks.untrackedDirs.some(d => rel === d || rel.startsWith(d + "/"));
  const mark: Mark | undefined = folder
    ? (ctx.marks.dirs.get(rel) ?? (underUntracked ? "U" : undefined))
    : (ctx.marks.files.get(rel) ?? (underUntracked ? "U" : undefined));
  const active = !folder && ctx.active === slash(entry.path);
  return (
    <>
      <button type="button" role="treeitem" data-path={slash(entry.path)} data-depth={depth}
        className={`fx-row${active ? " is-active" : ""}${mark ? ` is-${mark === "U" ? "new" : "mod"}` : ""}`}
        aria-expanded={folder ? isOpen : undefined} aria-selected={active || undefined}
        title={rel}
        style={{ paddingLeft: 10 + depth * ROW_INDENT }}
        onClick={() => (folder ? ctx.toggle(entry.path) : ctx.openFile(entry.path))}
        onContextMenu={e => ctx.menu(e, entry)}>
        <Guides depth={depth} />
        <span className="fx-row__lead">
          {folder ? <ChevronRight size={13} strokeWidth={2} className={`fx-chev${isOpen ? " is-open" : ""}`} /> : <FileGlyph name={entry.name} />}
        </span>
        <span className="fx-row__name">{entry.name}</span>
        {mark && (folder ? <span className="fx-row__dot" aria-label="Has changes" /> : <span className="fx-row__mark">{mark}</span>)}
      </button>
      {isOpen && <Dir path={entry.path} depth={depth + 1} />}
    </>
  );
}

/* Filter text: files whose name holds it, anywhere in the project. */
function NameResults({ root, q, marks, active, onOpen }: { root: string; q: string; marks: GitMarks; active: string | null; onOpen: (p: string) => void }) {
  const [hits, setHits] = useState<FileSearchEntry[] | null>(null);
  useEffect(() => {
    let off = false;
    setHits(null);
    const t = window.setTimeout(() => {
      searchProjectFiles(root, q, 120).then(r => { if (!off) setHits(r.filter(h => h.type === "file")); }).catch(() => { if (!off) setHits([]); });
    }, 120);
    return () => { off = true; window.clearTimeout(t); };
  }, [root, q]);
  if (hits === null) return <div className="fx-note">Searching…</div>;
  if (!hits.length) return <div className="fx-note">No file name has “{q}” in it.</div>;
  return (
    <>
      {hits.map(h => {
        const dir = h.relative.includes("/") ? h.relative.slice(0, h.relative.lastIndexOf("/")) : "";
        const m = marks.files.get(h.relative);
        return (
          <button key={h.path} type="button" data-path={slash(h.path)} data-depth={0} title={h.relative}
            className={`fx-row fx-row--hit${active === slash(h.path) ? " is-active" : ""}${m ? ` is-${m === "U" ? "new" : "mod"}` : ""}`}
            style={{ paddingLeft: 10 }} onClick={() => onOpen(h.path)}>
            <span className="fx-row__lead"><FileGlyph name={h.name} /></span>
            <span className="fx-row__name"><Hl text={h.name} q={q} /></span>
            {dir && <span className="fx-row__dir">{dir}</span>}
          </button>
        );
      })}
    </>
  );
}

/* "?" and a word: the lines that hold it, grouped by file. */
function GrepResults({ root, q, onOpen }: { root: string; q: string; onOpen: (p: string, line?: number) => void }) {
  const [hits, setHits] = useState<GrepHit[] | null>(null);
  useEffect(() => {
    if (!q) { setHits([]); return; }
    let off = false;
    setHits(null);
    const t = window.setTimeout(() => { apiGrep(root, q).then(r => { if (!off) setHits(r); }); }, 200);
    return () => { off = true; window.clearTimeout(t); };
  }, [root, q]);
  const groups = useMemo(() => {
    const m = new Map<string, GrepHit[]>();
    for (const h of hits ?? []) { const a = m.get(h.path); if (a) a.push(h); else m.set(h.path, [h]); }
    return [...m];
  }, [hits]);
  if (!q) return <div className="fx-note">Type a word after “?” to search inside files.</div>;
  if (hits === null) return <div className="fx-note">Searching…</div>;
  if (!hits.length) return <div className="fx-note">Nothing in these files says “{q}”.</div>;
  return (
    <>
      <div className="fx-note fx-note--count">{hits.length}{hits.length >= 200 ? "+" : ""} results in {groups.length} {groups.length === 1 ? "file" : "files"}</div>
      {groups.map(([rel, list]) => (
        <div key={rel} className="fx-grep">
          <button type="button" className="fx-row fx-row--hit" data-depth={0} style={{ paddingLeft: 10 }} title={rel} onClick={() => onOpen(`${root}/${rel}`, list[0]?.line)}>
            <span className="fx-row__lead"><FileGlyph name={rel} /></span>
            <span className="fx-row__name">{rel.split("/").pop()}</span>
            <span className="fx-row__dir">{rel.includes("/") ? rel.slice(0, rel.lastIndexOf("/")) : ""}</span>
            <span className="fx-row__count">{list.length}</span>
          </button>
          {list.slice(0, 20).map(h => (
            <button key={h.line} type="button" className="fx-row fx-row--line" data-depth={1} style={{ paddingLeft: 32 }} onClick={() => onOpen(`${root}/${rel}`, h.line)}>
              <span className="fx-row__ln">{h.line}</span>
              <span className="fx-row__name"><Hl text={h.text} q={q} /></span>
            </button>
          ))}
        </div>
      ))}
    </>
  );
}

function Hl({ text, q }: { text: string; q: string }) {
  if (!q) return <>{text}</>;
  const i = text.toLowerCase().indexOf(q.toLowerCase());
  if (i < 0) return <>{text}</>;
  return <>{text.slice(0, i)}<mark className="fx-hl">{text.slice(i, i + q.length)}</mark>{text.slice(i + q.length)}</>;
}
