/**
 * The Files pane: the active folder's tree with a filter; picking a file
 * opens it in the File pane. Right-clicking an entry (or the tree's empty
 * space) offers new files and folders, rename and delete
 * (`file-tree-actions`), here or in a server session's folder.
 */
import { useState, useEffect, useRef, useContext } from "react";
import { ChevronRight, RefreshCw, X, Search, FileCode, Folder, FilePlus, FolderPlus } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { MONO, SANS } from "@/components/workspace/typography";
import { useRunServer } from "@/components/workspace/use-run-server";
import { apiDir, entriesEqual, type FsEntry, sortEntries } from "./fs-api";
import { FileTreeActionsContext, useFileTreeActions } from "./file-tree-actions";
import { TermActionBtn } from "./terminal-view";

/* ══════════════════════════════════════════════════════════
   FilesView — project file tree.

   Header mirrors TerminalView / DiffView (44px, picker + close
   buttons on the right). Body is a lazy file-tree: each folder is
   rendered collapsed by default and only fetches its children
   when the user expands it. Filter input at the top narrows the
   visible set by name (subset match — typing "ts" surfaces every
   .ts file in expanded folders).

   Rooted at the active session's worktree_path → project_path,
   matching how Terminal / Diff resolve their cwd. A session that runs
   on a server is rooted at its folder there, and every listing names
   the session so the backend reads that server.
   ══════════════════════════════════════════════════════════ */
export function FilesView() {
  const requestClose = useContext(PaneCloseContext);
  const _paneSid_cwd = usePaneSessionId();
  // Read BOTH paths so we can self-heal a broken worktree (effect
  // below). Two separate selectors — combining them into one selector
  // that returns a fresh object literal would re-fire on every
  // unrelated store update and tank the panel's render perf.
  const worktreePath = useAppStore(s => {
    const id = _paneSid_cwd ?? s.activeSessionId;
    if (!id) return undefined;
    return s.sessions.find(x => x.id === id)?.worktree_path || undefined;
  });
  const projectPath = useAppStore(s => {
    const id = _paneSid_cwd ?? s.activeSessionId;
    if (!id) return undefined;
    return s.sessions.find(x => x.id === id)?.project_path || undefined;
  });
  // A session on a server: its folder there, and the id its listings name.
  const server = useRunServer();
  const session = server?.sessionId;
  // A server session that names no saved server has no folder to list.
  const onServer = useAppStore(s => {
    const id = _paneSid_cwd ?? s.activeSessionId;
    return !!id && s.sessions.find(x => x.id === id)?.exec_mode === "ssh";
  });
  const preferred = server ? server.workdir || undefined : onServer ? undefined : worktreePath || projectPath;
  const [effectiveCwd, setEffectiveCwd] = useState<string | undefined>(preferred);

  // Reset to preferred whenever the active session changes.
  useEffect(() => { setEffectiveCwd(preferred); }, [preferred]);

  // Self-heal: if the preferred root lists empty AND project_path is
  // a different path, retry with project_path so the panel never
  // surfaces "(empty)" on a session that demonstrably has files.
  // A server session has no worktree here, so it skips this.
  useEffect(() => {
    if (onServer || !worktreePath || !projectPath || worktreePath === projectPath) return;
    let cancelled = false;
    apiDir(worktreePath).then(res => {
      if (cancelled) return;
      if (res.length === 0) setEffectiveCwd(projectPath);
    });
    return () => { cancelled = true; };
  }, [onServer, worktreePath, projectPath]);

  const activeCwd = effectiveCwd;

  const [filter, setFilter] = useState("");
  // Manual refresh — bumps the key passed to FileTreeNode which
  // forces a fresh apiDir call. Saves the user from a stuck "Loading…"
  // if a fetch races a drag-reorder or a network blip.
  const [refreshKey, setRefreshKey] = useState(0);
  // The file actions name the pane's session wherever it runs: the backend
  // keeps them inside its folders, here or on its server.
  const actionSession = useAppStore(s => _paneSid_cwd ?? s.activeSessionId) ?? undefined;
  const actions = useFileTreeActions(activeCwd, actionSession);
  const rootTarget = activeCwd
    ? { path: activeCwd, name: activeCwd, type: "folder" as const, root: true }
    : null;

  return (
    <FileTreeActionsContext.Provider value={actions.context}>
    <div style={{
      display: "flex", flexDirection: "column",
      height: "100%", minHeight: 0,
      background: "var(--sidebar)",
    }}>
      {/* ── Header ── */}
      <div style={{
        height: 44, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 8px 2px 8px",
        gap: 4,
      }}>
        <span data-pane-handle="true" style={{
          flex: 1, fontSize: 12.5, fontWeight: 600, color: "#e6e6e6",
          letterSpacing: 0.1, cursor: "grab",
        }}>Files</span>
        {activeCwd && (
          <>
            <TermActionBtn title="New file" onClick={() => actions.newIn(activeCwd, false)}>
              <FilePlus size={13} />
            </TermActionBtn>
            <TermActionBtn title="New folder" onClick={() => actions.newIn(activeCwd, true)}>
              <FolderPlus size={13} />
            </TermActionBtn>
          </>
        )}
        <TermActionBtn title="Refresh" onClick={() => setRefreshKey(k => k + 1)}>
          <RefreshCw size={13} />
        </TermActionBtn>
        <TermActionBtn title="Close files pane" onClick={() => requestClose?.("files")}>
          <X size={13} />
        </TermActionBtn>
      </div>

      {/* ── Filter input — full-width, focus-ringed, with a visible
          shortcut hint. Uses the global focus class so the same
          purple ring used by the PR dialog inputs lights up here
          for visual consistency. */}
      <div style={{
        flexShrink: 0,
        padding: "0 10px 10px",
      }}>
        <FilterInput value={filter} onChange={setFilter} />
      </div>

      {/* ── Tree body ── */}
      <div
        className="scroll-subtle"
        onContextMenu={rootTarget ? (e) => actions.context.openMenu(e, rootTarget) : undefined}
        style={{
          flex: 1, minHeight: 0, overflowY: "auto",
          padding: "0 4px 8px",
        }}
      >
        {!activeCwd ? (
          <div style={{
            display: "flex", flexDirection: "column",
            alignItems: "center", justifyContent: "center",
            gap: 8, padding: "60px 20px",
            color: "#9a9a9a",
          }}>
            <Folder size={20} color="#5a5a5a" />
            <span style={{ fontSize: 12.5, fontWeight: 600, color: "#c8c8c8", fontFamily: SANS }}>
              No active project
            </span>
            <span style={{ fontSize: 11.5, color: "#7a7a7a", fontFamily: SANS, textAlign: "center" }}>
              Open a session to browse its files.
            </span>
          </div>
        ) : (
          <FileTreeNode path={activeCwd} depth={0} filter={filter} refreshKey={refreshKey} session={session} />
        )}
      </div>
      {actions.ui}
    </div>
    </FileTreeActionsContext.Provider>
  );
}

/* Search input shared by FilesView (and reusable for any future
   pane that needs a filter). Focus state lifts the ring color to
   the project's purple accent so it reads as "active". The ⌘F-style
   keyboard hint quietly tucks into the right edge — present until
   the user types, then replaced by the clear-button. */
function FilterInput({
  value, onChange,
}: { value: string; onChange: (v: string) => void }) {
  const [focused, setFocused] = useState(false);
  return (
    <div style={{
      display: "flex", alignItems: "center", gap: 6,
      padding: "4px 8px",
      background: focused ? "var(--c-srf)" : "var(--c-srf2)",
      border: focused
        ? "1px solid var(--c-brd2)"
        : "1px solid var(--c-brd)",
      borderRadius: 6,
      transition: "background 0.12s, border-color 0.12s",
    }}>
      <Search size={11} color={focused ? "var(--c-fg)" : "var(--c-dim)"} style={{ flexShrink: 0 }} />
      <input
        value={value}
        onChange={e => onChange(e.target.value)}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        placeholder="Filter files… (?text to search contents)"
        spellCheck={false}
        style={{
          flex: 1, minWidth: 0,
          background: "transparent", border: "none", outline: "none",
          color: "#d4d4d4", fontSize: 11.5, fontFamily: SANS,
          fontWeight: 400,
        }}
      />
      {value ? (
        <button
          onClick={() => onChange("")}
          title="Clear"
          style={{
            display: "inline-flex", alignItems: "center", justifyContent: "center",
            width: 16, height: 16, borderRadius: 4,
            background: "rgba(255,255,255,0.06)",
            border: "none", outline: "none",
            color: "#9a9a9a", cursor: "pointer",
            transition: "color 0.1s, background 0.1s",
            flexShrink: 0,
          }}
          onMouseEnter={e => { e.currentTarget.style.background = "rgba(255,255,255,0.12)"; e.currentTarget.style.color = "#e6e6e6"; }}
          onMouseLeave={e => { e.currentTarget.style.background = "rgba(255,255,255,0.06)"; e.currentTarget.style.color = "#9a9a9a"; }}
        >
          <X size={10} />
        </button>
      ) : (
        <span style={{
          fontSize: 10, color: "#5a5a5a",
          fontFamily: MONO, padding: "1px 5px",
          border: "1px solid var(--c-brd)", borderRadius: 3,
          flexShrink: 0,
        }}>{formatShortcut(["Mod", "F"])}</span>
      )}
    </div>
  );
}

/* Lazy tree node — fetches children only when first opened. The
   root node mounts open=true so the project's top level is visible
   at first paint. Cache lives on the node's local state, so when
   the user collapses + reopens a folder we re-render without
   re-fetching, but a full pane unmount drops the cache (matching
   the user's expectation of a fresh tree on reopen). */
function FileTreeNode({
  path, depth, filter, refreshKey, session,
}: {
  path: string;
  depth: number;
  filter: string;
  refreshKey?: number;
  /** A server session's id: its listings are read on its server. */
  session?: string;
}) {
  const [entries, setEntries] = useState<FsEntry[] | null>(null);
  const [loading, setLoading] = useState(true);
  // Bumps after a file action, so every open folder lists again.
  const actionVersion = useContext(FileTreeActionsContext)?.version ?? 0;

  // Fetch via a request-id ref so out-of-order responses can't
  // overwrite a newer one. Earlier we used a `cancelled` boolean +
  // strict-mode double-mount + drag re-renders sometimes left the
  // tree stuck on "Loading…" because the pre-cleanup fetch came
  // back AFTER cleanup had cancelled it but BEFORE the next mount
  // had a chance to run a fresh fetch. The ref-based version always
  // accepts the LATEST request and ignores stale ones.
  const reqIdRef = useRef(0);
  // First load + manual refresh — trigger the loading spinner.
  useEffect(() => {
    const myId = ++reqIdRef.current;
    setLoading(true);
    apiDir(path, session).then(res => {
      if (myId !== reqIdRef.current) return;
      // null: the backend couldn't reach the server. Keep what shows (the
      // pane's gate says why) rather than an "(empty)" folder.
      if (res !== null) setEntries(sortEntries(res));
      setLoading(false);
    });
  }, [path, refreshKey, session, actionVersion]);

  // ── Background poll ──
  // Only open folders are mounted (collapsed folders unmount their
  // children), so each visible level polls itself every 4 s and we
  // never poll branches the user can't see. Diff-then-set keeps
  // unchanged trees from triggering re-renders / Loading flickers.
  // On a server each poll costs two ssh round trips, so it runs every
  // 10 s there.
  useEffect(() => {
    const id = window.setInterval(() => {
      const myId = ++reqIdRef.current;
      apiDir(path, session).then(res => {
        if (myId !== reqIdRef.current) return;
        // The poll can take the first load's place (its id is newer), so it
        // ends the loading too: the first answer would be dropped as stale
        // and leave "Loading…" up for good.
        setLoading(false);
        if (res === null) return;
        const sorted = sortEntries(res);
        setEntries(prev => entriesEqual(prev, sorted) ? prev : sorted);
      });
    }, session ? 10_000 : 4_000);
    return () => window.clearInterval(id);
  }, [path, session]);

  const lowerFilter = filter.toLowerCase();
  const matchesFilter = (name: string) =>
    !lowerFilter || name.toLowerCase().includes(lowerFilter);

  const visible = entries?.filter(e => {
    if (!lowerFilter) return true;
    if (e.type === "folder") return true; // always show folders so user can drill
    return matchesFilter(e.name);
  }) ?? null;

  return (
    <>
      {(visible ?? []).map(e => (
        e.type === "folder"
          ? <FolderRow key={e.path} entry={e} depth={depth} filter={filter} session={session} />
          : <FileRow key={e.path} entry={e} depth={depth} dim={!matchesFilter(e.name)} session={session} />
      ))}
      {loading && (
        <div style={{
          padding: `2px 6px 2px ${depth * 12 + 24}px`,
          fontSize: 11, color: "#7a7a7a", fontFamily: SANS,
        }}>Loading…</div>
      )}
      {!loading && entries !== null && entries.length === 0 && (
        <div style={{
          padding: `2px 6px 2px ${depth * 12 + 24}px`,
          fontSize: 11, color: "#7a7a7a", fontFamily: SANS, fontStyle: "italic",
        }}>(empty)</div>
      )}
    </>
  );
}

function FolderRow({ entry, depth, filter, session }: {
  entry: FsEntry; depth: number; filter: string; session?: string;
}) {
  const [open, setOpen] = useState(false);
  const actions = useContext(FileTreeActionsContext);
  return (
    <>
      <div
        onClick={() => setOpen(o => !o)}
        onContextMenu={(e) => actions?.openMenu(e, { path: entry.path, name: entry.name, type: "folder" })}
        title={entry.path}
        style={{
          display: "flex", alignItems: "center", gap: 6,
          padding: "3px 8px",
          paddingLeft: depth * 14 + 8,
          height: 24,
          cursor: "pointer",
          fontSize: 12.5, fontFamily: SANS, fontWeight: 400,
          color: "#d8d8d8",
          borderRadius: 5,
          userSelect: "none",
        }}
        onMouseEnter={e => { (e.currentTarget as HTMLElement).style.background = "rgba(255,255,255,0.05)"; }}
        onMouseLeave={e => { (e.currentTarget as HTMLElement).style.background = "transparent"; }}
      >
        {/* Reference matches the Cursor / minimal-tree look the user
            pinned: just a chevron, no folder icon. The chevron's
            rotation is the only visual marker for collapsed/open. */}
        <ChevronRight
          size={11}
          color="#8D8D8D"
          style={{
            transform: open ? "rotate(90deg)" : "rotate(0deg)",
            transition: "transform 0.14s",
            flexShrink: 0,
          }}
        />
        <span style={{
          flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>{entry.name}</span>
      </div>
      {open && <FileTreeNode path={entry.path} depth={depth + 1} filter={filter} session={session} />}
    </>
  );
}

function FileRow({ entry, depth, dim, session }: {
  entry: FsEntry; depth: number; dim?: boolean; session?: string;
}) {
  const openFile = useAppStore(s => s.openFile);
  // The file is this pane's session's: on its server for a server session.
  const paneSid = usePaneSessionId();
  const openFilePath = useAppStore(s => s.openFilePath);
  const active = openFilePath === entry.path;
  const actions = useContext(FileTreeActionsContext);
  // Each file gets a small `</>` code icon — the only visual icon
  // in the tree, picked to match the Cursor reference exactly.
  // Folder rows don't carry an icon (just a chevron) so files read
  // as the "leaf nodes" without ambiguity.
  return (
    <div
      title={entry.path}
      onClick={() => openFile(entry.path, session ?? paneSid ?? undefined)}
      onContextMenu={(e) => actions?.openMenu(e, { path: entry.path, name: entry.name, type: "file" })}
      style={{
        display: "flex", alignItems: "center", gap: 6,
        padding: "3px 8px",
        paddingLeft: depth * 14 + 25,
        height: 24,
        cursor: "pointer",
        fontSize: 12.5, fontFamily: SANS,
        color: dim ? "#5a5a5a" : (active ? "#ffffff" : "#bdbdbd"),
        background: active ? "rgba(255,255,255,0.06)" : "transparent",
        opacity: dim ? 0.5 : 1,
        borderRadius: 5,
        userSelect: "none",
        fontWeight: 400,
      }}
      onMouseEnter={e => { if (!active) (e.currentTarget as HTMLElement).style.background = "rgba(255,255,255,0.05)"; }}
      onMouseLeave={e => { if (!active) (e.currentTarget as HTMLElement).style.background = "transparent"; }}
    >
      <FileCode size={12} color={active ? "#c0c0c0" : "#7a7a7a"} style={{ flexShrink: 0 }} />
      <span style={{
        flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
      }}>{entry.name}</span>
    </div>
  );
}
