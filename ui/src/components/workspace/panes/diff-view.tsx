/**
 * The Changes view, as Claude's: the session folder's git diff, one section
 * per file.
 *
 *  - The toolbar names the project and the branch against its base, with a
 *    chevron to pick what to compare (the branch, only what's uncommitted, or
 *    whichever has changes); search, the file list and a menu on the right.
 *  - Each file has a sticky header: its icon, its name (green when new, red
 *    when gone), +N −N, a circle to mark it viewed (which folds it), open,
 *    and a menu.
 *  - The diff is syntax-highlighted, with both line numbers and a coloured
 *    edge on added and removed lines. Unchanged stretches fold into "N
 *    unmodified lines" rows that open from the file itself; "Show more lines"
 *    reads on past the last change.
 *  - The file list opens beside the diff: every file with its folder and
 *    counts; a click brings the file into view.
 *
 * Styles: globals.css, "Changes view" (.cg-*).
 */
import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { createPortal } from "react-dom";
import {
  ChevronRight, ChevronDown, ChevronUp, GitBranch, AlertCircle, CheckCircle2, Circle, Search, List, MoreHorizontal,
  ArrowUpRight, ArrowRight, FileText, File as FileIcon, Globe, Code2, Image as ImageIcon, StickyNote, Check, X,
} from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { useRunServer } from "@/components/workspace/use-run-server";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { langFromPath, highlightLines } from "@/lib/shiki";
import { apiFile, apiGit, apiGitDiff, type DiffScope } from "./fs-api";
import { takeDiffAsk } from "./diff-request";
import { useIsInPane, usePaneSessionId } from "@/components/chat/pane-session-context";
import { PaneEmpty } from "./pane-kit";
import { Collapse } from "@/components/ui/collapse";

/* ─── Parsing ─── */
interface DiffLine { kind: "add" | "del" | "ctx"; oldN?: number; newN?: number; text: string }
interface Hunk { oldStart: number; newStart: number; oldCount: number; newCount: number; context: string; lines: DiffLine[] }
type FileStatus = "added" | "deleted" | "renamed" | "modified";
interface DiffFile { file: string; status: FileStatus; hunks: Hunk[]; adds: number; dels: number; binary: boolean }

function parseUnifiedDiff(raw: string): DiffFile[] {
  if (!raw) return [];
  const files: DiffFile[] = [];
  let cur: DiffFile | null = null;
  let hunk: Hunk | null = null;
  let oldN = 0, newN = 0;
  for (const line of raw.split("\n")) {
    if (line.startsWith("diff --git")) {
      const m = line.match(/ b\/(.+)$/);
      cur = { file: m?.[1] ?? "file", status: "modified", hunks: [], adds: 0, dels: 0, binary: false };
      files.push(cur);
      hunk = null;
      continue;
    }
    if (!cur) continue;
    if (line.startsWith("@@")) {
      const m = line.match(/@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/);
      oldN = Number(m?.[1] ?? 0); newN = Number(m?.[3] ?? 0);
      hunk = { oldStart: oldN, oldCount: Number(m?.[2] ?? 1), newStart: newN, newCount: Number(m?.[4] ?? 1), context: (m?.[5] ?? "").trim(), lines: [] };
      cur.hunks.push(hunk);
      continue;
    }
    if (!hunk) {
      if (line.startsWith("new file")) cur.status = "added";
      else if (line.startsWith("deleted file")) cur.status = "deleted";
      else if (line.startsWith("rename ")) cur.status = "renamed";
      else if (line.startsWith("Binary files")) cur.binary = true;
      continue;
    }
    if (line.startsWith("+")) { hunk.lines.push({ kind: "add", newN, text: line.slice(1) }); newN++; cur.adds++; }
    else if (line.startsWith("-")) { hunk.lines.push({ kind: "del", oldN, text: line.slice(1) }); oldN++; cur.dels++; }
    else if (line.startsWith(" ")) { hunk.lines.push({ kind: "ctx", oldN, newN, text: line.slice(1) }); oldN++; newN++; }
  }
  return files;
}

/* ─── Small pieces ─── */
function fileIcon(path: string, size = 14) {
  const name = path.toLowerCase();
  if (/\.(md|mdx|txt)$/.test(name)) return <StickyNote size={size} />;
  if (/\.(html?|svg)$/.test(name)) return <Globe size={size} />;
  if (/\.(png|jpe?g|gif|webp|ico|avif)$/.test(name)) return <ImageIcon size={size} />;
  if (/\.(tsx?|jsx?|mjs|cjs|rs|go|py|rb|swift|kt|java|c|cc|cpp|h|hpp|cs|php|css|scss|less|vue|svelte|sh|sql)$/.test(name)) return <Code2 size={size} />;
  if (/\.(json|toml|ya?ml|lock|ini|env)$/.test(name) || /\/?(cargo\.lock|\.gitignore)$/.test(name)) return <FileIcon size={size} />;
  return <FileText size={size} />;
}
const splitPath = (p: string) => { const i = p.lastIndexOf("/"); return { dir: i >= 0 ? p.slice(0, i) : "", name: i >= 0 ? p.slice(i + 1) : p }; };
const fmt = (n: number) => n.toLocaleString();

function useOutsideClose(open: boolean, close: () => void, refs: React.RefObject<HTMLElement | null>[]) {
  useEffect(() => {
    if (!open) return;
    const click = (e: MouseEvent) => { const t = e.target as Node; if (!refs.some(r => r.current?.contains(t))) close(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); close(); } };
    document.addEventListener("mousedown", click);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", click); document.removeEventListener("keydown", esc); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
}

/** A menu under a button: rows of [label, action, tick?]. */
function MenuButton({ title, icon, items, className }: { title: string; icon: React.ReactNode; className?: string;
  items: ({ label: string; run: () => void; on?: boolean; note?: string } | "sep")[] }) {
  const [at, setAt] = useState<{ top: number; right: number } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  useOutsideClose(!!at, () => setAt(null), [btn, menu]);
  return (
    <>
      <button ref={btn} type="button" className={`pk-btn${at ? " is-on" : ""}${className ? ` ${className}` : ""}`} title={title} aria-label={title} aria-haspopup="menu"
        onClick={e => { e.stopPropagation(); if (at) { setAt(null); return; } const r = e.currentTarget.getBoundingClientRect(); setAt({ top: r.bottom + 4, right: window.innerWidth - r.right }); }}>
        {icon}
      </button>
      {at && createPortal(
        <div ref={menu} role="menu" className="ctx-menu chat-panel-menu" style={{ top: at.top, right: at.right, width: 240 }} onClick={e => e.stopPropagation()}>
          {items.map((it, i) => it === "sep"
            ? <div key={i} className="ctx-sep" role="separator" />
            : (
              <button key={it.label} type="button" role="menuitem" className="ctx-row" onClick={() => { setAt(null); it.run(); }}>
                <span className="ctx-row__label">{it.label}</span>
                {it.note && <span className="ctx-row__note">{it.note}</span>}
                {it.on && <Check size={14} className="ctx-row__tick" />}
              </button>
            ))}
        </div>,
        document.body,
      )}
    </>
  );
}

/** Marks every occurrence of `q` in `text`. */
function Marked({ text, q }: { text: string; q: string }) {
  if (!q) return <>{text}</>;
  const parts: React.ReactNode[] = [];
  const lower = text.toLowerCase(), lq = q.toLowerCase();
  let i = 0, k = 0;
  for (;;) {
    const j = lower.indexOf(lq, i);
    if (j < 0) { parts.push(text.slice(i)); break; }
    parts.push(text.slice(i, j), <mark key={k++} className="cg-mark">{text.slice(j, j + q.length)}</mark>);
    i = j + q.length;
  }
  return <>{parts}</>;
}

const SCOPE_KEY = "fleet:changes-scope";
const VIEWED_KEY = "fleet:changes-viewed";

/* ══════════════════════════════════════════════════════════ */
export function DiffView() {
  const localCwd = useActiveCwd();
  // The panel this view is in, as the branch strip names it for its requests.
  const inPane = useIsInPane();
  const paneSid = usePaneSessionId();
  const panelKey = inPane && paneSid ? paneSid : "main";
  // A session on a server: its folder there, and the id its git calls
  // name so the backend runs git on that server.
  const server = useRunServer();
  const session = server?.sessionId;
  // A server session that names no saved server has no folder to read.
  const onServer = useAppStore(s => s.sessions.find(x => x.id === (paneSid ?? s.activeSessionId))?.exec_mode === "ssh");
  const activeCwd = server ? server.workdir : onServer ? undefined : localCwd;
  const openFile = useAppStore(s => s.openFile);
  const paneAddView = useAppStore(s => s.paneAddWorkspaceView);
  const projectName = useAppStore(s => {
    const id = s.activeSessionId;
    const sess = id ? s.sessions.find(x => x.id === id) : undefined;
    const p = sess?.project_path || activeCwd || "";
    return p.replace(/\/+$/, "").split("/").pop() || "";
  });

  // `dirty`: the files with uncommitted edits, whose working copy isn't a branch diff's new side
  const [diff, setDiff] = useState<{ cwd: string; raw: string; baseBranch: string | null; scope: string | null; dirty: Set<string>; untrackedLeft: number } | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [scope, setScopeState] = useState<DiffScope>(() => {
    const saved = (localStorage.getItem(SCOPE_KEY) as DiffScope) || "auto";
    // opened by the branch strip's counts: on Automatic, the branch's changes this time
    const asked = takeDiffAsk(panelKey);
    return asked && saved === "auto" ? asked : saved;
  });
  const setScope = (s: DiffScope) => { setScopeState(s); try { localStorage.setItem(SCOPE_KEY, s); } catch { /* private */ } };
  const [branch, setBranch] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const [viewed, setViewed] = useState<Set<string>>(() => {
    try { return new Set(JSON.parse(sessionStorage.getItem(VIEWED_KEY) ?? "[]")); } catch { return new Set(); }
  });
  const [searchOpen, setSearchOpen] = useState(false);
  const [q, setQ] = useState("");
  const [listOpen, setListOpen] = useState(false);
  const [activeFile, setActiveFile] = useState<string | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!activeCwd) { setBranch(null); return; }
    let off = false;
    apiGit(activeCwd, session).then(g => { if (!off) setBranch(g.branch ?? null); });
    return () => { off = true; };
  }, [activeCwd, session]);

  // Only the latest load may show: an earlier one answering late is dropped.
  const loadGen = useRef(0);
  const refresh = useCallback(() => {
    if (!activeCwd) return;
    const gen = ++loadGen.current;
    setLoading(true); setErr("");
    Promise.all([apiGitDiff(activeCwd, undefined, scope, session), apiGit(activeCwd, session)]).then(([r, g]) => {
      if (gen !== loadGen.current) return;
      if (r.error) setErr(r.error);
      else setDiff({
        cwd: activeCwd, raw: r.diff ?? "", baseBranch: r.baseBranch ?? null, scope: r.scope ?? null,
        dirty: new Set([...(g.staged ?? []), ...(g.modified ?? []), ...(g.untracked ?? [])]),
        untrackedLeft: r.untrackedLeft ?? 0,
      });
      setLoading(false);
    });
  }, [activeCwd, scope, session]);
  useEffect(() => { refresh(); }, [refresh]);
  // the session's agent just finished a turn: what it changed is here now
  const turnSession = useAppStore(s => paneSid ?? s.activeSessionId);
  const working = useChatStore(s => (turnSession ? s.sessions[turnSession]?.isStreaming ?? false : false));
  const wasWorking = useRef(working);
  useEffect(() => {
    if (wasWorking.current && !working) refresh();
    wasWorking.current = working;
  }, [working, refresh]);
  // Asked to show the branch (the branch strip's +/− counts, `fleet:diff-refresh`):
  // load it again, since a commit may have come since it last loaded, and on
  // Automatic show the branch's changes, which those counts are, for this
  // time only (the saved choice stays). A scope the user picked stands.
  useEffect(() => {
    const onAsk = (e: Event) => {
      const d = (e as CustomEvent<{ key?: string; scope?: DiffScope }>).detail;
      if (d?.key !== panelKey) return;
      takeDiffAsk(panelKey);
      const want = d.scope;
      if (want && scope === "auto" && want !== scope) setScopeState(want);
      else refresh();
    };
    window.addEventListener("fleet:diff-refresh", onAsk);
    return () => window.removeEventListener("fleet:diff-refresh", onAsk);
  }, [refresh, scope, panelKey]);

  const current = diff && diff.cwd === activeCwd ? diff : null;
  const baseBranch = current?.baseBranch ?? "main";
  // parsed anew for each load, even of the same text: a file section drops
  // what it read of the file for the load before (a refresh clears "changed since")
  const files = useMemo(() => parseUnifiedDiff(current?.raw ?? ""), [current]);
  const shown = useMemo(() => {
    if (!q) return files;
    const lq = q.toLowerCase();
    return files.filter(f => f.file.toLowerCase().includes(lq) || f.hunks.some(h => h.lines.some(l => l.text.toLowerCase().includes(lq))));
  }, [files, q]);
  const matchCount = useMemo(() => {
    if (!q) return 0;
    const lq = q.toLowerCase();
    let n = 0;
    for (const f of shown) for (const h of f.hunks) for (const l of h.lines) if (l.text.toLowerCase().includes(lq)) n++;
    return n;
  }, [shown, q]);

  const keyOf = (f: string) => `${activeCwd}::${f}`;
  const isViewed = (f: string) => viewed.has(keyOf(f));
  const toggleViewed = (f: string) => setViewed(prev => {
    const next = new Set(prev);
    if (next.has(keyOf(f))) next.delete(keyOf(f));
    else { next.add(keyOf(f)); setCollapsed(c => new Set(c).add(f)); }
    try { sessionStorage.setItem(VIEWED_KEY, JSON.stringify([...next])); } catch { /* private */ }
    return next;
  });
  const toggleFile = (f: string) => setCollapsed(prev => { const n = new Set(prev); if (n.has(f)) n.delete(f); else n.add(f); return n; });
  // the file is this pane's session's: on its server for a server session. In
  // a split pane it opens in that pane's Files; the main panel's open the global way
  const openInPane = (f: string) => {
    if (!activeCwd) return;
    const p = `${activeCwd.replace(/[\\/]+$/, "")}/${f}`;
    const owner = session ?? paneSid ?? undefined;
    if (inPane && paneSid) {
      useAppStore.setState(st => {
        const row = owner ? st.sessions.find(x => x.id === owner) : undefined;
        return {
          openFilePath: p,
          openFileSessionId: owner ?? null,
          openFileServerId: row?.exec_mode === "ssh" ? (row.remote_connection_id ?? "") : null,
        };
      });
      paneAddView(paneSid, "files");
    } else openFile(p, owner);
  };
  const jumpTo = (f: string) => {
    setActiveFile(f);
    setCollapsed(prev => { const n = new Set(prev); n.delete(f); return n; });
    requestAnimationFrame(() => bodyRef.current?.querySelector<HTMLElement>(`[data-file="${CSS.escape(f)}"]`)?.scrollIntoView({ block: "start", behavior: "smooth" }));
  };

  // the file at the top of the view, for the list's highlight
  useEffect(() => {
    const body = bodyRef.current;
    if (!body || !listOpen) return;
    const read = () => {
      const top = body.getBoundingClientRect().top + 8;
      let at: string | null = null;
      body.querySelectorAll<HTMLElement>("[data-file]").forEach(el => { if (el.getBoundingClientRect().top <= top) at = el.dataset.file ?? null; });
      setActiveFile(at ?? shown[0]?.file ?? null);
    };
    read();
    body.addEventListener("scroll", read, { passive: true });
    return () => body.removeEventListener("scroll", read);
  }, [listOpen, shown]);

  const isBase = branch && branch === baseBranch;
  const scopeLabel = current?.scope === "working" ? "Uncommitted" : current?.scope === "branch" ? "Branch" : null;

  return (
    <div className="cg-pane">
      <div className="cg-bar">
        <span className="cg-bar__project">{projectName}</span>
        {branch && (isBase
          ? <span className="cg-bar__branch">{branch}</span>
          : <><span className="cg-bar__base">{baseBranch}</span><ArrowRight size={13} className="cg-bar__arrow" /><span className="cg-bar__branch" title={branch}>{branch}</span></>)}
        <MenuButton title="What to compare" icon={<ChevronDown size={14} />} className="cg-bar__chev" items={[
          { label: "Automatic", note: "what has changes", run: () => setScope("auto"), on: scope === "auto" },
          { label: "Branch changes", note: `${baseBranch} → ${branch ?? "branch"}`, run: () => setScope("branch"), on: scope === "branch" },
          { label: "Uncommitted changes", run: () => setScope("working"), on: scope === "working" },
        ]} />
        {scopeLabel && scope === "auto" && <span className="cg-bar__scope">{scopeLabel}</span>}
        <span className="cg-bar__gap" />
        <button type="button" className={`pk-btn${searchOpen ? " is-on" : ""}`} title="Search changes" aria-label="Search changes"
          onClick={() => { setSearchOpen(v => !v); if (searchOpen) setQ(""); }}><Search size={15} /></button>
        <button type="button" className={`pk-btn${listOpen ? " is-on" : ""}`} title="File list" aria-label="File list" aria-pressed={listOpen}
          onClick={() => setListOpen(v => !v)}><List size={15} /></button>
        <MenuButton title="More" icon={<MoreHorizontal size={15} />} items={[
          { label: "Expand all", run: () => setCollapsed(new Set()) },
          { label: "Collapse all", run: () => setCollapsed(new Set(files.map(f => f.file))) },
          "sep",
          { label: "Mark all as viewed", run: () => { files.forEach(f => { if (!isViewed(f.file)) toggleViewed(f.file); }); } },
          { label: "Clear viewed", run: () => { setViewed(new Set()); try { sessionStorage.removeItem(VIEWED_KEY); } catch { /* private */ } } },
          "sep",
          { label: "Copy diff", run: () => void navigator.clipboard.writeText(current?.raw ?? "") },
          { label: loading ? "Refreshing…" : "Refresh", run: refresh },
        ]} />
      </div>

      <Collapse open={searchOpen}>
        <div className="cg-find">
          <label className="pk-search">
            <Search size={13} />
            <input autoFocus={searchOpen} value={q} onChange={e => setQ(e.target.value)} placeholder="Find in changes" spellCheck={false}
              onKeyDown={e => { if (e.key === "Escape") { claimEscape(e.nativeEvent); setQ(""); setSearchOpen(false); } }} />
            {q && <button type="button" aria-label="Clear" onClick={() => setQ("")}><X size={12} /></button>}
          </label>
          {q && <span className="cg-find__count">{matchCount ? `${fmt(matchCount)} ${matchCount === 1 ? "line" : "lines"} in ${shown.length} ${shown.length === 1 ? "file" : "files"}` : "No match"}</span>}
        </div>
      </Collapse>

      <div className="cg-main">
        <div ref={bodyRef} className="cg-body scroll-subtle">
          {!activeCwd && <PaneEmpty icon={<GitBranch size={18} />} title="No active project" text="Open a session to see what it changed." />}
          {activeCwd && err && !loading && (/not a git repository/i.test(err)
            ? <PaneEmpty icon={<GitBranch size={18} />} title="Not a git repository" text={<>This folder isn't tracked by git, so there's nothing to compare. Run <code className="pk-mono">git init</code> in it to see changes here.</>} />
            : <PaneEmpty icon={<AlertCircle size={18} />} title="Diff failed" text={<span className="pk-cf-err">{err}</span>} action={<button type="button" className="sd-btn" onClick={refresh}>Try again</button>} />)}
          {activeCwd && !err && loading && files.length === 0 && <div className="cg-loading">Reading the changes…</div>}
          {activeCwd && !err && !loading && files.length === 0 && (
            <PaneEmpty icon={<CheckCircle2 size={18} />} title="No changes"
              text={scope === "working" ? "Nothing uncommitted in this folder." : `Nothing ahead of ${baseBranch} and nothing uncommitted.`} />
          )}
          {q && files.length > 0 && shown.length === 0 && <PaneEmpty icon={<Search size={18} />} title="No match" text={`Nothing in the changes reads “${q}”.`} />}
          {shown.map(f => (
            <FileSection key={f.file} file={f} cwd={activeCwd ?? ""} q={q} session={session}
              diskIsNewSide={current?.scope !== "branch" || !current.dirty.has(f.file)}
              collapsed={collapsed.has(f.file)} viewed={isViewed(f.file)}
              onToggle={() => toggleFile(f.file)} onViewed={() => toggleViewed(f.file)} onOpen={() => openInPane(f.file)} />
          ))}
          {current && current.untrackedLeft > 0 && (
            <div className="cg-loading">{fmt(current.untrackedLeft)} more new {current.untrackedLeft === 1 ? "file isn't" : "files aren't"} shown here.</div>
          )}
        </div>
        {listOpen && files.length > 0 && (
          <div className="cg-list scroll-subtle" role="list" aria-label="Changed files">
            {shown.map(f => {
              const { dir, name } = splitPath(f.file);
              return (
                <button key={f.file} type="button" role="listitem" className={`cg-list__row${activeFile === f.file ? " is-on" : ""}${isViewed(f.file) ? " is-viewed" : ""}`}
                  title={f.file} onClick={() => jumpTo(f.file)}>
                  <span className="cg-list__icon">{fileIcon(f.file)}</span>
                  <span className={`cg-list__name is-${f.status}`}>{name}</span>
                  {dir && <span className="cg-list__dir">{dir}</span>}
                  <span className="cg-list__counts">
                    {f.adds > 0 && <span className="pk-add">+{fmt(f.adds)}</span>}
                    {f.dels > 0 && <span className="pk-del">−{fmt(f.dels)}</span>}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

/* ─── One file ─── */
function FileSection({ file, cwd, q, diskIsNewSide, collapsed, viewed, onToggle, onViewed, onOpen, session }: {
  file: DiffFile; cwd: string; q: string; collapsed: boolean; viewed: boolean;
  /** the file on disk is the diff's new side, so its unchanged lines can be read from it */
  diskIsNewSide: boolean;
  onToggle: () => void; onViewed: () => void; onOpen: () => void;
  /** a server session's id: the file is read on its server */
  session?: string;
}) {
  const { dir, name } = splitPath(file.file);
  const path = `${cwd.replace(/[\\/]+$/, "")}/${file.file}`;
  const lang = langFromPath(file.file);
  const isDark = typeof document !== "undefined" && document.documentElement.classList.contains("dark");

  // highlight each side on its own, so a token that spans lines keeps its colour
  const sides = useMemo(() => {
    const neu: string[] = [], old: string[] = [];
    for (const h of file.hunks) for (const l of h.lines) {
      if (l.kind !== "del") neu.push(l.text);
      if (l.kind !== "add") old.push(l.text);
    }
    return { neu, old };
  }, [file]);
  const [hl, setHl] = useState<{ neu: string[] | null; old: string[] | null }>({ neu: null, old: null });
  useEffect(() => {
    if (collapsed || q) return;
    let off = false;
    Promise.all([highlightLines(sides.neu.join("\n"), lang, isDark), highlightLines(sides.old.join("\n"), lang, isDark)])
      .then(([neu, old]) => { if (!off) setHl({ neu, old }); });
    return () => { off = true; };
  }, [sides, lang, isDark, collapsed, q]);

  // the whole file, read when the user opens an unchanged stretch; only while
  // it still matches the diff's new side, and read again for a new diff
  const [full, setFull] = useState<{ lines: string[]; hl: string[] | null } | null>(null);
  const [opened, setOpened] = useState<Set<number>>(() => new Set());
  const [tail, setTail] = useState(0);
  const [stale, setStale] = useState(false);
  const seen = useRef({ file, path });
  // counts the reads of the file: one that a new diff has overtaken answers
  // for a file that may have moved on, so it is dropped. The read on its way
  // serves every stretch asked for while it is out.
  const reads = useRef(0);
  const reading = useRef<{ n: number; run: Promise<typeof full> } | null>(null);
  useEffect(() => {
    if (seen.current.file === file && seen.current.path === path) return;
    seen.current = { file, path };
    reads.current++;
    setFull(null); setOpened(new Set()); setTail(0); setStale(false);
  }, [file, path]);
  const canExpand = diskIsNewSide && !stale;
  const needFull = useCallback(async () => {
    if (full || file.status === "deleted" || !diskIsNewSide) return full;
    if (reading.current?.n === reads.current) return reading.current.run;
    const n = ++reads.current;
    const run = (async () => {
      try {
        const r = await apiFile(path, session);
        if (n !== reads.current || r.content == null) return null;
        const lines = r.content.split("\n");
        // the diff's lines must sit where it says, or the file moved on since it
        // was read; git gives a CRLF working copy's lines without their "\r"
        const bare = (s: string | undefined) => s?.replace(/\r$/, "");
        if (file.hunks.some(h => h.lines.some(l => l.kind !== "del" && l.newN != null && bare(lines[l.newN - 1]) !== bare(l.text)))) { setStale(true); return null; }
        const got = { lines, hl: null as string[] | null };
        setFull(got);
        highlightLines(r.content, lang, isDark).then(h => setFull(f => (f?.lines === lines ? { lines, hl: h } : f)));
        return got;
      } finally {
        // a read that failed can be tried again
        if (reading.current?.n === n) reading.current = null;
      }
    })();
    reading.current = { n, run };
    return run;
  }, [full, file, diskIsNewSide, path, lang, isDark, session]);
  const openGap = async (i: number) => { if (await needFull()) setOpened(prev => new Set(prev).add(i)); };
  const showMore = async () => { if (await needFull()) setTail(t => t + 40); };
  const noExpandWhy = !diskIsNewSide
    ? "The file has uncommitted edits, so the branch's version of these lines can't be shown"
    : "The file changed since these changes were read: refresh to show these lines";

  const hlFor = (() => {
    let ni = 0, oi = 0;
    const map = new Map<DiffLine, string | undefined>();
    for (const h of file.hunks) for (const l of h.lines) {
      if (l.kind === "del") map.set(l, hl.old?.[oi++]);
      else { map.set(l, hl.neu?.[ni++]); if (l.kind === "ctx") oi++; }
    }
    return map;
  })();

  // the unchanged stretch before hunk i (new-side numbers), and the old/new offset there
  const gapBefore = (i: number) => {
    const h = file.hunks[i]!;
    const prev = file.hunks[i - 1];
    const from = prev ? prev.newStart + prev.newCount : 1;
    const to = h.newStart - 1;
    return { from, to, count: Math.max(0, to - from + 1), offset: h.oldStart - h.newStart };
  };
  const last = file.hunks[file.hunks.length - 1];
  const tailFrom = last ? last.newStart + last.newCount : 1;
  const tailOffset = last ? last.oldStart + last.oldCount - tailFrom : 0;
  const tailLeft = full ? Math.max(0, full.lines.length - (tailFrom - 1) - (full.lines[full.lines.length - 1] === "" ? 1 : 0)) : null;

  const Gap = ({ i }: { i: number }) => {
    const g = gapBefore(i);
    if (g.count <= 0) return null;
    if (opened.has(i) && full) {
      return <>{Array.from({ length: g.count }, (_, k) => {
        const n = g.from + k;
        return <Line key={`g${i}-${n}`} kind="ctx" oldN={n + g.offset} newN={n} text={full.lines[n - 1] ?? ""} html={full.hl?.[n - 1]} q={q} />;
      })}</>;
    }
    return (
      <button type="button" className="cg-gap" onClick={() => void openGap(i)} disabled={!canExpand} title={canExpand ? "Show these lines" : noExpandWhy}>
        <ChevronUp size={13} />
        <span className="cg-gap__count">{fmt(g.count)} unmodified {g.count === 1 ? "line" : "lines"}</span>
        {file.hunks[i]!.context && <span className="cg-gap__ctx pk-mono">{file.hunks[i]!.context}</span>}
      </button>
    );
  };

  return (
    <section className={`cg-file${viewed ? " is-viewed" : ""}`} data-file={file.file}>
      <div className="cg-file__head" role="button" tabIndex={0} aria-expanded={!collapsed} title={file.file}
        onClick={onToggle} onKeyDown={e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onToggle(); } }}>
        <ChevronRight size={14} className={`cg-file__chev${collapsed ? "" : " is-open"}`} />
        <span className="cg-file__icon">{fileIcon(file.file)}</span>
        <span className={`cg-file__name is-${file.status}`}><Marked text={name} q={q} /></span>
        {dir && <span className="cg-file__dir">{dir}</span>}
        <span className="cg-file__gap" />
        <span className="cg-file__counts pk-mono">
          {file.adds > 0 && <span className="pk-add">+{fmt(file.adds)}</span>}
          {file.dels > 0 && <span className="pk-del">−{fmt(file.dels)}</span>}
        </span>
        <button type="button" className={`pk-btn cg-file__viewed${viewed ? " is-on" : ""}`} title={viewed ? "Viewed" : "Mark as viewed"} aria-pressed={viewed}
          onClick={e => { e.stopPropagation(); onViewed(); }}>
          {viewed ? <CheckCircle2 size={15} /> : <Circle size={15} />}
        </button>
        {file.status !== "deleted" && (
          <button type="button" className="pk-btn" title="Open file" aria-label="Open file" onClick={e => { e.stopPropagation(); onOpen(); }}>
            <ArrowUpRight size={15} />
          </button>
        )}
        <MenuButton title="File" icon={<MoreHorizontal size={15} />} items={[
          ...(file.status !== "deleted" ? [{ label: "Open file", run: onOpen }] : []),
          { label: "Copy path", run: () => void navigator.clipboard.writeText(path) },
          { label: "Copy relative path", run: () => void navigator.clipboard.writeText(file.file) },
          // a server's file isn't on this machine
          ...(file.status !== "deleted" && !session ? [{ label: "Show in Finder", run: () => void window.electronAPI?.showItemInFolder?.(path) }] : []),
          "sep" as const,
          { label: viewed ? "Mark as not viewed" : "Mark as viewed", run: onViewed },
          { label: collapsed ? "Expand" : "Collapse", run: onToggle },
        ]} />
      </div>

      <Collapse open={!collapsed}>
        <div className="cg-code pk-mono">
          {file.binary && <div className="cg-note">Binary file — no line changes to show.</div>}
          {!file.binary && file.hunks.length === 0 && <div className="cg-note">{file.status === "renamed" ? "Renamed, with no changes inside." : "No line changes."}</div>}
          {file.hunks.map((h, i) => (
            <div key={i} className="cg-hunk">
              <Gap i={i} />
              {h.lines.map((l, k) => <Line key={k} kind={l.kind} oldN={l.oldN} newN={l.newN} text={l.text} html={q ? undefined : hlFor.get(l)} q={q} />)}
            </div>
          ))}
          {full && tail > 0 && Array.from({ length: Math.min(tail, tailLeft ?? 0) }, (_, k) => {
            const n = tailFrom + k;
            return <Line key={`t${n}`} kind="ctx" oldN={n + tailOffset} newN={n} text={full.lines[n - 1] ?? ""} html={full.hl?.[n - 1]} q={q} />;
          })}
          {canExpand && file.hunks.length > 0 && file.status !== "deleted" && file.status !== "added" && (tailLeft == null || tail < tailLeft) && (
            <button type="button" className="cg-more" onClick={() => void showMore()}>
              <ChevronDown size={13} /> Show more lines
            </button>
          )}
        </div>
      </Collapse>
    </section>
  );
}

function Line({ kind, oldN, newN, text, html, q }: { kind: DiffLine["kind"]; oldN?: number; newN?: number; text: string; html?: string; q: string }) {
  return (
    <div className={`cg-ln is-${kind}`}>
      <span className="cg-ln__n">{kind === "add" ? "" : oldN ?? ""}</span>
      <span className="cg-ln__n">{kind === "del" ? "" : newN ?? ""}</span>
      {html != null && !q
        ? <span className="cg-ln__t" dangerouslySetInnerHTML={{ __html: html || " " }} />
        : <span className="cg-ln__t"><Marked text={text || " "} q={q} /></span>}
    </div>
  );
}
