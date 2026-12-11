import { useEffect, useRef, useState, useCallback, lazy, Suspense } from "react";
import { useQuery } from "@tanstack/react-query";
import { Sidebar } from "./sidebar";
import { ChatSurface } from "@/components/chat/chat-surface";
import { RightPanelWrapper } from "./right-panel-wrapper";
import { NewAgentView } from "@/components/agent/new-agent-dialog";
import { FirstLaunchTour } from "@/components/onboarding/first-launch-tour";
import { WindowsTitleBar } from "./windows-title-bar";
import { KeychainWarningBanner } from "./keychain-warning-banner";
import { UpdateBannerSlot } from "./update-ready-banner";
import { SessionBackendsWatch } from "./session-backends-section";
import { StudioSession } from "@/components/studio/StudioSession";
import { StudioComposer } from "@/components/studio/StudioComposer";
import { isStudioTool } from "@/lib/studio-tools";
import { sweepInactiveSessions } from "@/lib/session-eviction";
import { githubConnected } from "@/lib/github-connection";
import { isUnadopted, SESSIONS_CHANGED } from "@/lib/cli-sessions";
// MarketplacePage and WorkflowsPage are lazy-loaded — they're
// rarely the first surface a user lands on (chat is), and pulling
// them out of the initial bundle measurably speeds up cold start.
// Suspense fallback is a quiet placeholder so the chunk download
// (~50-100ms on a warm cache, more on cold) doesn't flash blank.
const MarketplacePage = lazy(() =>
  import("@/components/marketplace/MarketplacePage").then(m => ({ default: m.MarketplacePage })),
);
const WorkflowsPage = lazy(() =>
  import("@/components/workflows/WorkflowsPage").then(m => ({ default: m.WorkflowsPage })),
);
import { useAppStore } from "@/stores/app-store";
import { usesInAppTitleBar } from "@/lib/utils";
import { useDiscoveredModelsStore } from "@/stores/discovered-models-store";
import { providers } from "@/lib/providers-api";
import { useKeyboardShortcuts } from "@/hooks/use-keyboard-shortcuts";
import { useSessionCapabilities } from "@/lib/session-backends";
import { fetchSessions, deleteEmptyDrafts, updateSession as apiUpdateSession } from "@/lib/api";
import { withApiTokenQuery } from "@/lib/api-token";
import type { Session, SessionStatus } from "@/types/session";
import { followWallpaperTint } from "@/lib/wallpaper-tint";

// Clamp bounds for the shared sidebar width (the value itself lives in
// the app-store; default 224 there mirrors SIDEBAR_DEFAULT_WIDTH).
const LEFT_MIN = 170;
const LEFT_MAX = 360;

const RIGHT_MIN = 280;
// Upper bound is computed at drag-time from the live window width so
// the user can grow the right panel as far as the layout physically
// allows — we just reserve enough room for the sidebar + a usable
// chat column (CHAT_MIN). Without this the panel hard-stopped at
// 1100px even on wide monitors, which felt arbitrary.
const CHAT_MIN = 360;
const RIGHT_DEFAULT = 580;

function useDrag(
  onDelta: (dx: number) => void,
  setDragging: (v: boolean) => void,
) {
  const dragging = useRef(false);
  const lastX = useRef(0);

  const onMouseDown = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    dragging.current = true;
    lastX.current = e.clientX;
    setDragging(true);

    const onMove = (ev: MouseEvent) => {
      if (!dragging.current) return;
      const dx = ev.clientX - lastX.current;
      lastX.current = ev.clientX;
      onDelta(dx);
    };
    const onUp = () => {
      dragging.current = false;
      setDragging(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };

    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }, [onDelta, setDragging]);

  return onMouseDown;
}

export function AppShell({ introReveal = false }: { introReveal?: boolean }) {
  const shellRef = useRef<HTMLDivElement>(null);
  useKeyboardShortcuts(shellRef);

  const {
    setSessions, updateSession, staffSessionId, setStaffSessionId,
    sidebarCollapsed, sessions, setActiveSession,
    rightPanelOpen, toggleRightPanel, _removedIds, pruneRemovedIds, mainView, activeSessionId,
    studioComposerOpen, leftWidth, setLeftWidth, rightPanelFullscreen,
  } = useAppStore();

  // ── Reveal once data is ready ──
  // The first-entry overlay (it masks the hard cut from the onboarding
  // screen) used to lift on fixed timers — overlay 200ms → sidebar
  // 820ms → done 1900ms — which made the hub feel like it was "waiting"
  // before it was usable. Instead we lift it the moment the sessions
  // query settles, so the full hub appears as soon as its data is
  // loaded, with no artificial delay. `revealSafety` is a pure backstop:
  // if the backend is unusually slow (or the fetch never yields data),
  // reveal anyway after a few seconds so the overlay can't strand the
  // user on a blank screen.
  const { data: sessionsData, isError: sessionsError, refetch: refetchSessions } = useQuery({
    queryKey: ["sessions"],
    queryFn: fetchSessions,
    refetchInterval: () =>
      (typeof document !== "undefined" && document.visibilityState === "visible") ? 5000 : false,
    refetchIntervalInBackground: false,
  });
  useEffect(() => {
    const onChanged = () => { void refetchSessions(); };
    window.addEventListener(SESSIONS_CHANGED, onChanged);
    return () => window.removeEventListener(SESSIONS_CHANGED, onChanged);
  }, [refetchSessions]);
  const [revealSafety, setRevealSafety] = useState(false);
  // The accent (--m-tint) follows the desktop picture while the shell is open:
  // the shell hears when the user picks another one; nothing polls.
  useEffect(() => followWallpaperTint(), []);

  useEffect(() => {
    if (!introReveal) return;
    const t = setTimeout(() => setRevealSafety(true), 4000);
    return () => clearTimeout(t);
  }, [introReveal]);
  const dataReady = sessionsData !== undefined || sessionsError || revealSafety;
  // Gates the first-launch tour — fire it once the hub is actually on screen.
  const revealDone = !introReveal || dataReady;

  // Legacy modal flag — kept for the rare path that still opens it
  // explicitly (advanced "/new" command, plugin templates). The
  // sidebar + button and ⌘N now jump straight to a draft session.
  const [showNewAgent, setShowNewAgent] = useState(false);
  const beginDraft = useAppStore(s => s.beginDraft);

  // At launch: tell the backend which GitHub sign-in the GitHub plugin's
  // server uses, and add the plugin if GitHub was connected before it could be.
  useEffect(() => {
    githubConnected();
  }, []);

  useEffect(() => {
    const handler = () => { void beginDraft(); };
    window.addEventListener("fleet:new-agent", handler);
    return () => window.removeEventListener("fleet:new-agent", handler);
  }, [beginDraft]);

  // ── Renderer memory: evict inactive sessions ──
  // chat-store keeps the full messages[] for EVERY session at once; with a
  // fleet of ~20 heavy long-running agents that retention is the first thing
  // to OOM the WebView2/V8 renderer on a 2-4 GB box (optimization/stability
  // S5). Drop the message arrays of sessions that are NOT visible (see
  // `visibleSessionIds`: active or the hub's staff session, + split panes) and
  // NOT streaming; chat-view re-fetches the last 50 from
  // SQLite on return, so it's lossless. Runs on navigation AND on a gentle
  // 20s interval to also reclaim finished background agents the user never
  // switched to. getState() inside the sweep keeps the ids current without
  // re-subscribing.
  const splitPaneIds = useAppStore(s => s.splitPaneIds);
  const paneSig = (splitPaneIds ?? []).join(",");
  useEffect(() => {
    sweepInactiveSessions();
    const t = setInterval(sweepInactiveSessions, 20000);
    return () => clearInterval(t);
  }, [activeSessionId, paneSig]);

  // ── Model-catalog freshness ──
  // The published catalog can move while the app is open — a model retired, a
  // new one shipped — and nothing in a desktop app notices on its own. Waiting
  // out the backend's TTL means the picker offers a lineup that no longer
  // exists and a session can sit pinned to a model the provider will reject.
  //
  // So we ask at the moments the user actually cares: app start, and coming
  // back to the window. The probe is a few hundred bytes and the backend
  // debounces it, so a focus storm costs nothing; only a MOVED catalog does any
  // work (re-discover + heal every selected model onto the provider default).
  // Mounted once here rather than in chat-input, which exists per split pane.
  useEffect(() => {
    let cancelled = false;
    const revalidate = () => {
      if (typeof document !== "undefined" && document.visibilityState !== "visible") return;
      void (async () => {
        try {
          const { tiles } = await providers.listCatalog();
          if (cancelled || !tiles?.length) return;
          await useDiscoveredModelsStore.getState().revalidate(tiles);
        } catch {
          /* fail-open: a probe failure must never disturb the current lineup */
        }
      })();
    };
    revalidate();
    window.addEventListener("focus", revalidate);
    document.addEventListener("visibilitychange", revalidate);
    return () => {
      cancelled = true;
      window.removeEventListener("focus", revalidate);
      document.removeEventListener("visibilitychange", revalidate);
    };
  }, []);

  // ── First-launch tour ──
  // The typed "Welcome to Fleet…" message and its "wait for the greeting
  // to finish typing, THEN start the tour" sequencing are gone — the user
  // lands directly in a usable Fleet hub with no animated intro text. The
  // guided tour still fires once per machine, right after the hub is
  // revealed (revealDone — i.e. once sessions have loaded), gated on the
  // same tour-done flag the tour itself sets on finish/skip.
  const [tourActive, setTourActive] = useState(false);
  const tourBootstrapped = useRef(false);
  useEffect(() => {
    if (tourBootstrapped.current) return;
    if (!revealDone) return;
    // Claim the one-shot synchronously so a revealDone churn can't race a
    // second async check into firing the tour twice.
    tourBootstrapped.current = true;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    void (async () => {
      // Durable, device-scoped "seen" flag — survives port / run-mode /
      // reinstall changes, unlike the origin-scoped localStorage marker
      // which got dropped and made the tour reappear on every launch.
      // Mirrors the onboarding gate (#216). The legacy localStorage key
      // ("fleet:tour-done-v2", matches FirstLaunchTour.TOUR_FLAG) is still
      // honoured as a fallback so a device flagged by the old path stays
      // flagged without re-running the tour once.
      let done = false;
      try {
        const cfg = await window.electronAPI?.getConfig?.();
        done = cfg?.tourComplete === true;
      } catch { /* fall through to the legacy marker */ }
      if (!done) {
        try { done = localStorage.getItem("fleet:tour-done-v2") === "1"; } catch { /* noop */ }
      }
      if (cancelled || done) return;
      // A short beat after the reveal so the sidebar / chat-input the tour
      // spotlights have laid out before the first step measures them. The
      // tour also polls for its own targets, so this only needs to clear
      // the reveal's opacity fade.
      timer = setTimeout(() => { if (!cancelled) setTourActive(true); }, 450);
    })();
    return () => { cancelled = true; if (timer) clearTimeout(timer); };
  }, [revealDone]);

  // ── Visibility-driven reconnect ──
  // When the user re-focuses Fleet (Electron window blur → focus,
  // or browser tab hidden → visible), reconnect any inactive WS
  // for currently-running agents so the user lands on fresh state
  // instead of stale buffers. Idle agents stay disconnected — the
  // chat-view effect above only opens WS for live-status sessions
  // anyway, so this is a no-op for those.
  useEffect(() => {
    const onVisible = () => {
      if (document.hidden) return;
      // Defer to next tick so the store has fully settled first.
      const liveStatuses = new Set(["running", "starting", "waiting"]);
      const live = useAppStore.getState().sessions
        .filter(s => liveStatuses.has(s.status));
      // Lazy import — avoids circular at module load.
      import("@/services/ws-manager").then(m => {
        for (const s of live) m.wsManager.ensureConnected(s.id).catch(() => {});
      });
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, []);

  // leftWidth lives in the app-store (not local state) so the Settings
  // and Library routes — which don't mount this app-shell — share the
  // width the user drags here. Read above from the store; the resize
  // handler below writes the clamped value back.
  const [rightWidth, setRightWidth] = useState(RIGHT_DEFAULT);
  // Only the setters are consumed: useDrag reports drag start/end through
  // them. The boolean values used to gate the panel width transitions, but
  // this PR makes those transitions `none` (snap, no animation), so the
  // values are no longer read — keep the setters, drop the value bindings.
  const [, setLeftDragging] = useState(false);
  const [rightDragging, setRightDragging] = useState(false);

  // Pause polling when the window isn't focused. React Query supports
  // a function for refetchInterval — return false to skip the tick.
  // Cuts wasted backend hits + Zustand updates while the user is in
  // another app (where polled data wouldn't be visible anyway). The
  // tab-back refocus event triggers React Query's stale-on-window-focus
  // refetch automatically, so the user never sees old data.
  // One-shot zombie purge on mount: deletes any "New chat" / blank-title
  // session rows that have no project_path and no messages. These
  // accumulated under an old eager-commit code path; cleaning them up
  // automatically on every boot is safe — the rows carry no work.
  useEffect(() => {
    void deleteEmptyDrafts().catch(() => { /* noop — best effort */ });
    // Start the routines scheduler. Idempotent; fires the first tick
    // on the next macro task so any UI subscribers mount first.
    void import("@/services/routines-runtime").then(m => m.init());
  }, []);

  useEffect(() => {
    // The backend can briefly return non-array payloads during a 5xx — guard
    // before we feed it to .filter()/.find() so a bad fetch doesn't crash the
    // shell and force a refresh.
    if (!Array.isArray(sessionsData)) return;
    const serverData = sessionsData as Session[];
    // Filter out any IDs the user just removed locally — they may not have
    // propagated to the server yet (archive POST is async).
    //
    // CRITICAL: the previous version mutated `_removedIds` in place inside
    // a render-effect with `_removedIds.delete(id)`. Mutations on the
    // Set held by Zustand state don't trigger consumers (they compare by
    // reference) and they race with `removeSession` which builds a fresh
    // Set. The race window: user archives → removeSession adds id to a
    // NEW Set; this poll runs the next instant, sees the server still
    // returning the session (server hasn't processed the archive yet)
    // BUT the in-place loop here checks `serverData.some(...)` and finds
    // it, so .delete is skipped — fine. The dangerous race is the
    // opposite: server already dropped it, this loop deletes from the
    // Set just-built by removeSession, dropping intent before server
    // confirms — and on the very next poll the deleted session's row
    // reappears for a tick (when server's eventually-consistent view
    // briefly shows it again, e.g. read replica lag).
    //
    // Fix: only filter; never mutate. Set growth is bounded — even
    // archiving thousands of sessions keeps it in the low MB. Cleanup
    // happens in app-store.removeSession on next mount.
    const filtered = serverData.filter(s => !_removedIds.has(s.id));
    const before = useAppStore.getState();
    setSessions(filtered);
    // "Show sessions from other apps" was turned off: the sessions it showed
    // are off the list now, and one that is open closes with them.
    const listed = new Set(serverData.map(s => s.id));
    for (const { id } of before.sessions.filter(s => isUnadopted(s) && !listed.has(s.id))) {
      if (before.splitPaneIds.includes(id)) useAppStore.getState().removePane(id);
      if (useAppStore.getState().activeSessionId === id) useAppStore.getState().setActiveSession(null);
    }
    // Immutable cleanup: ask the store to prune any tombstoned ids the
    // server has stopped echoing back. Internally this builds a fresh
    // Set only when there's something to drop.
    pruneRemovedIds(serverData.map(s => s.id));
    if (!staffSessionId) {
      const existing = serverData.find(s => s.title === "Staff Agent");
      if (existing) setStaffSessionId(existing.id);
    } else {
      const stillExists = serverData.some(s => s.id === staffSessionId);
      if (!stillExists) {
        const fallback = serverData.find(s => s.title === "Staff Agent");
        setStaffSessionId(fallback ? fallback.id : null);
      }
    }
    // ── Staff-title recovery ──
    // Defense-in-depth for users whose staff session got renamed by a
    // prior bug (the breadcrumb auto-rename / handleAgentSend "New
    // chat" fallback / auto-intro markdown parser used to fire on the
    // Fleet hub's underlying staff row, leaving it titled "selam" or
    // whatever the user's first message was). All three paths are now
    // guarded against `targetSessionId === staffSessionId` going
    // forward, but the existing renamed row keeps showing up in the
    // right sidebar's Fleet entry until we force it back. Idempotent:
    // skips when the title is already canonical.
    if (staffSessionId) {
      const staffRow = serverData.find(s => s.id === staffSessionId);
      if (staffRow && staffRow.title !== "Staff Agent") {
        useAppStore.getState().updateSession(staffSessionId, { title: "Staff Agent" });
        apiUpdateSession(staffSessionId, { title: "Staff Agent" }).catch(() => {});
      }
    }
  }, [sessionsData, setSessions, staffSessionId, setStaffSessionId, pruneRemovedIds, _removedIds]);

  // SSE connection for real-time status updates.
  //
  // Reconnect on error: native EventSource auto-reconnects only after a
  // CLEAN disconnect (server-sent close). Network blips, dev-server
  // restarts, and intermittent 5xx leave the EventSource in `CLOSED`
  // state forever — silently. The agent list status indicators then
  // freeze: a session that finished mid-blip stays "running" in the
  // sidebar until the user reloads. We restart the connection ourselves
  // on error with a small backoff so the indicators recover.
  //
  // The URL carries the API token, which takes an await; `cancelled` is
  // checked after it so no stream opens once the effect is cleaned up.
  const sseRef = useRef<EventSource | null>(null);
  useEffect(() => {
    let cancelled = false;
    let backoffMs = 1000;
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null;

    const open = async () => {
      if (cancelled) return;
      const url = await withApiTokenQuery("/events/status");
      if (cancelled) return;
      const es = new EventSource(url);
      sseRef.current = es;
      es.onopen = () => { backoffMs = 1000; }; // reset on success
      // The backend names its events `status`, which `onmessage` never gets.
      es.addEventListener("status", (event) => {
        try {
          const data = JSON.parse(event.data) as { session_id: string; status: SessionStatus };
          updateSession(data.session_id, { status: data.status });
        } catch { /* ignore malformed events */ }
      });
      es.onerror = () => {
        // Browser already moved the connection toward CLOSED. Tear it
        // down explicitly and schedule a reconnect with backoff capped
        // at 30s — enough to weather a server restart without piling
        // up a thousand connection attempts.
        try { es.close(); } catch { /* noop */ }
        if (sseRef.current === es) sseRef.current = null;
        if (cancelled) return;
        if (reconnectTimer) clearTimeout(reconnectTimer);
        reconnectTimer = setTimeout(() => { void open(); }, backoffMs);
        backoffMs = Math.min(backoffMs * 2, 30_000);
      };
    };
    void open();

    return () => {
      cancelled = true;
      if (reconnectTimer) clearTimeout(reconnectTimer);
      const es = sseRef.current;
      if (es) { try { es.close(); } catch { /* noop */ } sseRef.current = null; }
    };
  }, [updateSession]);

  // Left sidebar drag — moves right edge. Width lives in the app-store
  // (shared with Settings/Library), so read the live value from the
  // store, apply the LEFT_MIN/LEFT_MAX clamp, and write it back. Reading
  // via getState() (not the leftWidth closure) keeps this callback stable
  // and always operates on the freshest width mid-drag.
  const onLeftDrag = useDrag(useCallback((dx: number) => {
    const cur = useAppStore.getState().leftWidth;
    setLeftWidth(Math.min(LEFT_MAX, Math.max(LEFT_MIN, cur + dx)));
  }, [setLeftWidth]), setLeftDragging);

  // Right panel drag — moves left edge (dx is inverted).
  // Max grows with the window: window width minus sidebar minus
  // CHAT_MIN. This is what lets the user pull the terminal panel
  // out as wide as their monitor allows.
  const onRightDrag = useDrag(useCallback((dx: number) => {
    setRightWidth(w => {
      const sidebar = !sidebarCollapsed ? leftWidth : 0;
      const max = Math.max(RIGHT_MIN, window.innerWidth - sidebar - CHAT_MIN - 24 /* gutters */);
      return Math.min(max, Math.max(RIGHT_MIN, w - dx));
    });
  }, [leftWidth, sidebarCollapsed]), setRightDragging);

  // Effective sidebar width — 0 only when collapsed. The hub (sidebar +
  // content) is revealed together once the data is ready; no slide-in.
  // Fullscreen hands the whole window to the right panel: the sidebar and the
  // chat column collapse to zero and the panel stretches. Kept as a width
  // override rather than a separate layout branch so the resize transitions
  // and the panel's own chrome keep working unchanged.
  const sidebarWidth = !sidebarCollapsed && !rightPanelFullscreen ? leftWidth : 0;
  // The right panel slides when it opens, closes or goes full size: the transition is always on, except while
  // it is dragged wider (it follows the pointer) and on the render where the user left for another page,
  // whose close of the panel snaps so the page change isn't held up.
  const lastView = useRef(mainView);
  const viewChanged = lastView.current !== mainView;
  useEffect(() => { lastView.current = mainView; }, [mainView]);
  const panelAnim = !rightDragging && !viewChanged;
  // macOS app: the window is see-through over the system's sidebar material
  // (lib.rs), and only the shell's sidebar lets it show (globals.css).
  useEffect(() => {
    if (usesInAppTitleBar() || !("__TAURI_INTERNALS__" in window)) return;
    const root = document.documentElement;
    root.setAttribute("data-vibrancy", "");
    return () => root.removeAttribute("data-vibrancy");
  }, []);

  // A studio (Higgsfield) session renders the generation surface in EITHER
  // mode — the session list is shared, so a studio session can be opened from
  // Fleet in Workspace mode too.
  const activeStudio = activeSessionId
    ? sessions.find(s => s.id === activeSessionId && isStudioTool(s.tool))
    : undefined;
  const panelsAllowed = useSessionCapabilities(activeSessionId).files;

  return (
    // The sign-in pages' light, carried into the app, is this root's own
    // background, under everything: the surfaces over it are clear or frosted
    // glass (globals.css .app-shell).
    <div ref={shellRef} className="app-shell" style={{
      display: "flex",
      flexDirection: "column",
      height: "100vh",
      overflow: "hidden",
      background: "var(--card)",
      // how much of the window's left edge is the clear sidebar (globals.css)
      ["--sb-w" as string]: `${sidebarWidth}px`,
    } as React.CSSProperties}>
      {/* Windows-only custom title bar — full width, sits above the
          sidebar/chat/right-panel grid. macOS renders nothing here. */}
      <WindowsTitleBar />

      {/* Full-width warning when the sign-in could not be saved to the OS
          keychain; renders nothing otherwise. */}
      <KeychainWarningBanner />

      {/* The place for the update banner (Restart to update). App mounts the
          banner itself, once, so it shows before sign-in too, and renders it
          here while this shell shows. */}
      <UpdateBannerSlot />

      {/* The session backends' listing and the window title's approval
          prefix: kept here, so collapsing the sidebar doesn't stop them.
          Renders nothing. */}
      <SessionBackendsWatch />

      <div className="app-shell__grid" style={{
        display: "flex",
        flex: 1,
        minHeight: 0,
        overflow: "hidden",
        /* Outer page is the chat-surface dark (#0C0C0C). The sidebar
           AND the right panel become inset cards floating on top of it
           — same treatment, symmetrical 8px gutters on the left and
           right when both are open. */
        background: "var(--card)",
        /* CRITICAL on macOS: NO top padding on the outer shell.
           macOS draws the traffic lights at window-y coordinates
           (independent of CSS padding). If the chat-header is pushed
           down by an outer padding, the lights and the chat-header
           toggle end up on different horizontal lines no matter what
           trafficLightPosition value we pick. By keeping the chat
           flush against the window's top edge, the lights and the
           44px chat-header naturally share the same y-row.
           On Windows the dedicated title-bar row above already owns
           the top chrome, so the inner grid simply starts beneath it.
           Inset spacing for the sidebar / right-panel cards is moved
           to those cards' own marginTop instead. */
        // The sidebar runs flush to the window's left, top and bottom edges.
        padding: "0 8px 0 0",
        transition: "none",
      }}>

      {/* ── Reveal overlay: masks the hard-cut from onboarding until
          the sessions data is ready, then fades to unveil the hub. ── */}
      {introReveal && (
        <div style={{
          position: "fixed", inset: 0, zIndex: 9000,
          background: "var(--background)",
          // main: reveal driven by `dataReady` (overlayVisible was removed).
          // #43: no transitions (snap reveal for the native/FPS feel).
          opacity: dataReady ? 0 : 1,
          transition: "none",
          pointerEvents: "none",
        }} />
      )}

      {/* Left sidebar — fully inset card on all four sides. Top + bottom
          margins replicate what the outer shell padding used to provide,
          since that padding is now zero (so the chat can flush against
          the window edge and align with the macOS traffic lights). It is
          unveiled together with the content when the reveal overlay
          lifts — no separate slide-in. */}
      <div className="shell-sidebar" style={{
        width: sidebarWidth,
        flexShrink: 0,
        overflow: "hidden",
        background: sidebarCollapsed ? "transparent" : "var(--sidebar)",
        // Flush to the window's edges (the window's own corners round it), with
        // one hairline toward the content: the lights then sit as far in from
        // its top as from its left, and the top row shares their line.
        borderRight: sidebarCollapsed ? "none" : "1px solid var(--c-brd)",
        // #43: sidebar width no longer animates (native/FPS feel).
        transition: "none",
        position: "relative",
      }}>
        {!sidebarCollapsed && <Sidebar />}

        {/* Left resize handle — only active when expanded */}
        {!sidebarCollapsed && (
          <div
            onMouseDown={onLeftDrag}
            style={{
              position: "absolute", top: 0, right: 0, bottom: 0,
              width: 4, cursor: "col-resize", zIndex: 10,
            }}
            onMouseEnter={e => (e.currentTarget.style.background = "var(--c-brd)")}
            onMouseLeave={e => (e.currentTarget.style.background = "transparent")}
          />
        )}
      </div>

      {/* Main content — fills the page surface, no card chrome */}
      <div className="app-shell__main" style={{
        flex: 1, overflow: "hidden",
        display: "flex", flexDirection: "column",
        background: "var(--card)",
        // main: gate on `dataReady`; #43: no fade transition.
        opacity: introReveal && !dataReady ? 0 : 1,
        transition: "none",
      }}>
        {studioComposerOpen ? (
          <StudioComposer />
        ) : activeStudio ? (
          <StudioSession sessionId={activeStudio.id} />
        ) : mainView === "marketplace" ? (
          <Suspense fallback={<div style={{ flex: 1, background: "var(--card)" }} />}>
            <MarketplacePage />
          </Suspense>
        ) : mainView === "workflows" ? (
          <Suspense fallback={<div style={{ flex: 1, background: "var(--card)" }} />}>
            <WorkflowsPage />
          </Suspense>
        ) : (
          // ChatSurface picks single vs multi-pane internally and
          // owns the drag-driven split flow (no Split button).
          <ChatSurface />
        )}
      </div>

      {/* Right panel — same inset-card treatment as the sidebar so
          the two flank the chat as a symmetrical pair: rounded
          corners, 1px border, 8px bottom margin. Collapsed state
          drops the chrome to zero so the chat reclaims the width.
          None for a session whose capabilities leave its panels out
          (a session of another backend, `lib/session-backends.ts`). */}
      {!studioComposerOpen && !activeStudio && panelsAllowed && (
      <div style={{
        width: rightPanelFullscreen ? "100%" : rightPanelOpen ? rightWidth : 0,
        flex: rightPanelFullscreen ? 1 : undefined,
        flexShrink: 0,
        overflow: "hidden",
        // No outer card chrome any more — the workspace panes draw
        // their OWN cards (border + radius + shadow) and need to be
        // visually independent. Keeping a wrapping card here made
        // multi-pane look like "panes nested inside one big card",
        // which the user explicitly rejected. The only thing this
        // container carries now is the resize transition + margins
        // that hold content away from the window edges.
        background: "transparent",
        // Flush to the window's edge, as the sidebar is: the panel draws its
        // own hairline toward the chat (right-panel-wrapper.tsx).
        // Slides when the user opens or closes it (or takes it full size),
        // and only then: a drag-resize follows the pointer with no lag, and a
        // close that comes with leaving for Routines / Marketplace snaps, so
        // the page change isn't held up a quarter second.
        transition: panelAnim ? "width .3s cubic-bezier(.2, .8, .2, 1)" : "none",
        position: "relative",
      }}>
        {/* Right resize handle — lives in the 8px margin gap to the LEFT of the
            card, NOT over it. A pane may host a native child webview (the
            in-panel browser) that renders above the DOM and would otherwise
            occlude a handle painted over the card, making the panel
            un-resizable. Keeping the grab zone in the gap dodges that. */}
        {rightPanelOpen && (
          <div
            onMouseDown={onRightDrag}
            style={{
              // most of the grab zone over the chat: a native webview in a pane
              // (the in-panel browser) paints above the DOM on the panel's side
              position: "absolute", top: 0, left: 0, bottom: 0,
              width: 6, cursor: "col-resize", zIndex: 30,
            }}
            onMouseEnter={e => (e.currentTarget.style.background = "var(--c-brd)")}
            onMouseLeave={e => (e.currentTarget.style.background = "transparent")}
          />
        )}

        {/* held at the panel's full width against the right edge, so as the box widens the panel slides in
            whole instead of squeezing, and fades a little with it */}
        <div className={`panel-slide${rightPanelOpen ? " is-open" : ""}`} style={{
          position: "absolute", top: 0, right: 0, bottom: 0,
          width: rightPanelFullscreen ? "100%" : rightWidth,
        }}>
          <RightPanelWrapper
            sessions={sessions}
            onSelectAgent={id => setActiveSession(id)}
            onNewAgent={() => setShowNewAgent(true)}
            onClose={toggleRightPanel}
          />
        </div>
      </div>
      )}

      {/* New Agent modal — rendered as overlay, not replacing content */}
      {showNewAgent && <NewAgentView onClose={() => setShowNewAgent(false)} />}

      {/* First-launch tour — runs once per machine */}
      {tourActive && <FirstLaunchTour onDone={() => setTourActive(false)} />}
      </div>
    </div>
  );
}
