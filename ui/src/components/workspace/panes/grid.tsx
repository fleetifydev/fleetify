/**
 * The workspace grid: open panes laid out in columns, each with its drag
 * handle, close and exit animation, and the router from a pane's view to
 * its component.
 */
import { useState, useEffect, useRef, useCallback, useMemo, createContext, type ReactNode } from "react";
import { Hourglass, Server } from "lucide-react";
import { useAppStore, type WorkspaceView } from "@/stores/app-store";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { PanelLauncher } from "@/components/workspace/panel-views";
import { PaneHeader, PaneEmpty } from "./pane-kit";
import { BrowserView } from "@/components/workspace/views/browser-view";
import { useRunServer, useServerConnState, type RunServer } from "@/components/workspace/use-run-server";
import { paneGateCopy, retryNote } from "@/components/remote/status";
import { connectServer } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { TerminalView } from "./terminal-view";
import { DiffView } from "./diff-view";
import { FilesView } from "./files-view";
import { MemoriesView } from "./memories-view";
import { AgentPaneView } from "./agent-pane";
import { TaskCardsWorkspace } from "./tasks-pane";
import { SideChatView } from "./side-chat-view";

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
    // Nothing open: every view, ready to open, as Claude's side pane shows them (panel-views.tsx).
    return <PanelLauncher />;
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

  const items: React.ReactNode[] = [];
  effectiveCols.forEach((col, ci) => {
    if (ci > 0 && !narrow) {
      items.push(
        <div
          key={`ch-${ci}`}
          className="ws-split ws-split--col"
          onMouseDown={(e) => startColResize(ci - 1, e)}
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
            className="ws-split ws-split--row"
            onMouseDown={(e) => startRowResize(ci, ri, col.length, e)}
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
            background: "var(--card)",
            display: "flex", flexDirection: "column",
            overflow: "hidden",
            animation: closing.has(v)
              ? `fleet-pane-out ${PANE_EXIT_DURATION_MS}ms cubic-bezier(0.4, 0, 1, 1) forwards`
              : "fleet-pane-in 0.22s cubic-bezier(0.22, 1, 0.36, 1) both",
            // a pane dragged over another rings it, in the text colour
            boxShadow: dragOver === v ? "inset 0 0 0 1.5px rgba(var(--fg-rgb), 0.35)" : "none",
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
   that runs on a server has its files there: the Files and Changes
   panes read them through its connection, each gated on that
   connection being up (the Files pane's editor reads the open file on
   the machine of the session that opened it). */
export function WorkspacePane({ view }: { view: WorkspaceView }) {
  const runServer = useRunServer();
  const openFilePath = useAppStore(s => s.openFilePath);
  if (runServer && view === "diff") return <ServerPaneGate view={view} server={runServer}><DiffView /></ServerPaneGate>;
  if (runServer && (view === "files" || view === "file")) {
    return <ServerPaneGate view={view} server={runServer} holdKey={openFilePath}><FilesView /></ServerPaneGate>;
  }
  if (view === "terminal")  return <TerminalView />;
  if (view === "browser")   return <BrowserView />;
  if (view === "diff")      return <DiffView />;
  if (view === "files")     return <FilesView />;
  if (view === "file")      return <FilesView />;
  if (view === "tasks")     return <TasksPaneRouter />;
  if (view === "memories")  return <MemoriesView />;
  if (view === "side")      return <SideChatRouter />;
  if (view === "process")   return <ProcessPaneRouter />;
  // Preview became the browser's: its dev servers are the browser's Servers menu
  if (view === "preview")   return <BrowserView />;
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
function SideChatRouter() {
  const sid = usePaneSessionId();
  return <SideChatView sessionId={sid} />;
}
function TasksPaneRouter() {
  // Tasks pane = card list of dispatched sub-agent tasks.
  const sid = usePaneSessionId();
  return <TaskCardsWorkspace sessionId={sid} />;
}


/* A pane that reads a server session's files: the pane while the
   connection is up, else the connection's state and the button that
   fixes it. It never connects on its own. When the connection comes
   back, the pane mounts again and reads fresh.

   `holdKey` is the Files pane's open file: once the pane has shown that
   file while connected, it stays mounted through a drop so the editor
   keeps unsaved edits; the pane then says the connection is down, and
   holds saves of a server file until it's back. */
function ServerPaneGate({ view, server, holdKey, children }: {
  view: WorkspaceView;
  server: RunServer;
  holdKey?: string | null;
  children: ReactNode;
}) {
  const id = server.connectionId;
  const { state } = useServerConnState(id);
  const focusPrompt = useRemoteStore(s => s.focusPrompt);
  const connected = state.kind === "connected";
  const [held, setHeld] = useState<string | null>(null);
  useEffect(() => { if (connected && holdKey) setHeld(holdKey); }, [connected, holdKey]);

  if (connected || (holdKey != null && held === holdKey)) return <>{children}</>;

  const label = PANE_LABELS[view] ?? view;
  const copy = paneGateCopy(state, server.name);
  const note = state.kind === "disconnected" ? "Its files show here once it's connected." : retryNote(state);
  const act = () => {
    if (state.kind === "needs_you") focusPrompt(state.prompt_id);
    else connectServer(id).catch(() => {});
  };
  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <PaneHeader title={label} view={view} />
      <PaneEmpty
        icon={<Server size={18} />}
        title={copy?.line ?? server.name}
        text={note ?? undefined}
        action={copy?.action ? <button type="button" className="sd-btn" onClick={act}>{copy.action}</button> : undefined}
      />
    </div>
  );
}

/* Each view's name, as its pane's header shows it. */
const PANE_LABELS: Record<WorkspaceView, string> = {
  preview: "Preview", browser: "Browser", diff: "Changes", terminal: "Terminal",
  files: "Files", file: "File", tasks: "Tasks",
  memories: "Memories",
  side: "Side chat",
  process: "Agent",
  editor: "Editor",
};

function PlaceholderView({ view }: { view: WorkspaceView }) {
  const label = PANE_LABELS[view] ?? view;
  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <PaneHeader title={label} view={view} />
      <PaneEmpty icon={<Hourglass size={18} />} title={`${label} is coming soon`} />
    </div>
  );
}
