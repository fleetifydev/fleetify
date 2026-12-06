/**
 * The workspace grid: open panes laid out in columns, each with its drag
 * handle, close and exit animation, and the router from a pane's view to
 * its component.
 */
import { useState, useEffect, useRef, useCallback, useMemo, createContext, useContext, type CSSProperties, type ReactNode } from "react";
import { X } from "lucide-react";
import { useAppStore, type WorkspaceView } from "@/stores/app-store";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { PreviewView } from "@/components/workspace/views/preview-view";
import { BrowserView } from "@/components/workspace/views/browser-view";
import { SANS } from "@/components/workspace/typography";
import { useRunServer, useSessionServer, type RunServer } from "@/components/workspace/use-run-server";
import { retryNote } from "@/components/remote/status";
import { connectServer, type ConnState } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { TermActionBtn, TerminalView } from "./terminal-view";
import { DiffView } from "./diff-view";
import { FilesView } from "./files-view";
import { FileView } from "./file-view";
import { MemoriesView } from "./memories-view";
import { AgentPaneView } from "./agent-pane";
import { TaskCardsWorkspace } from "./tasks-pane";

/* ══════════════════════════════════════════════════════════
   WorkspaceGrid — tiles 1-4 workspace views in a CSS grid.

   Layout map (matches the user's "fill, then below, then right,
   then below" cascade):

      1 view:        2 views:       3 views:        4 views:
     ┌───────┐      ┌───────┐      ┌───┬───┐       ┌───┬───┐
     │       │      │   A   │      │ A │   │       │ A │ B │
     │   A   │      ├───────┤      ├───┤ C │       ├───┼───┤
     │       │      │   B   │      │ B │   │       │ C │ D │
     └───────┘      └───────┘      └───┴───┘       └───┴───┘

   The "editor" view is empty space — when it's the only thing in
   the grid we render nothing so the panel stays a quiet card.
   ══════════════════════════════════════════════════════════ */
/* Width below which a 2-/3-/4-pane grid feels cramped. Drops to a
   single vertical stack so each pane keeps usable horizontal space.
   ~480 is the threshold where the average diff line starts wrapping
   awkwardly in a column-split. */
const NARROW_BREAKPOINT = 480;

/* Context that lets nested panes request a *delayed* close. The grid
   intercepts the request, marks the pane for exit animation, then
   calls the real removeWorkspaceView store action after the
   animation completes. Each view's X button consumes this instead
   of calling removeWorkspaceView directly so closing reads as the
   inverse of opening (sliding out vs sliding in). */
// PaneCloseContext now lives in ./pane-close-context so views extracted into
// views/ can consume it without importing this file (a circular import).
const RightmostPaneContext = createContext<WorkspaceView | null>(null);
const CurrentPaneContext   = createContext<WorkspaceView | null>(null);
const PANE_EXIT_DURATION_MS = 200;

/* Assigns views to columns. Two rows max per column keeps panes
   legible; the rightmost column gets a single pane when count is odd. */
function buildColumns(views: WorkspaceView[]): WorkspaceView[][] {
  const n = views.length;
  if (n <= 2) return [views.slice()];
  if (n === 3) return [views.slice(0, 2), views.slice(2, 3)];
  if (n === 4) return [views.slice(0, 2), views.slice(2, 4)];
  if (n === 5) return [views.slice(0, 2), views.slice(2, 4), views.slice(4, 5)];
  return [views.slice(0, 2), views.slice(2, 4), views.slice(4, 6)];
}

export function WorkspaceGrid({ views }: { views: WorkspaceView[] }) {
  const reorderWorkspaceView = useAppStore(s => s.reorderWorkspaceView);
  const removeWorkspaceView  = useAppStore(s => s.removeWorkspaceView);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const colRefs = useRef<(HTMLDivElement | null)[]>([]);
  const [width, setWidth] = useState<number>(0);
  const [dragOver, setDragOver] = useState<WorkspaceView | null>(null);
  const [dragging, setDragging] = useState<WorkspaceView | null>(null);
  const [closing, setClosing] = useState<Set<WorkspaceView>>(() => new Set());

  const requestClose = useCallback((v: WorkspaceView) => {
    setClosing(prev => {
      if (prev.has(v)) return prev;
      const next = new Set(prev); next.add(v); return next;
    });
    window.setTimeout(() => {
      removeWorkspaceView(v);
      setClosing(prev => {
        if (!prev.has(v)) return prev;
        const next = new Set(prev); next.delete(v); return next;
      });
    }, PANE_EXIT_DURATION_MS);
  }, [removeWorkspaceView]);

  const columns = useMemo(() => buildColumns(views), [views]);
  const numCols = columns.length;

  // Per-column widths (flex ratios). Reset to equal when column count changes.
  const [colWidths, setColWidths] = useState<number[]>(() => Array(numCols).fill(1));
  useEffect(() => {
    setColWidths(prev => prev.length === numCols ? prev : Array(numCols).fill(1));
  }, [numCols]);

  // Per-column row flex weights: rowSplits[colIdx][rowIdx] = weight of that row
  // (default 1 = equal). Generalised from a single 2-row split so ANY number of
  // stacked panes (incl. the narrow single-column layout) gets a gap + a
  // draggable divider between every adjacent pair.
  const [rowSplits, setRowSplits] = useState<number[][]>([]);

  useEffect(() => {
    if (!containerRef.current) return;
    const el = containerRef.current;
    const ro = new ResizeObserver(entries => {
      const e = entries[0]; if (e) setWidth(e.contentRect.width);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  if (views.length === 0) {
    // Friendly placeholder. Previously returned null → opening the
    // right sidebar with no view selected painted a totally blank
    // pane and looked broken. The chat header's panel-picker menu
    // (Files / Terminal / Diff / …) is the way back.
    return (
      <div style={{
        height: "100%",
        display: "flex", flexDirection: "column",
        alignItems: "center", justifyContent: "center",
        gap: 8, padding: "40px 24px",
        color: "var(--c-dim)",
        textAlign: "center",
      }}>
        <span style={{
          fontSize: 12.5, fontWeight: 600, color: "var(--c-med)",
        }}>
          Nothing open
        </span>
        <span style={{ fontSize: 11.5, color: "var(--c-ghost)", maxWidth: 260 }}>
          Use the panel menu in the chat header to open Files, Terminal, Diff, or another view.
        </span>
      </div>
    );
  }
  const narrow = width > 0 && width < NARROW_BREAKPOINT;
  const effectiveCols = narrow ? [views.slice()] : columns;

  // ── Resize drag handlers ──────────────────────────────────────────────────
  // Column: only the two flanking columns move; all others stay fixed.
  const startColResize = (colIdx: number, e: React.MouseEvent) => {
    e.preventDefault();
    const container = containerRef.current;
    if (!container) return;
    const totalWidth = container.getBoundingClientRect().width;
    const startX = e.clientX;
    const startWidths = [...colWidths];
    const onMove = (mv: MouseEvent) => {
      const delta = (mv.clientX - startX) / totalWidth;
      const a = Math.max(0.12, (startWidths[colIdx] ?? 1) + delta);
      const b = Math.max(0.12, (startWidths[colIdx + 1] ?? 1) - delta);
      const newWidths = [...startWidths];
      newWidths[colIdx] = a;
      newWidths[colIdx + 1] = b;
      setColWidths(newWidths);
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp, { once: true });
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
  };

  // Row: drag the divider above `rowIdx` to redistribute height between that
  // row and the one above it; the column's other rows stay fixed. Works for any
  // row count (weights are relative, so only the two adjacent panes change).
  const startRowResize = (colIdx: number, rowIdx: number, rowCount: number, e: React.MouseEvent) => {
    e.preventDefault();
    const col = colRefs.current[colIdx];
    if (!col || rowIdx < 1) return;
    const totalHeight = col.getBoundingClientRect().height;
    const startY = e.clientY;
    const seed = rowSplits[colIdx];
    const startWeights =
      seed && seed.length === rowCount ? [...seed] : Array(rowCount).fill(1);
    const totalFlex = startWeights.reduce((s, x) => s + x, 0) || rowCount;
    const a0 = startWeights[rowIdx - 1];
    const b0 = startWeights[rowIdx];
    const pair = a0 + b0;
    const min = totalFlex * 0.08; // each pane keeps ≥8% of the column
    const onMove = (mv: MouseEvent) => {
      // Pixel delta → weight delta (height = weight / totalFlex * totalHeight).
      const dW = ((mv.clientY - startY) / totalHeight) * totalFlex;
      let a = a0 + dW;
      let b = b0 - dW;
      if (a < min) { a = min; b = pair - min; }
      if (b < min) { b = min; a = pair - min; }
      setRowSplits(prev => {
        const next = prev.map(c => [...c]);
        while (next.length <= colIdx) next.push([]);
        const cur = next[colIdx] ?? [];
        const w = cur.length === rowCount ? [...cur] : Array(rowCount).fill(1);
        w[rowIdx - 1] = a;
        w[rowIdx] = b;
        next[colIdx] = w;
        return next;
      });
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp, { once: true });
    document.body.style.cursor = "row-resize";
    document.body.style.userSelect = "none";
  };
  // ─────────────────────────────────────────────────────────────────────────

  const handleStyle = (axis: "col" | "row"): React.CSSProperties => ({
    flexShrink: 0,
    ...(axis === "col" ? { width: 8 } : { height: 8 }),
    cursor: axis === "col" ? "col-resize" : "row-resize",
    background: "transparent",
    borderRadius: 4,
    zIndex: 5,
    transition: "background 0.1s",
  });

  const items: React.ReactNode[] = [];
  effectiveCols.forEach((col, ci) => {
    if (ci > 0 && !narrow) {
      items.push(
        <div
          key={`ch-${ci}`}
          style={handleStyle("col")}
          onMouseDown={(e) => startColResize(ci - 1, e)}
          onMouseEnter={e => { e.currentTarget.style.background = "rgba(167,139,250,0.18)"; }}
          onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
        />
      );
    }

    const colRows: React.ReactNode[] = [];
    col.forEach((v, ri) => {
      // Draggable divider above every row after the first — gives both the gap
      // between stacked panes AND the resize affordance, for any pane count.
      if (ri > 0) {
        colRows.push(
          <div
            key={`rh-${ci}-${ri}`}
            style={handleStyle("row")}
            onMouseDown={(e) => startRowResize(ci, ri, col.length, e)}
            onMouseEnter={e => { e.currentTarget.style.background = "rgba(167,139,250,0.18)"; }}
            onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
          />
        );
      }

      const weights = rowSplits[ci];
      const flexVal =
        weights && weights.length === col.length ? (weights[ri] ?? 1) : 1;

      colRows.push(
        <div
          key={v}
          data-pane={v}
          style={{
            position: "relative",
            flex: flexVal,
            minHeight: 0, minWidth: 0,
            background: "var(--sidebar)",
            border: dragOver === v
              ? "1px solid rgba(167,139,250,0.65)"
              : "1px solid var(--c-brd)",
            borderRadius: 10,
            display: "flex", flexDirection: "column",
            overflow: "hidden",
            animation: closing.has(v)
              ? `fleet-pane-out ${PANE_EXIT_DURATION_MS}ms cubic-bezier(0.4, 0, 1, 1) forwards`
              : "fleet-pane-in 0.22s cubic-bezier(0.22, 1, 0.36, 1) both",
            boxShadow: dragOver === v
              ? "0 0 0 3px rgba(167,139,250,0.18), 0 4px 14px rgba(0,0,0,0.20)"
              : "0 1px 2px rgba(0,0,0,0.30), 0 4px 12px rgba(0,0,0,0.18)",
            opacity: dragging === v ? 0.4 : 1,
            transition: "border-color 0.12s, box-shadow 0.12s, opacity 0.12s",
            pointerEvents: closing.has(v) ? "none" : "auto",
          }}
          onDragOver={(e) => {
            if (!e.dataTransfer.types.includes("application/fleet-pane")) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = "move";
            if (dragOver !== v) setDragOver(v);
          }}
          onDragLeave={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null))
              setDragOver(prev => prev === v ? null : prev);
          }}
          onDrop={(e) => {
            e.preventDefault();
            const from = e.dataTransfer.getData("application/fleet-pane") as WorkspaceView;
            setDragOver(null); setDragging(null);
            if (from && from !== v) reorderWorkspaceView(from, v);
          }}
        >
          <CurrentPaneContext.Provider value={v}>
            <DraggableHandleScope
              view={v}
              onDragStart={setDragging}
              onDragEnd={() => { setDragging(null); setDragOver(null); }}
            >
              <WorkspacePane view={v} />
            </DraggableHandleScope>
          </CurrentPaneContext.Provider>
        </div>
      );
    });

    items.push(
      <div
        key={`col-${ci}`}
        ref={el => { colRefs.current[ci] = el; }}
        style={{
          display: "flex", flexDirection: "column",
          flex: narrow ? 1 : colWidths[ci],
          minWidth: 0, minHeight: 0,
        }}
      >
        {colRows}
      </div>
    );
  });

  const lastCol = effectiveCols[effectiveCols.length - 1] ?? [];
  const rightmostView = lastCol[lastCol.length - 1] ?? null;

  return (
    <PaneCloseContext.Provider value={requestClose}>
      <RightmostPaneContext.Provider value={rightmostView}>
        <div
          ref={containerRef}
          style={{
            flex: 1, minHeight: 0,
            display: "flex",
            flexDirection: narrow ? "column" : "row",
            padding: 0,
            background: "transparent",
          }}
        >
          {items}
        </div>
      </RightmostPaneContext.Provider>
    </PaneCloseContext.Provider>
  );
}

/* DraggableHandleScope — wraps a pane in a drag-source surface that
   activates ONLY when the user grabs from a child marked with
   data-pane-handle="true" (the pane header label). Without that
   gate, dragging from inside an editor or terminal would yank the
   whole pane around — annoying. With the gate, the rest of the
   pane behaves normally and the user has a clear visual handle. */
function DraggableHandleScope({
  view, children, onDragStart, onDragEnd,
}: {
  view: WorkspaceView;
  children: React.ReactNode;
  onDragStart: (v: WorkspaceView) => void;
  onDragEnd: () => void;
}) {
  // We bind drag handlers on a child wrapper. To detect "did this
  // start from a handle", we listen for mousedown bubbling up and
  // toggle `draggable` only when the source qualifies.
  const wrapRef = useRef<HTMLDivElement>(null);
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as HTMLElement | null;
      if (t && t.closest('[data-pane-handle="true"]')) setArmed(true);
      else setArmed(false);
    };
    el.addEventListener("mousedown", onDown);
    return () => el.removeEventListener("mousedown", onDown);
  }, []);

  return (
    <div
      ref={wrapRef}
      draggable={armed}
      style={{ height: "100%", display: "flex", flexDirection: "column", minHeight: 0 }}
      onDragStart={(e) => {
        if (!armed) { e.preventDefault(); return; }
        e.dataTransfer.setData("application/fleet-pane", view);
        e.dataTransfer.effectAllowed = "move";
        onDragStart(view);
      }}
      onDragEnd={() => { setArmed(false); onDragEnd(); }}
    >
      {children}
    </div>
  );
}


/* Routes a single view id to its renderer. Each renderer is
   responsible for its own header (TerminalView / DiffView already
   have one); placeholder views get a tiny empty-card with a close
   button so the user can still remove them from the grid. A session
   that runs on a server has its files there: the Files and Diff panes
   read them through its connection, and the File pane reads on the
   machine of the session that opened the file. Each is gated on that
   connection being up. */
function WorkspacePane({ view }: { view: WorkspaceView }) {
  const runServer = useRunServer();
  const fileServer = useSessionServer(useAppStore(s => s.openFileSessionId));
  if (runServer && view === "diff")  return <ServerPaneGate view={view} server={runServer}><DiffView /></ServerPaneGate>;
  if (runServer && view === "files") return <ServerPaneGate view={view} server={runServer}><FilesView /></ServerPaneGate>;
  if (fileServer && view === "file") return <ServerPaneGate view={view} server={fileServer}><FileView /></ServerPaneGate>;
  if (view === "terminal")  return <TerminalView />;
  if (view === "browser")   return <BrowserView />;
  if (view === "diff")      return <DiffView />;
  if (view === "files")     return <FilesView />;
  if (view === "file")      return <FileView />;
  if (view === "tasks")     return <TasksPaneRouter />;
  if (view === "memories")  return <MemoriesView />;
  if (view === "process")   return <ProcessPaneRouter />;
  if (view === "preview")   return <PreviewView />;
  // editor — placeholder until it has a real implementation. We still
  // render the chrome so the user can close the slot.
  return <PlaceholderView view={view} />;
}

/* Each agent-driven workspace (process / tasks) reads from the
 * pane's chat session. The pane-context hook gives us the right
 * session id whether the user is in a single-session layout or a
 * split-pane grid. Wrapping in a tiny router keeps the renderer
 * switch above declarative. */
function ProcessPaneRouter() {
  const sid = usePaneSessionId();
  return <AgentPaneView sessionId={sid} />;
}
function TasksPaneRouter() {
  // Tasks pane = card list of dispatched sub-agent tasks.
  const sid = usePaneSessionId();
  return <TaskCardsWorkspace sessionId={sid} />;
}


const DISCONNECTED: ConnState = { kind: "disconnected" };

/* A pane that reads a server session's files: the pane while the
   connection is up, else the connection's state and the button that
   fixes it. It never connects on its own. When the connection comes
   back, the pane mounts again and reads fresh. */
function ServerPaneGate({ view, server, children }: { view: WorkspaceView; server: RunServer; children: ReactNode }) {
  const id = server.connectionId;
  const live = useRemoteStore(s => s.connections.find(c => c.id === id));
  const state = useRemoteStore(s => s.states[id]) ?? live?.state ?? DISCONNECTED;
  const platform = useRemoteStore(s => s.probes[id]?.platform) ?? live?.probe?.platform;
  const focusPrompt = useRemoteStore(s => s.focusPrompt);
  const connect = () => { connectServer(id).catch(() => {}); };

  if (platform === "windows") {
    return (
      <PlaceholderView view={view}>
        <span style={{ color: "var(--c-med)" }}>Fleetify can't show files on Windows servers yet.</span>
      </PlaceholderView>
    );
  }
  if (state.kind === "connected") return <>{children}</>;

  const name = server.name;
  switch (state.kind) {
    case "disconnected":
      return (
        <PlaceholderView view={view}>
          <span style={{ color: "var(--c-med)" }}>{`Not connected to ${name}.`}</span>
          <span>Its files show here once it's connected.</span>
          <button type="button" style={gateBtn} onClick={connect}>Connect</button>
        </PlaceholderView>
      );
    case "connecting":
      return (
        <PlaceholderView view={view}>
          <span style={{ color: "var(--c-med)" }}>{`Connecting to ${name}…`}</span>
        </PlaceholderView>
      );
    case "needs_you":
      return (
        <PlaceholderView view={view}>
          <span style={{ color: "var(--c-med)" }}>{`${name} needs you to sign in to the server.`}</span>
          <button type="button" style={gateBtn} onClick={() => focusPrompt(state.prompt_id)}>Sign in</button>
        </PlaceholderView>
      );
    case "error": {
      const note = retryNote(state);
      return (
        <PlaceholderView view={view}>
          <span style={{ color: "var(--c-med)" }}>{state.message}</span>
          {note && <span>{note}</span>}
          <button type="button" style={gateBtn} onClick={connect}>Reconnect</button>
        </PlaceholderView>
      );
    }
  }
}

/* The gate's button: the remote cards' secondary button. */
const gateBtn: CSSProperties = {
  marginTop: 6,
  background: "transparent",
  color: "var(--c-med)",
  border: "1px solid var(--c-brd2, var(--c-brd))",
  borderRadius: 6,
  padding: "5px 11px",
  cursor: "pointer",
  fontSize: 12,
  fontWeight: 500,
  fontFamily: "inherit",
};

function PlaceholderView({ view, children }: { view: WorkspaceView; children?: ReactNode }) {
  const requestClose = useContext(PaneCloseContext);
  const labels: Record<WorkspaceView, string> = {
    preview: "Preview", browser: "Browser", diff: "Diff", terminal: "Terminal",
    files: "Files", file: "File", tasks: "Tasks",
    memories: "Memories",
    process: "Agent",
    editor: "Editor",
  };
  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <div style={{
        height: 44, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 8px 2px 8px", gap: 4,
      }}>
        <span data-pane-handle="true" style={{ flex: 1, fontSize: 12.5, fontWeight: 600, color: "#e6e6e6", letterSpacing: 0.1, cursor: "grab" }}>
          {labels[view] ?? view}
        </span>
        <TermActionBtn title="Close pane" onClick={() => requestClose?.(view)}>
          <X size={13} />
        </TermActionBtn>
      </div>
      <div style={{
        flex: 1, display: "flex", flexDirection: "column", gap: 4,
        alignItems: "center", justifyContent: "center",
        padding: "0 16px", textAlign: "center",
        color: "#7a7a7a", fontSize: 12, fontFamily: SANS,
      }}>
        {children ?? `${labels[view]} — coming soon`}
      </div>
    </div>
  );
}
