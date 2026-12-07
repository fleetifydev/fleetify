import { useCallback, useState, useRef, useEffect, useMemo, memo } from "react";
import { ReactLenis } from "lenis/react";
import {
  Plus, Search, Settings, HelpCircle, Library, MessageCircle,
  Plug, Repeat, ArrowUpRight,
  Pin, PinOff,
  SlidersHorizontal, X, Check, MoreHorizontal,
  PanelLeftClose, ChevronLeft, ChevronRight, ChevronDown, Network, MessageSquare, Workflow,
} from "lucide-react";
import { create } from "zustand";
import { useAppStore } from "@/stores/app-store";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { useChatStore, pushChatError } from "@/stores/chat-store";
import { useShallow } from "zustand/react/shallow";
import { SessionContextMenu, CtxRadio } from "@/components/layout/session-context-menu";
import { fetchBulkStats, deleteSession, apiFetch } from "@/lib/api";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { usesInAppTitleBar, folderName } from "@/lib/utils";
import { openExternalUrl } from "@/lib/links";
import { canDropOn, planSessionDrop } from "@/lib/sidebar-dnd";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { isStudioTool } from "@/lib/studio-tools";
import { STUDIO_ENABLED } from "@/lib/feature-flags";
import { isTerminalLinked } from "@/lib/cli-sessions";
import { archiveSessionNow, togglePin, forkAndOpen, stopAgent, restartAgent, resetAgent } from "@/lib/session-actions";
import type { Session } from "@/types/session";
import { FeedbackModal } from "@/components/feedback-modal";
import { useHoverIntent } from "@/hooks/use-hover-intent";
import { SessionHoverPreview } from "@/components/layout/session-hover-preview";
import { SideRow, SidebarShell } from "./sidebar-shell";
import { agentDetail, firstAsk } from "./agent-detail";
import { lineOfUse, pickView, useUsageStore } from "@/stores/usage-store";
import { Spinner } from "@/components/ui/spinner";
import { Collapse } from "@/components/ui/collapse";
import { useFleetView, useNavHistory, goBack, goForward, listenToNavigation, type FleetView } from "@/lib/fleet-nav";
import { flushSync, createPortal } from "react-dom";
export { SideRow } from "./sidebar-shell"; // keep existing import sites working
import { AccountFooter } from "./account-footer";
import { OtherDevicesSection } from "./other-devices-section";
import { SessionBackendsSections } from "./session-backends-section";
import { StateMark, type MarkKind } from "@/components/ui/state-mark";
import { formatAgo } from "@/lib/format";
import { claimEscape } from "@/hooks/use-escape-to-stop";

type SessionStats = { message_count: number; total_cost_usd: number };

/* ── helpers ── */

/** Open the public docs site in the user's default browser
 *  (`openExternalUrl`). Used by every "Get Help" / "Help" row across the
 *  sidebar surfaces (main, collapsed rail, Settings, Library) so the
 *  affordance behaves the same everywhere. */
export function openDocs(): void {
  openExternalUrl("https://fleetify.dev/docs");
}

function timeAgo(iso: string | null): string {
  if (!iso) return "";
  return formatAgo(Date.now() - new Date(iso).getTime());
}


/* ── tiny icon button ──
   Compact 24×24 cell — large enough to give the icon a clear hit area
   without dominating the header. Smaller than the chat-view's 30×30
   IBtn on purpose: the sidebar header carries quiet workspace controls
   (search / sort), the chat header carries primary actions. */
export function Ib({ children, onClick, title }: { children: React.ReactNode; onClick?: () => void; title?: string }) {
  return (
    <button onClick={onClick} title={title} style={{
      width: 24, height: 24, borderRadius: 5, flexShrink: 0,
      display: "flex", alignItems: "center", justifyContent: "center",
      background: "none", border: "none", color: "var(--c-dim)", cursor: "pointer",
    }}
      onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; e.currentTarget.style.color = "var(--c-med)"; }}
      onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-dim)"; }}
    >{children}</button>
  );
}

/** Hide / show the sidebar: a wide window with a short bar at its left, the
 *  proportions of the window buttons' row (lucide's panel icon is square). */
function SidebarGlyph() {
  return (
    <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden>
      <rect x="2.75" y="5" width="18.5" height="14" rx="3.75" />
      <path d="M8 9v6" />
    </svg>
  );
}

/** Fleet's row: Fleetify's mark drawn as lines, the weight of the other
 *  icons. Still while the fleet rests; while an agent works its three bars
 *  ease in and out one after another, a fleet under way; a pointer over the
 *  row sends one wave through them. No motion with reduced motion (globals.css). */
function FleetGlyph({ working }: { working: boolean }) {
  return (
    <svg className={`fleet-glyph${working ? " is-working" : ""}`} width="16" height="16" viewBox="0 0 24 24"
      fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" aria-hidden>
      <line x1="4" y1="5.5" x2="20" y2="5.5" />
      <line x1="4" y1="12" x2="14" y2="12" />
      <line x1="4" y1="18.5" x2="9.5" y2="18.5" />
    </svg>
  );
}

/** A heading in the agent list (a project, or Pinned): its name, the count
 *  and the fold arrow under the pointer; a dot when folded agents wait on you. */
function GroupHeader({ name, count, folded, alert, onToggle, onMenu }: {
  name: string; count: number; folded?: boolean; alert?: boolean; onToggle?: () => void;
  /** right-click: the list's menu */
  onMenu?: (x: number, y: number) => void;
}) {
  return (
    <button type="button" className={`side-grp${folded ? " is-folded" : ""}`} onClick={onToggle} disabled={!onToggle}
      onContextMenu={onMenu ? e => { e.preventDefault(); onMenu(e.clientX, e.clientY); } : undefined}
      aria-expanded={onToggle ? !folded : undefined} title={onToggle ? (folded ? `Show ${name}` : `Fold ${name}`) : undefined}>
      <span className="side-grp__name">{name}</span>
      {alert && <i className="side-grp__alert" aria-label="An agent here is waiting on you" />}
      <span className="side-grp__n">{count}</span>
      {onToggle && <ChevronDown size={11} strokeWidth={2.2} className="side-grp__chev" />}
    </button>
  );
}

/** Back / forward through the pages and sessions visited (lib/fleet-nav.ts). */
function NavArrow({ dir }: { dir: "back" | "forward" }) {
  useEffect(listenToNavigation, []);
  const enabled = useNavHistory(h => dir === "back" ? h.index > 0 : h.index < h.stack.length - 1);
  return (
    <button type="button" className="side-icon side-arrow" disabled={!enabled}
      onClick={dir === "back" ? goBack : goForward}
      title={dir === "back" ? "Back" : "Forward"} aria-label={dir === "back" ? "Back" : "Forward"}>
      {dir === "back" ? <ChevronLeft size={20} strokeWidth={1.75} /> : <ChevronRight size={20} strokeWidth={1.75} />}
    </button>
  );
}

/** Map is Fleet's main surface; Chat is the plain conversation with Fleet, for
 *  those who'd rather talk than look at the map. Either one opens Fleet's home.
 *  The chosen side wears a pill that slides across; the page swaps under it with
 *  a short crossfade (a view transition, globals.css), or at once with reduced
 *  motion or where the browser has no view transitions. */
function FleetViewSwitch({ onPick }: { onPick: () => void }) {
  const view = useFleetView(v => v.view);
  const setView = useFleetView(v => v.setView);
  const pick = (v: FleetView) => {
    if (v === view) { onPick(); return; }
    const swap = () => flushSync(() => { setView(v); onPick(); });
    const doc = document as Document & { startViewTransition?: (cb: () => void) => unknown };
    const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (doc.startViewTransition && !still) {
      document.documentElement.dataset.fleetSwap = v;
      const t = doc.startViewTransition(swap) as { finished?: Promise<void> };
      t.finished?.finally(() => { delete document.documentElement.dataset.fleetSwap; });
    } else swap();
  };
  return (
    <div className="no-drag side-mode" role="tablist" aria-label="Fleet view" data-view={view}>
      <span className="side-mode__thumb" aria-hidden />
      <button type="button" role="tab" aria-selected={view === "map"} className={view === "map" ? "is-on" : undefined}
        onClick={() => pick("map")} title="Map view" aria-label="Map view"><Network size={17} strokeWidth={1.7} /></button>
      <button type="button" role="tab" aria-selected={view === "chat"} className={view === "chat" ? "is-on" : undefined}
        onClick={() => pick("chat")} title="Chat view" aria-label="Chat view"><MessageSquare size={17} strokeWidth={1.7} /></button>
    </div>
  );
}

/* ── context menu ── */

/* ── agent status icon ──
 *
 * Single visual primitive across every state: a small ring of fixed
 * outer diameter and stroke thickness. State is communicated by what's
 * happening *inside* that ring:
 *
 *   running   — full ring, transparent → accent conic-gradient sweep,
 *               rotating. Smooth, premium, comet-trail look (CSS
 *               conic-gradient + radial-gradient mask). NO arc-dasharray,
 *               NO centre dot — those earlier attempts read as a "target"
 *               icon instead of a loader because the eye locked onto the
 *               static centre.
 *   starting  — same conic sweep, dimmer colour. Identical motion +
 *               identical shape so a row of mixed-state agents has a
 *               coherent rhythm; only the colour value tells you which
 *               are warming up vs. live.
 *   waiting   — orange pause bars (∥). Different shape on purpose: the
 *               state demands user action and earns a distinct silhouette.
 *   error     — solid red dot inside the ring outline. Static.
 *   idle/stopped — ring outline only, dim. Same outer silhouette as
 *               every other state so the agent list doesn't visually
 *               jiggle when an agent transitions.
 *
 * The unifying shape is a 9px ring at the visual centre of a 14px
 * touch box. Earlier iterations rendered the ring AT 14px, which
 * dominated the row like a pending checkbox; the smaller ring inside
 * a generous box gives the icon presence without competing with the
 * agent name typography. One frame, many fillings, one rhythm.
 *
 * Two layered design tokens make the ring feel premium without being
 * "basic": (1) a conic-gradient sweep with a wider transparent gap
 * (clean comet trail, not a filled C), and (2) a paper-thin stroke
 * (1px) that scales nicely on retina without looking heavy on 1×.
 */
export function AgentStatusIcon({ status, size = 14 }: { status: string; size?: number }) {
  // ── Status marks ──
  // One family (components/ui/state-mark.tsx): a ring of the same size in every state, and what is inside it
  // says the state. Every state shares the same outer box (`size`), so the row rhythm never jumps when an
  // agent changes state, and a column of agents reads as one line of rings.
  //
  //   running   — a faint track with a bright arc turning on it, the way macOS shows work under way.
  //   starting  — the same ring, dimmer: warming up.
  //   waiting   — an amber ring with a dot in it: your turn.
  //   error     — a red ring with a cross in it.
  //   idle/stopped — an empty, quiet ring.
  const kind: MarkKind = status === "running" || status === "starting" ? "work" : status === "waiting" ? "need" : status === "error" ? "fail" : "idle";
  return (
    <span style={{ display: "inline-flex", alignItems: "center", justifyContent: "center", width: size, height: size, flexShrink: 0, color: kind === "work" ? "var(--c-med)" : undefined, opacity: status === "starting" ? 0.5 : undefined }}>
      <StateMark kind={kind} size={Math.max(10, size - 2)} />
    </span>
  );
}

/** What a delete saved in a git stash, for the notice the sidebar shows once
 *  the session is gone. A store of its own: the row that made the stash is
 *  unmounted by then. */
type StashNotice = { title: string; project: string; stashMessage: string; stash: string };
const useStashNotice = create<{ notices: StashNotice[]; show: (n: StashNotice | null) => void }>((set) => ({
  notices: [],
  // one waits behind another (Delete all can save several); null drops them all
  show: (notice) => set((s) => ({ notices: notice ? [...s.notices, notice] : [] })),
}));

/** Where a deleted session's stash is, and how to get it back. */
function StashNoticeDialog() {
  const notice = useStashNotice(s => s.notices[0]);
  const show = useStashNotice(s => s.show);
  // A notice belongs to the sidebar that shows it.
  useEffect(() => () => show(null), [show]);
  if (!notice) return null;
  const close = () => useStashNotice.setState(s => ({ notices: s.notices.slice(1) }));
  return (
    <ConfirmDialog
      key={notice.stash}
      title="Uncommitted work kept in a git stash"
      message={`What "${notice.title}" left uncommitted is in a git stash in ${notice.project}. There, \`git stash list\` shows it as "${notice.stashMessage}". Restore it with \`git stash apply ${notice.stash}\`.`}
      confirmLabel="OK"
      hideCancel
      onConfirm={close}
      onCancel={close}
    />
  );
}

/* ── agent row ──
   Wrapped in React.memo with a custom equality function below
   that compares ONLY data props (session ref, isActive, stats,
   drag flags, shortcut index). The callback props are recreated
   on every parent render — the memoised row ignores those because
   they're stable closures over the latest store state, so a
   "new" callback identity doesn't mean a behaviour change. With
   N=20 sessions and a status-update arriving every few seconds,
   this drops sidebar work from "re-render every row" to "re-
   render only the row whose stats / status actually changed". */
/** Permanent delete, from any surface (a row's menu, the chat header's menu,
 *  the list's Delete all); resolves once the session is gone, or kept.
 *
 *  The backend removes the git worktree Fleetify made for the session, so what
 *  the session left uncommitted there is saved first, as a named git stash:
 *  nothing is committed and no branch moves, and the stash outlives the
 *  worktree (`git stash list` in the project). The session is deleted only
 *  once the stash is made. When it can't be made (a conflicted worktree, a git
 *  error, a timeout), nothing is deleted: the error shows in the session's
 *  chat, and the worktree stays as it is. Deletes only the session/chat, never
 *  a project folder.
 *
 *  A session that works in place in its project folder has no worktree: the
 *  delete leaves that folder as it is, uncommitted changes included, so nothing
 *  runs in it. Nor in the folder of a terminal-linked session, which Fleetify
 *  changes nothing in on its own (R45): a terminal may be at work in it right
 *  now, and the backend keeps its worktree. The shell refuses both too. */
function deleteKeepingWork(session: Session): Promise<void> {
  const { removeSession, setActiveSession } = useAppStore.getState();
  const worktree = session.worktree_path || null;
  const deleteNow = () => {
    removeSession(session.id);
    deleteSession(session.id).catch(() => {});
  };
  if (!worktree || isTerminalLinked(session)) {
    deleteNow();
    return Promise.resolve();
  }
  const stashMessage = `Fleetify: snapshot before delete (${session.title})`;
  const keep = (why: string) => {
    pushChatError(
      session.id,
      `"${session.title}" wasn't deleted: what it left uncommitted in its worktree couldn't be saved in a git stash (${why}). The session and its worktree are as they were.`,
    );
    setActiveSession(session.id);
  };
  return import("@/lib/git-api")
    .then(({ git }) => git.snapshot(worktree, stashMessage))
    .then((r) => {
      if (!r.ok) {
        keep(r.error || "the stash failed");
        return;
      }
      deleteNow();
      if (r.stash) {
        useStashNotice.getState().show({
          title: session.title,
          project: session.project_path,
          stashMessage,
          stash: r.stash,
        });
      }
    }, (e: unknown) => keep(e instanceof Error ? e.message : String(e)));
}

/** Deleting a session for good, from any surface (a sidebar row, the chat
 *  header's menu): `ask` opens the confirm dialog, `dialog` is what to render. */
export function useSessionDelete(session: Session): { ask: () => void; dialog: React.ReactNode } {
  const [confirmDelete, setConfirmDelete] = useState(false);
  const linked = isTerminalLinked(session);
  const worktree = session.worktree_path || null;
  const stashesFirst = worktree != null && !linked;
  const deleting = useRef(false);
  const doDelete = useCallback(() => {
    if (deleting.current) return;
    deleting.current = true;
    void deleteKeepingWork(session).finally(() => { deleting.current = false; });
  }, [session]);

  const dialog = <ConfirmDialog
          title={`Delete "${session.title}"?`}
          message={stashesFirst
            ? "This permanently removes the session, its messages and its worktree. Uncommitted changes in the worktree are kept in a git stash first; ignored files and nested repositories in it are not. If the stash can't be made, nothing is deleted. This can't be undone."
            : linked && worktree
              ? "This permanently removes the session and its messages. Its worktree is kept: a terminal may be using it. This can't be undone."
              : "This permanently removes the session and its messages. This can't be undone."}
          confirmLabel="Delete"
          destructive
          onConfirm={() => { setConfirmDelete(false); doDelete(); }}
          onCancel={() => setConfirmDelete(false)}
        />;
  return { ask: () => setConfirmDelete(true), dialog: confirmDelete ? dialog : null };
}

function AgentRowImpl({ session, isActive, stats, onClick, onPin, onFork, onStop, onRestart, onReset, onArchive, onDragStart, onDragOver, onDrop, onDragEnd, isDragging, isDropTarget, shortcutIndex, nestedSessions = 0, nestHidden = false, onToggleNest, depth = 0 }: {
  session: Session; isActive: boolean; stats?: SessionStats;
  onClick: () => void; onPin: () => void; onFork: () => void;
  onStop: () => void; onRestart: () => void; onReset: () => void;
  onDragStart: (e: React.DragEvent) => void;
  onDragOver: (e: React.DragEvent) => void;
  onDrop: () => void; onDragEnd: () => void;
  isDragging: boolean; isDropTarget: boolean;
  shortcutIndex?: number; // 1-based, 1-9
  onArchive?: () => void;
  /** sessions started from this one (parent_id) that show under it */
  nestedSessions?: number;
  /** its nested sessions and sub-agents are folded away */
  nestHidden?: boolean;
  onToggleNest?: () => void;
  /** 1 for a session shown under its parent: one line, set in */
  depth?: number;
}) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const [hovered, setHovered] = useState(false);
  const rowRef = useRef<HTMLDivElement>(null);
  const preview = useHoverIntent({ openDelay: 400, closeDelay: 200 });

  useEffect(() => {
    if (!menu) return;
    const h = (e: MouseEvent) => { if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenu(null); };
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, [menu]);

  const del = useSessionDelete(session);

  // What its use reads as, by the app's one rule (stores/usage-store.ts): on
  // a subscription its plan's window ("5-hour 42%"), never a price; on an API
  // key what it cost. Nothing while the billing isn't known.
  const usage = useUsageStore(useShallow(pickView));
  const cost = stats?.total_cost_usd;
  const useLine = lineOfUse({ ...session, budget_used: cost ?? session.budget_used }, usage);
  // a plan with no window yet says only its name: not worth the row's room
  const costLabel = useLine && (useLine.kind === "money" || /[0-9]/.test(useLine.text)) ? useLine.text : null;

  // Live streaming signal from the chat store — authoritative for "is this
  // session working RIGHT NOW", independent of the DB `status` column (which a
  // background poller can momentarily reset for auto-surfaced sessions). When
  // streaming, force the running indicator so the sidebar always animates while
  // the agent is actually producing output.
  const isStreaming = useChatStore(s => s.sessions[session.id]?.isStreaming ?? false);
  const effectiveStatus = isStreaming && session.status !== "running" ? "running" : session.status;
  // What the row says it is at: a terminal holding the session can say it
  // needs you too.
  const state: "waiting" | "running" | "error" | "starting" | "idle" =
    effectiveStatus === "waiting" || session.external_state === "needs_you" ? "waiting"
    : effectiveStatus === "running" || session.external_state === "working" ? "running"
    : effectiveStatus === "error" ? "error"
    : effectiveStatus === "starting" ? "starting" : "idle";
  const detail = useChatStore(s => agentDetail(s.sessions[session.id]));
  const subagents = useChatStore(s => Object.keys(s.sessions[session.id]?.subagentTasks ?? {}).length);
  const nestCount = nestedSessions + subagents;
  // A new session is named after its project, which its heading already
  // says: the row shows what was asked instead, or that it is new.
  const namedForProject = session.title === folderName(session.project_path);
  const asked = useChatStore(s => namedForProject ? firstAsk(s.sessions[session.id]) : "");
  const title = namedForProject ? asked || "New session" : session.title;
  const timeLabel = timeAgo(session.last_accessed ?? session.created_at);
  // The second line is plain words: what it asks, runs or said. The state
  // itself sits at the row's end, in the same quiet greys: a pill when it is
  // your turn or it failed, the turning ring while it works, else the time.
  const line = state === "waiting" ? detail || "Waiting for you"
    : state === "running" ? detail || "Working…"
    : state === "error" ? detail || "Stopped with an error"
    : state === "starting" ? "Starting…"
    : [session.worktree_branch, detail && `“${detail}”`].filter(Boolean).join(" · ") || "Ready";

  return (
    <div
      ref={rowRef}
      draggable
      onDragStart={onDragStart}
      onDragOver={onDragOver}
      onDrop={e => { e.preventDefault(); onDrop(); }}
      onDragEnd={onDragEnd}
      onMouseEnter={() => { setHovered(true); preview.anchorProps.onMouseEnter(); }}
      onMouseLeave={() => { setHovered(false); preview.anchorProps.onMouseLeave(); }}
      style={{ position: "relative", opacity: isDragging ? 0.4 : 1, transition: "none" }}
    >
      {isDropTarget && (
        <div style={{
          position: "absolute", top: 0, left: 8, right: 8, height: 2,
          background: "var(--primary)", borderRadius: 1, zIndex: 10, pointerEvents: "none",
        }} />
      )}

      <button
        className={`agent-row s-${state}${isActive ? " is-on" : ""}${depth > 0 ? " is-nested" : ""}`}
        onClick={onClick}
        onContextMenu={e => { e.preventDefault(); setMenu({ x: e.clientX, y: e.clientY }); }}
      >
        <span className="agent-row__l1">
          <span className="agent-row__t">{title}</span>
          {nestCount > 0 && (
            <span role="button" className={`agent-row__nest${nestHidden ? " is-hidden" : ""}`}
              title={nestHidden ? "Show nested sessions" : "Hide nested sessions"}
              onClick={e => { e.stopPropagation(); onToggleNest?.(); }}>
              <ChevronDown size={12} strokeWidth={2.2} />
              <Workflow size={12} strokeWidth={1.8} />{nestCount}
            </span>
          )}
          {/* At rest: the time. Under the pointer: the agent, its cost or
              its key, and the actions menu. */}
          {hovered ? (
            <span className="agent-row__meta">
              <ProviderLogo tool={session.tool} size={12} />
              {costLabel ? (
                <span className="agent-row__cost">{costLabel}</span>
              ) : shortcutIndex != null && shortcutIndex <= 9 ? (
                <span className="agent-row__key">{formatShortcut(["Mod", String(shortcutIndex)])}</span>
              ) : null}
              <span
                role="button"
                title="More actions"
                className="agent-row__more"
                onClick={e => { e.stopPropagation(); preview.close(); setMenu({ x: e.clientX, y: e.clientY }); }}
              >
                <MoreHorizontal size={15} />
              </span>
            </span>
          ) : (
            state === "waiting" ? <span className="agent-row__pill">Your turn</span>
            : state === "error" ? <span className="agent-row__pill is-fail">Failed</span>
            : state === "running" || state === "starting" ? <span className="agent-row__ago"><Spinner size={11} stroke={1.7} /></span>
            : <span className="agent-row__ago">{session.pinned ? <Pin size={10} /> : null}{timeLabel}</span>
          )}
        </span>
        {depth === 0 && <span className="agent-row__l2"><span>{line}</span></span>}
      </button>

      {menu && (
        <SessionContextMenu x={menu.x} y={menu.y} menuRef={menuRef} session={session}
          onClose={() => setMenu(null)} onPin={onPin} onFork={onFork}
          onStop={onStop} onRestart={onRestart} onReset={onReset} onArchive={onArchive}
          onDelete={del.ask}
          nested={onToggleNest ? { count: nestCount, hidden: nestHidden, toggle: onToggleNest } : undefined} />
      )}
      {del.dialog}
      <SessionHoverPreview
        session={session}
        cost={useLine?.text ?? null}
        anchor={rowRef}
        open={preview.open}
        popupProps={preview.popupProps}
        onClose={preview.close}
      />
    </div>
  );
}

const AgentRow = memo(AgentRowImpl, (prev, next) => {
  // Re-render only when row-visible data changes. Callback props
  // are deliberately ignored — they're recreated each parent
  // render but always close over the latest store state, so an
  // "identity change" without a behaviour change shouldn't force
  // a re-render across N rows.
  return prev.session === next.session
    && prev.isActive === next.isActive
    && prev.stats === next.stats
    && prev.isDragging === next.isDragging
    && prev.isDropTarget === next.isDropTarget
    && prev.shortcutIndex === next.shortcutIndex
    && prev.nestedSessions === next.nestedSessions
    && prev.nestHidden === next.nestHidden
    && prev.depth === next.depth;
});

/** A sub-agent a session dispatched (the chat store's subagent tasks), shown
 *  under it: what it was asked, and how it is doing at the end. Opens the
 *  session on that sub-agent. */
function SubagentRows({ parentId }: { parentId: string }) {
  const tasks = useChatStore(useShallow(s => Object.values(s.sessions[parentId]?.subagentTasks ?? {})));
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const setMainView = useAppStore(s => s.setMainView);
  if (!tasks.length) return null;
  return (
    <>
      {tasks.map(t => (
        <button key={t.id} type="button" className="agent-row is-nested is-sub" onClick={() => {
          setMainView("fleet"); setActiveSession(parentId);
          useChatStore.getState().setSelectedSubagentTask(parentId, t.id);
        }}>
          <span className="agent-row__l1">
            <span className="agent-row__t">{t.description || t.taskType || "Sub-agent"}</span>
            {t.status === "running"
              ? <span className="agent-row__ago"><Spinner size={11} stroke={1.7} /></span>
              : <span className="agent-row__ago">{t.status === "completed" ? "Done" : t.status === "failed" ? "Failed" : "Stopped"}</span>}
          </span>
        </button>
      ))}
    </>
  );
}

/** The agent list's menu (its "…" at the top right, a right-click on a
 *  heading): start a session, how the list groups and sorts (pages that open
 *  in place), fold or show every group, and the whole list's archive and
 *  delete. The session menu's glass and rows. */
function ListMenu({ x, y, onClose, groupBy, setGroupBy, sortBy, setSortBy, anyFolded, onFoldAll, onShowAll, count, onNew, onArchiveAll, onDeleteAll }: {
  x: number; y: number; onClose: () => void;
  groupBy: "project" | "status" | "none"; setGroupBy: (v: "project" | "status" | "none") => void;
  sortBy: string; setSortBy: (v: "recent" | "status" | "name") => void;
  anyFolded: boolean; onFoldAll: () => void; onShowAll: () => void;
  count: number; onNew: () => void; onArchiveAll: () => void; onDeleteAll: () => void;
}) {
  const [page, setPage] = useState<"main" | "group" | "sort">("main");
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const away = (e: MouseEvent) => { if (ref.current && !ref.current.contains(e.target as Node)) onClose(); };
    // On document, and claimed: the Escape that closes the menu must not also stop a stream or deny a card
    // (those listen on window, which runs after).
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); if (page !== "main") setPage("main"); else onClose(); } };
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", away); document.removeEventListener("keydown", esc); };
  }, [onClose, page]);
  const GROUPS = { project: "Project", status: "Status", none: "None" } as const;
  const SORTS = { recent: "Recent", status: "Status", name: "Name" } as const;
  const run = (fn: () => void) => () => { onClose(); fn(); };
  const row = (label: string, onClick: () => void, end?: React.ReactNode, danger = false, disabled = false) => (
    <button type="button" role="menuitem" className={`ctx-row${danger ? " is-danger" : ""}`} onClick={onClick} disabled={disabled}>
      <span className="ctx-row__label">{label}</span>{end}
    </button>
  );
  const sub = (value: string) => <><span className="ctx-row__note">{value}</span><ChevronRight size={14} className="ctx-row__chev" /></>;
  const back = (label: string) => (
    <button type="button" className="ctx-row ctx-row--back" onClick={() => setPage("main")}><ChevronLeft size={15} /><span className="ctx-row__label">{label}</span></button>
  );
  const top = Math.max(8, Math.min(y, window.innerHeight - 290));
  const left = Math.max(8, Math.min(x, window.innerWidth - 250));
  return createPortal(
    <div ref={ref} role="menu" className="ctx-menu" style={{ left, top }} onContextMenu={e => e.preventDefault()}>
      {page === "group" ? (
        <div className="ctx-page" key="g">
          {back("Group by")}<div className="ctx-sep" />
          {(Object.keys(GROUPS) as (keyof typeof GROUPS)[]).map(k => <CtxRadio key={k} label={GROUPS[k]} on={groupBy === k} onClick={() => setGroupBy(k)} />)}
        </div>
      ) : page === "sort" ? (
        <div className="ctx-page" key="s">
          {back("Sort by")}<div className="ctx-sep" />
          {(Object.keys(SORTS) as (keyof typeof SORTS)[]).map(k => <CtxRadio key={k} label={SORTS[k]} on={sortBy === k} onClick={() => setSortBy(k)} />)}
        </div>
      ) : (
        <div className="ctx-page" key="m">
          {row("New session", run(onNew))}
          <div className="ctx-sep" />
          {row("Group by", () => setPage("group"), sub(GROUPS[groupBy]))}
          {row("Sort by", () => setPage("sort"), sub(SORTS[(sortBy in SORTS ? sortBy : "recent") as keyof typeof SORTS]))}
          {row("Collapse all", run(onFoldAll), undefined, false, groupBy === "none")}
          {row("Expand all", run(onShowAll), undefined, false, !anyFolded)}
          <div className="ctx-sep" />
          {row(`Archive all (${count})`, run(onArchiveAll))}
          {row(`Delete all sessions (${count})`, run(onDeleteAll), undefined, true)}
        </div>
      )}
    </div>,
    document.body,
  );
}

/* ── sort menu ──
   `align` controls which side of the trigger the menu hangs from:
   "right" anchors the menu's right edge to the icon (macOS sidebar
   header — icons live on the right, menu grows leftward into the
   sidebar). "left" anchors the left edge (Windows title bar — icons
   live on the far left of the screen, so a right-anchored menu would
   spill off the left window edge). */
export function SortMenu({ value, onChange, align = "right" }: {
  value: string;
  onChange: (v: "recent" | "status" | "name") => void;
  align?: "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const h = (e: MouseEvent) => { if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, [open]);
  return (
    <div ref={ref} style={{ position: "relative" }}>
      <Ib onClick={() => setOpen(!open)} title="Sort agents"><SlidersHorizontal size={14} /></Ib>
      {open && (
        <div style={{
          position: "absolute",
          ...(align === "left" ? { left: 0 } : { right: 0 }),
          top: 28, zIndex: 9999,
          width: 120, borderRadius: 8, padding: "3px 0",
          background: "var(--popover)", border: "1px solid var(--border)",
          boxShadow: "0 6px 20px rgba(0,0,0,0.55)",
        }}>
          <div style={{ padding: "5px 10px 3px", fontSize: 11, color: "var(--c-dim)", fontWeight: 500 }}>Sort</div>
          {(["recent", "status", "name"] as const).map(k => (
            <button key={k} onClick={() => { onChange(k); setOpen(false); }} style={{
              display: "flex", alignItems: "center", justifyContent: "space-between",
              width: "100%", padding: "6px 10px", background: "none", border: "none",
              cursor: "pointer", fontSize: 12.5, textAlign: "left",
              color: value === k ? "var(--c-high)" : "var(--c-low)",
            }}
              onMouseEnter={e => e.currentTarget.style.background = "var(--accent)"}
              onMouseLeave={e => e.currentTarget.style.background = "none"}
            >
              {k.charAt(0).toUpperCase() + k.slice(1)}
              {value === k && <Check size={11} style={{ color: "var(--c-low)" }} />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/* (ModeRow segmented-toggle removed — Fleet / Workflows / Marketplace
   now live as ordinary SideRow entries in the main vertical nav stack
   so the sidebar reads as one consistent list instead of a toggle on
   top of a list.) */


/* ══════════════════════════════════════
   SIDEBAR
══════════════════════════════════════ */
/* ── Collapsed rail — shown when sidebarCollapsed is true. Keeps the main
     app actions reachable with a single click so users don't have to reopen
     the full sidebar just to create or switch to a session. ── */
export function CollapsedSidebar() {
  const showLogo = useMemo(() => usesInAppTitleBar(), []);
  return <CollapsedRail showLogo={showLogo} />;
}

function CollapsedRail({ showLogo }: { showLogo: boolean }) {
  // Per-field selectors — full-state useAppStore() re-rendered the rail
  // on every notification push, pane focus change, draft keystroke, etc.
  const toggleSidebar = useAppStore(s => s.toggleSidebar);
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const activeSessionId = useAppStore(s => s.activeSessionId);
  const handleNew = useCallback(() => {
    window.dispatchEvent(new Event("fleet:new-agent"));
  }, []);

  const railBtn = (
    title: string,
    icon: React.ReactNode,
    onClick: () => void,
    active = false,
    tourKey?: string,
  ) => (
    <button
      key={title}
      title={title}
      onClick={onClick}
      data-tour={tourKey}
      style={{
        width: 34, height: 34, borderRadius: 8, flexShrink: 0,
        display: "flex", alignItems: "center", justifyContent: "center",
        background: active ? "var(--c-srf2)" : "none",
        color: active ? "var(--c-high)" : "var(--c-dim)",
        border: "none", cursor: "pointer", transition: "none",
      }}
      onMouseEnter={e => { if (!active) { e.currentTarget.style.background = "var(--c-srf)"; e.currentTarget.style.color = "var(--c-med)"; } }}
      onMouseLeave={e => { if (!active) { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-dim)"; } }}
    >
      {icon}
    </button>
  );

  return (
    <nav data-tour="sidebar-rail" style={{
      height: "100%", width: "100%",
      display: "flex", flexDirection: "column", alignItems: "center",
      background: "var(--sidebar)", overflow: "hidden", userSelect: "none",
      paddingBottom: 10,
    }}>
      {/* Top slot — drag spacer only.
          On Windows the brand mark moved out of the sidebar entirely
          (sidebar controls now live in the dedicated title bar above
          the shell), and we collapse the slot height so the rail
          buttons sit closer to the top. On macOS we still reserve a
          generous slot so the OS-drawn traffic lights have room. */}
      <div
        className="drag-region"
        style={{
          height: showLogo ? 8 : 38, width: "100%", flexShrink: 0,
          display: "flex", alignItems: "center", justifyContent: "center",
        }}
      />
      {/* No brand mark on Windows — the title bar above the shell
          owns the chrome (and our caption controls). On macOS the
          empty drag region above keeps the OS traffic-light buttons
          clear of the rail buttons below. */}

      {/* Primary actions — vision: Fleet stays the only main surface, no
          competing tabs in the rail. Workflows/Marketplace move to the
          bottom "Tools" section in the expanded sidebar only. */}
      <div style={{ display: "flex", flexDirection: "column", gap: 2, marginTop: 4 }}>
        {railBtn("Expand sidebar", <PanelLeftClose size={18} style={{ transform: "rotate(180deg)" }} />, toggleSidebar)}
        {railBtn("New agent",      <Plus size={18} strokeWidth={2} />, handleNew, false, "new-agent")}
        {railBtn("Fleet",          <FleetGlyph working={false} />, () => setActiveSession(null), !activeSessionId, "fleet-hub")}
        {railBtn("Search",         <Search size={17} />, () => {
          window.dispatchEvent(new Event("fleet:new-agent"));
        })}
      </div>

      {/* Spacer */}
      <div style={{ flex: 1 }} />

      {/* Footer actions */}
      <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
        {railBtn("Settings", <Settings size={17} />, () =>
          window.dispatchEvent(new Event("fleet:open-settings")),
          false, "settings",
        )}
        {railBtn("Help", <HelpCircle size={17} />, openDocs)}
      </div>
    </nav>
  );
}

export function Sidebar() {
  // ── Per-field selectors ──
  // Was: a single full-state destructure of useAppStore(). Zustand
  // returns the entire state, so EVERY app-store mutation (every
  // notification push, every draft keystroke, every pane focus
  // change, every WS-driven session-status patch) re-rendered the
  // sidebar — re-running the heavy sort/group/filter pipeline below
  // and rebuilding all the AgentRow JSX (which then bailed out on
  // memo, but the parent work was wasted). Per-field selectors
  // return primitives or function refs (stable), so the sidebar
  // only re-renders when one of these specific fields actually
  // changes.
  const sessions = useAppStore(s => s.sessions);
  const activeSessionId = useAppStore(s => s.activeSessionId);
  const staffSessionId = useAppStore(s => s.staffSessionId);
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const updateSession = useAppStore(s => s.updateSession);
  const mainView = useAppStore(s => s.mainView);
  const setMainView = useAppStore(s => s.setMainView);
  const toggleSidebar = useAppStore(s => s.toggleSidebar);
  const splitPaneIds = useAppStore(s => s.splitPaneIds);
  const appMode = useAppStore(s => s.appMode);
  const setAppMode = useAppStore(s => s.setAppMode);
  const studioComposerOpen = useAppStore(s => s.studioComposerOpen);
  const openStudioComposer = useAppStore(s => s.openStudioComposer);
  const closeStudioComposer = useAppStore(s => s.closeStudioComposer);
  // Sessions that were spawned by a routine — filtered out of the
  // sidebar so background routine work doesn't pollute the user's
  // agent list. Re-reads on every routine-runtime notify (run added,
  // routine deleted, etc.).
  const [spawnedSet, setSpawnedSet] = useState<Set<string>>(() => {
    try {
      const raw = localStorage.getItem("fleet:routines:spawned:v1");
      return new Set(raw ? (JSON.parse(raw) as string[]) : []);
    } catch { return new Set(); }
  });
  useEffect(() => {
    let cancelled = false;
    void import("@/services/routines-runtime").then(m => {
      if (cancelled) return;
      setSpawnedSet(m.loadSpawnedSessionIds());
      const off = m.subscribe(() => {
        if (!cancelled) setSpawnedSet(m.loadSpawnedSessionIds());
      });
      return () => { cancelled = true; off(); };
    });
    return () => { cancelled = true; };
  }, []);
  // Sessions that currently have a pending permission dialog.
  // Was: `useChatStore(s => s.sessions)` which subscribed to the whole
  // sessions record — Zustand replaces that top-level ref on EVERY
  // streaming-token patch (appendStreamAndContent rebuilds the
  // sessions object). With 30 deltas/sec the sidebar re-ran its
  // sort/filter/group pipeline 30 times/sec during a stream, all to
  // notice that the permission set was unchanged. useShallow over a
  // permission-only id array compares element-wise, so the sidebar
  // only re-renders when the SET of waiting ids actually changes.
  const waitingIdList = useChatStore(useShallow((s) => {
    const ids: string[] = [];
    for (const id in s.sessions) {
      if (s.sessions[id]!.permissionRequest != null) ids.push(id);
    }
    return ids;
  }));
  const waitingIds = useMemo(() => new Set(waitingIdList), [waitingIdList]);

  // Search + sort were lifted to the store so the Windows title bar
  // (which now owns these icon controls) and the sidebar (which still
  // owns the overlay + list) share one source of truth. On macOS the
  // icons stay in the sidebar header and read the same state, so the
  // behavior is identical across platforms even though the icon home
  // differs.
  const searchOpen = useAppStore(s => s.sidebarSearchOpen);
  const setSearchOpen = useAppStore(s => s.setSidebarSearchOpen);
  const searchVal = useAppStore(s => s.sidebarSearchVal);
  const setSearchVal = useAppStore(s => s.setSidebarSearchVal);
  const sortBy = useAppStore(s => s.sidebarSortBy);
  const setSortBy = useAppStore(s => s.setSidebarSortBy);
  const [statsMap,   setStatsMap]   = useState<Record<string, SessionStats>>({});
  const [dragId,     setDragId]     = useState<string | null>(null);
  const [dropId,     setDropId]     = useState<string | null>(null);
  const [dropPinZone, setDropPinZone] = useState(false);
  // Give-Feedback modal — mounted at the bottom of the sidebar's JSX
  // and triggered from the footer's "Give Feedback" row. Lives here
  // (not at the app root) because the trigger is part of this
  // component; the modal itself is position:fixed so DOM placement
  // doesn't affect stacking.
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  // Sessions whose nested sessions and sub-agents are folded away, and how
  // the list is grouped: remembered across launches.
  const [foldedNests, setFoldedNests] = useState<Set<string>>(() => {
    try { return new Set(JSON.parse(localStorage.getItem("fleet:folded-nests") || "[]")); } catch { return new Set(); }
  });
  const toggleNest = useCallback((id: string) => {
    setFoldedNests(prev => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id); else next.add(id);
      try { localStorage.setItem("fleet:folded-nests", JSON.stringify([...next])); } catch { /* not remembered */ }
      return next;
    });
  }, []);
  const [groupBy, setGroupByState] = useState<"project" | "status" | "none">(() => {
    const v = localStorage.getItem("fleet:group-by");
    return v === "status" || v === "none" ? v : "project";
  });
  const setGroupBy = (v: "project" | "status" | "none") => { setGroupByState(v); try { localStorage.setItem("fleet:group-by", v); } catch { /* not remembered */ } };
  const [listMenu, setListMenu] = useState<{ x: number; y: number } | null>(null);
  const [confirmDeleteAll, setConfirmDeleteAll] = useState(false);
  const [confirmArchiveAll, setConfirmArchiveAll] = useState(false);
  // Project headings the user folded, remembered across launches.
  const [foldedGroups, setFoldedGroups] = useState<Set<string>>(() => {
    try { return new Set(JSON.parse(localStorage.getItem("fleet:folded-groups") || "[]")); } catch { return new Set(); }
  });
  const setFoldedGroupsAll = (names: string[]) => {
    const next = new Set(names);
    setFoldedGroups(next);
    try { localStorage.setItem("fleet:folded-groups", JSON.stringify([...next])); } catch { /* not remembered */ }
  };
  const toggleGroup = useCallback((name: string) => {
    setFoldedGroups(prev => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name); else next.add(name);
      try { localStorage.setItem("fleet:folded-groups", JSON.stringify([...next])); } catch { /* not remembered */ }
      return next;
    });
  }, []);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => { if (searchOpen) searchRef.current?.focus(); }, [searchOpen]);

  // Fetch bulk stats periodically
  useEffect(() => {
    const load = () => fetchBulkStats().then(setStatsMap).catch(() => {});
    load();
    // Pause the 10s poll while the window is hidden; refresh once on return so
    // the sidebar is current immediately instead of waiting up to a full tick.
    const iv = setInterval(() => { if (!document.hidden) load(); }, 10_000);
    const onVis = () => { if (!document.hidden) load(); };
    document.addEventListener("visibilitychange", onVis);
    return () => { clearInterval(iv); document.removeEventListener("visibilitychange", onVis); };
  }, []);

  const handleNew = useCallback(() => {
    window.dispatchEvent(new Event("fleet:new-agent"));
  }, []);

  // Archive: out of the list, kept on the server (the backend's archive).
  // What a row's menu does (lib/session-actions.ts, shared with the chat header's title menu)
  const handleArchive = useCallback((session: Session) => archiveSessionNow(session), []);
  const handlePin = useCallback((session: Session) => togglePin(session), []);
  const handleFork = useCallback((session: Session) => forkAndOpen(session), []);
  const handleStop = useCallback((session: Session) => stopAgent(session), []);
  const handleRestart = useCallback((session: Session) => restartAgent(session), []);
  const handleReset = useCallback((session: Session) => resetAgent(session), []);

  // Local-only (compose-phase) sessions stay out of the sidebar
  // list until the user sends their first message — commitDraft()
  // swaps the local entry for a real backend row at that point, the
  // `local_only` flag goes away, and the session appears here
  // naturally. Keeps the list from being polluted by abandoned drafts.
  const allAgents = sessions.filter(s =>
    s.id !== staffSessionId
    && !s.local_only
    && !spawnedSet.has(s.id)
    // Studio mode lists generation sessions through the SAME pipeline (folder
    // groups, drag-to-reorder, hover provider logo); Workspace lists agents.
    && (appMode === "studio" ? isStudioTool(s.tool) : !isStudioTool(s.tool))
  );
  const filtered  = searchVal ? allAgents.filter(s => s.title.toLowerCase().includes(searchVal.toLowerCase())) : allAgents;
  const sorted = [...filtered].sort((a, b) => {
    if (a.pinned !== b.pinned) return b.pinned ? 1 : -1;
    if (sortBy === "status") {
      const ord = { running: 0, waiting: 1, error: 2, starting: 3, idle: 4, stopped: 5 };
      return (ord[a.status as keyof typeof ord] ?? 4) - (ord[b.status as keyof typeof ord] ?? 4);
    }
    if (sortBy === "name") return a.title.localeCompare(b.title);
    return 0;
  });


  // Plain data view of the sorted list for the pure DnD planner
  // (src/lib/sidebar-dnd.ts). Workspace group = project folder — the same
  // key the visual groups render with, so what looks like one group IS one
  // drag scope.
  const dndList = useMemo(
    () => sorted.map(s => ({ id: s.id, group: folderName(s.project_path) ?? "", pinned: !!s.pinned })),
    [sorted],
  );

  const persistOrder = useCallback((next: string[]) => {
    // ── Optimistic local update first, then persist with surfaced errors ──
    // Was: N PATCH requests fired in parallel with `.catch(() => {})`.
    // If 3 of 30 PATCHes failed, the local order persisted but the
    // server had a partial order — the next 5s poll then scrambled the
    // sidebar visibly. Now: persist all of them, await Promise.all, and
    // if anything failed surface a toast so the user knows to retry.
    next.forEach((id, i) => updateSession(id, { order_idx: i } as Partial<Session>));
    Promise.allSettled(
      next.map((id, i) =>
        apiFetch(`/api/sessions/${id}`, {
          method: "PATCH",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ order_idx: i }),
        }).then(r => {
          if (!r.ok) throw new Error(`PATCH ${id} → ${r.status}`);
        })
      ),
    ).then(results => {
      const failed = results.filter(r => r.status === "rejected").length;
      if (failed > 0) {
        // Partial reorder failure — used to surface a notification toast,
        // but the notification system has been removed. Log so the failure
        // is at least visible in the console.
        console.warn(`[sidebar] Order not fully saved: ${failed} of ${next.length} agents could not be reordered.`);
      }
    });
  }, [updateSession]);

  const handleDropToPin = useCallback(() => {
    if (!dragId) return;
    const session = allAgents.find(s => s.id === dragId);
    if (session && !session.pinned) handlePin(session);
    setDragId(null); setDropPinZone(false);
  }, [dragId, allAgents, handlePin]);

  // Mirror of the pin zone: dragging a pinned session over the zone unpins
  // it, sending it back to its workspace group in the normal list.
  const handleDropToUnpin = useCallback(() => {
    if (!dragId) return;
    const session = allAgents.find(s => s.id === dragId);
    if (session?.pinned) handlePin(session);
    setDragId(null); setDropPinZone(false);
  }, [dragId, allAgents, handlePin]);

  const handleDrop = useCallback((targetId: string) => {
    if (!dragId) return;
    // Drops are workspace-scoped: the planner rejects cross-workspace
    // targets outright, reorders within a group, and translates drops
    // across the pin boundary (same workspace only) into pin / unpin.
    const plan = planSessionDrop(dndList, dragId, targetId);
    if (plan.kind === "pin" || plan.kind === "unpin") {
      const session = allAgents.find(x => x.id === plan.id);
      if (session) void handlePin(session); // handlePin toggles `pinned`
    }
    if (plan.kind === "reorder" || plan.kind === "pin" || plan.kind === "unpin") {
      persistOrder(plan.ids);
    }
    setDragId(null); setDropId(null);
  }, [dragId, dndList, allAgents, handlePin, persistOrder]);

  // Sessions started from another one in the list (parent_id) show under it,
  // not on their own; a pinned one stays in Pinned.
  const visibleIds = new Set(sorted.map(s => s.id));
  const childrenOf = new Map<string, Session[]>();
  for (const s of sorted) {
    if (!s.pinned && s.parent_id && s.parent_id !== s.id && visibleIds.has(s.parent_id)) {
      if (!childrenOf.has(s.parent_id)) childrenOf.set(s.parent_id, []);
      childrenOf.get(s.parent_id)!.push(s);
    }
  }
  const isNestedChild = (s: Session) => !s.pinned && !!s.parent_id && s.parent_id !== s.id && visibleIds.has(s.parent_id);
  const pinnedAgents = sorted.filter(s => s.pinned);
  const unpinned = sorted.filter(s => !s.pinned && !isNestedChild(s));
  const stateGroup = (s: Session) => s.status === "waiting" || waitingIds.has(s.id) || s.external_state === "needs_you" ? "Your turn"
    : s.status === "running" || s.status === "starting" || s.external_state === "working" ? "Working"
    : s.status === "error" ? "Failed" : "Idle";
  const groupByFolder = (list: Session[]) => {
    if (groupBy === "none") return list.length ? [{ name: "", items: list }] : [];
    const map = new Map<string, Session[]>();
    if (groupBy === "status") for (const k of ["Your turn", "Working", "Failed", "Idle"]) map.set(k, []);
    for (const s of list) {
      const key = groupBy === "status" ? stateGroup(s) : folderName(s.project_path) ?? "";
      if (!map.has(key)) map.set(key, []);
      map.get(key)!.push(s);
    }
    return Array.from(map.entries()).filter(([, items]) => items.length).map(([name, items]) => ({ name, items }));
  };
  const unpinnedGrouped = useMemo(() => groupByFolder(unpinned),
  // eslint-disable-next-line react-hooks/exhaustive-deps
    [sessions, searchVal, sortBy, groupBy, waitingIds]);
  // The Pin section keeps the same workspace grouping as the normal list —
  // a pinned session still appears under its workspace header.
  const pinnedGrouped = useMemo(() => groupByFolder(pinnedAgents),
  // eslint-disable-next-line react-hooks/exhaustive-deps
    [sessions, searchVal, sortBy, groupBy, waitingIds]);

  // A session with nested sessions or sub-agents, and the rows under it.
  const renderRow = (s: Session): React.ReactNode => {
    const kids = childrenOf.get(s.id) ?? [];
    const hidden = foldedNests.has(s.id);
    return (
      <div key={s.id}>
        <AgentRow {...agentRowProps(s)} nestedSessions={kids.length} nestHidden={hidden} onToggleNest={() => toggleNest(s.id)} />
        <Collapse open={!hidden}>
          <div className="agent-nest">
            {kids.map(k => <AgentRow key={k.id} {...agentRowProps(k)} depth={1} />)}
            <SubagentRows parentId={s.id} />
          </div>
        </Collapse>
      </div>
    );
  };

  // Build a 1-based shortcut index map over sorted sessions (1–9 only)
  const shortcutIndexMap = useMemo(() => {
    const map = new Map<string, number>();
    sorted.forEach((s, i) => { if (i < 9) map.set(s.id, i + 1); });
    return map;
  }, [sorted]);

  const agentRowProps = (s: Session) => ({
    session: waitingIds.has(s.id) ? { ...s, status: "waiting" as const } : s,
    // In split mode every pane's session counts as active so the
    // sidebar marks ALL of them, not just the global activeSessionId.
    // Single-view falls back to the original equality check.
    isActive: splitPaneIds.length > 1
      ? splitPaneIds.includes(s.id)
      : s.id === activeSessionId,
    stats: statsMap[s.id],
    shortcutIndex: shortcutIndexMap.get(s.id),
    onClick: () => { setMainView("fleet"); setActiveSession(s.id); },
    onPin: () => handlePin(s),
    onFork: () => handleFork(s),
    onStop: () => handleStop(s),
    onRestart: () => handleRestart(s),
    onReset: () => handleReset(s),
    onArchive: () => handleArchive(s),
    isDragging: dragId === s.id,
    isDropTarget: dropId === s.id && dragId !== s.id,
    onDragStart: (e: React.DragEvent) => {
      setDragId(s.id);
      // Cross-target drag payload for the split-pane grid (and any
      // other drop zone outside the sidebar). Sidebar-internal
      // reorder still uses dragId state; this just adds an extra
      // channel so dropping a session ONTO a chat pane works.
      e.dataTransfer.setData("application/x-fleet-session-id", s.id);
      e.dataTransfer.effectAllowed = "copyMove";
    },
    onDragOver: (e: React.DragEvent) => {
      // Workspace-scoped dragging: don't preventDefault for an illegal
      // target, so the browser shows the no-drop cursor and the row never
      // lights up as a drop target.
      if (dragId && !canDropOn(dndList, dragId, s.id)) {
        if (dropId === s.id) setDropId(null);
        return;
      }
      e.preventDefault(); setDropId(s.id);
    },
    onDrop: () => handleDrop(s.id),
    onDragEnd: () => { setDragId(null); setDropId(null); },
  });

  return (
    <SidebarShell
      chrome={false}
      scroll={false}
      navTour="sidebar-rail"
      topBarFill
      topBar={
        <>
          {/* Top left, after the traffic lights: hide the sidebar, back / forward,
              then the Map / Chat switch. The gaps between stay a drag region.
              Off macOS the title bar above has the sidebar's toggle, and the
              row holds back / forward and the switch. */}
          <div className="no-drag side-topnav">
            {!usesInAppTitleBar() && (
              <button type="button" className="side-icon" onClick={toggleSidebar} title="Hide sidebar" aria-label="Hide sidebar">
                <SidebarGlyph />
              </button>
            )}
            <NavArrow dir="back" />
            <NavArrow dir="forward" />
          </div>
          <div style={{ flex: 1 }} />
          <FleetViewSwitch onPick={() => { closeStudioComposer(); setMainView("fleet"); setActiveSession(null); }} />
        </>
      }
      aboveScroll={searchOpen && (
        /* ══ SEARCH OVERLAY ══ — fixed (non-scrolling), so it lives in the
           shell's aboveScroll slot rather than inside the Lenis scroller. */
        <div style={{ padding: "0 8px 6px", flexShrink: 0 }}>
          <div style={{
            display: "flex", alignItems: "center", gap: 7,
            padding: "5px 10px", borderRadius: 8,
            background: "var(--c-srf)", border: "1px solid var(--c-brd)",
          }}>
            <Search size={14} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
            <input
              ref={searchRef}
              value={searchVal}
              onChange={e => setSearchVal(e.target.value)}
              onKeyDown={e => { if (e.key === "Escape") { setSearchOpen(false); setSearchVal(""); } }}
              placeholder="Search…"
              style={{ flex: 1, background: "none", border: "none", outline: "none", fontSize: 12.5, color: "var(--foreground)", fontFamily: "inherit" }}
            />
            <button onClick={() => { setSearchOpen(false); setSearchVal(""); }} style={{ background: "none", border: "none", cursor: "pointer", color: "var(--c-ghost)", display: "flex", padding: 0 }}>
              <X size={14} />
            </button>
          </div>
        </div>
      )}
      footer={
        /* ══ FOOTER GROUP ══
           Settings / Get Help / Account stack tightly at the bottom. The
           shell's footer wrapper supplies flexShrink:0 + padding; we keep
           Fleet's own borderTop separator (Settings/Library have none). */
        <div style={{ borderTop: "1px solid var(--c-brd)", paddingTop: 6 }}>
          {/* Just the account row, as in the sign-in pages' sidebar; Settings,
              help and feedback open from it. */}
          <AccountFooter menu={[
            { icon: <Settings size={16} strokeWidth={1.75} />, label: "Settings", shortcut: formatShortcut(["Mod", ","]), onClick: () => window.dispatchEvent(new Event("fleet:open-settings")) },
            { icon: <HelpCircle size={16} strokeWidth={1.75} />, label: "Help", trailing: <ArrowUpRight size={14} />, onClick: openDocs },
            { icon: <MessageCircle size={16} strokeWidth={1.75} />, label: "Send feedback", onClick: () => setFeedbackOpen(true) },
          ]} />
          <FeedbackModal open={feedbackOpen} onClose={() => setFeedbackOpen(false)} />
          <StashNoticeDialog />
        </div>
      }
    >

      {/* ══ FULL SCROLL AREA — nav + sessions flow together ══
          Fleet owns its own scroller (Lenis smooth-scroll) inside the shell's
          non-overflow (scroll={false}) flex:1 area — no double scroll container. */}
      <ReactLenis className="scroll-subtle" style={{ flex: 1, overflow: "hidden", minHeight: 0, overscrollBehavior: "none" }} options={{ lerp: 0.09, smoothWheel: true, wheelMultiplier: 0.9, easing: (t: number) => 1 - Math.pow(1 - t, 4) }}>
        {/* a little air under the window buttons' row before the first page */}
        <div style={{ padding: "4px 6px 0" }}>

        {/* ── Primary nav stack ──
            One unified vertical list: action + 3 main views + utilities.
            All rows share the same SideRow metrics so the rail reads as
            a single coherent navigation surface. The active mode lifts
            onto the same surface a selected session uses, so mode and
            session selection feel like the same primitive. */}

        {/* ── Workspace / Studio mode toggle ──
            Top-level surface switch. Workspace = agent/chat experience;
            Studio = media-generation surface. */}
        {STUDIO_ENABLED && (
          <div style={{ display: "flex", gap: 4, padding: "0 3px 6px" }}>
            {(["workspace", "studio"] as const).map((m) => {
              const active = appMode === m;
              return (
                <button
                  key={m}
                  onClick={() => setAppMode(m)}
                  style={{
                    flex: 1, padding: "4px 0", fontSize: 11.5,
                    fontWeight: active ? 600 : 500,
                    borderRadius: 5,
                    border: `1px solid ${active ? "var(--c-brd)" : "transparent"}`,
                    background: active ? "var(--c-srf2)" : "transparent",
                    color: active ? "var(--c-high)" : "var(--c-med)",
                    cursor: "pointer", transition: "none",
                  }}
                  onMouseEnter={(e) => { if (!active) e.currentTarget.style.color = "var(--c-high)"; }}
                  onMouseLeave={(e) => { if (!active) e.currentTarget.style.color = "var(--c-med)"; }}
                >
                  {m === "workspace" ? "Workspace" : "Studio"}
                </button>
              );
            })}
          </div>
        )}

        {/* Create action — Workspace creates an agent session; Studio opens
            the generation composer. Fleet below is the SAME shared operations
            center in both modes. Routines / Marketplace and the session list
            differ per mode (Workspace agents vs Studio generations). */}
        {appMode === "studio" ? (
          <SideRow
            icon={<Plus size={16} strokeWidth={2.2} />}
            label="New generation"
            active={studioComposerOpen}
            onClick={() => openStudioComposer()}
          />
        ) : (
          <SideRow
            icon={<Plus size={16} strokeWidth={2.2} />}
            label="New session"
            onClick={handleNew}
            tourKey="new-agent"
          />
        )}
        {/* Search is the command palette (⌘K): sessions, pages and actions in one place */}
        <SideRow icon={<Search size={16} />} label="Search" hint={formatShortcut(["Mod", "K"])}
          onClick={() => window.dispatchEvent(new CustomEvent("fleet:cmd-palette", { detail: { action: "open" } }))} />

        {/* Real Fleet surfaces — the SAME shared operations center in both
            Workspace and Studio modes. */}
        <SideRow
          icon={<FleetGlyph working={allAgents.some(a => a.status === "running" || a.status === "starting")} />}
          label="Fleet"
          active={mainView === "fleet" && !activeSessionId && !studioComposerOpen}
          count={allAgents.length}
          onClick={() => { closeStudioComposer(); setMainView("fleet"); setActiveSession(null); }}
        />
        {/* Routines + Marketplace are Workspace-only. */}
        {appMode === "workspace" && (
          <>
            <SideRow
              icon={<Repeat size={16} />}
              label="Routines"
              active={mainView === "workflows"}
              onClick={() => { setMainView("workflows"); setActiveSession(null); }}
            />
            <SideRow
              icon={<Plug size={16} />}
              label="Plugins"
              active={mainView === "marketplace"}
              onClick={() => { setMainView("marketplace"); setActiveSession(null); }}
            />
          </>
        )}
        <SideRow icon={<Library size={16} />} label="Library"
          onClick={() => window.dispatchEvent(new Event("fleet:open-library"))} />
        {/* A clear break between the pages and the agents, then their header
            with the sort menu */}
        {/* Sessions — Studio lists generation sessions, Workspace lists agents;
            both flow through the same AgentRow / folder-group / drag-and-drop
            pipeline (the `allAgents` filter above is mode-aware). No heading:
            the projects head their agents; the sort menu shows under the
            pointer, at the list's top right. */}
        <div className="side-agents">
          {sorted.length > 0 && (
            <div className="side-agents__sort">
              <Ib title="List options" onClick={() => {
                const b = document.querySelector(".side-agents__sort")?.getBoundingClientRect();
                setListMenu(b ? { x: b.left - 196, y: b.bottom + 4 } : { x: 40, y: 200 });
              }}><MoreHorizontal size={15} /></Ib>
            </div>
          )}
          {listMenu && (
            <ListMenu x={listMenu.x} y={listMenu.y} onClose={() => setListMenu(null)}
              groupBy={groupBy} setGroupBy={setGroupBy} sortBy={sortBy} setSortBy={setSortBy}
              anyFolded={foldedGroups.size > 0}
              onFoldAll={() => { const all = unpinnedGrouped.map(g => g.name).filter(Boolean); setFoldedGroupsAll(all); }}
              onShowAll={() => setFoldedGroupsAll([])}
              count={sorted.length}
              onNew={handleNew}
              onArchiveAll={() => setConfirmArchiveAll(true)}
              onDeleteAll={() => setConfirmDeleteAll(true)} />
          )}
          {/* Archive all asks first too: there's no way to bring an archived session back yet */}
          {confirmArchiveAll && (
            <ConfirmDialog
              title={`Archive all ${sorted.length} sessions?`}
              message="Every session in the list leaves it, and one at work stops. Their messages and worktrees are kept, but nothing in Fleetify brings an archived session back into the list."
              confirmLabel="Archive all"
              onConfirm={() => { setConfirmArchiveAll(false); for (const s of sorted) handleArchive(s); }}
              onCancel={() => setConfirmArchiveAll(false)}
            />
          )}
          {confirmDeleteAll && (
            <ConfirmDialog
              title={`Delete all ${sorted.length} sessions?`}
              message="This permanently removes every session in the list, its messages and the worktree Fleetify made for it (one a terminal may be using stays). Uncommitted changes in a worktree are kept in a git stash first; ignored files and nested repositories in it are not. A session whose stash can't be made isn't deleted. This can't be undone."
              confirmLabel="Delete all"
              destructive
              onConfirm={() => {
                setConfirmDeleteAll(false);
                // as every other delete does, one session after another: the worktrees of one repository share its stash
                const all = sorted;
                void (async () => { for (const s of all) await deleteKeepingWork(s); })();
              }}
              onCancel={() => setConfirmDeleteAll(false)}
            />
          )}
            {sorted.length === 0 ? (
              !searchVal && appMode !== "studio" ? (
                // No agents yet: a quiet note on where they will show, not a link (Fleet's page has the ways to start)
                <div className="side-empty">
                  <span>Agents you start show up here, grouped by project.</span>
                </div>
              ) : (
              <div style={{ padding: "4px 10px", fontSize: 11.5, color: "var(--c-ghost)", lineHeight: 1.5 }}>
                {searchVal ? "No results." : (
                  <button onClick={openStudioComposer} style={{ background: "none", border: "none", color: "var(--c-ghost)", cursor: "pointer", fontSize: 11.5, padding: 0, fontFamily: "inherit", textAlign: "left" }}>
                    No generations yet. Create one →
                  </button>
                )}
              </div>
              )
            ) : (
              <>
                {/* ── Pinned: only when something is pinned, or while a drag
                    could pin something ── */}
                {(pinnedAgents.length > 0 || !!dragId) && (
                <div>
                  {pinnedAgents.length > 0 && <GroupHeader name="Pinned" count={pinnedAgents.length} />}
                  {/* Pinned sessions keep their workspace grouping, with the
                      project as a quiet sub-heading. */}
                  {pinnedGrouped.map(({ name, items }) => (
                    <div key={name || "__none__"}>
                      {name && pinnedGrouped.length > 1 && <div className="side-subgrp">{name}</div>}
                      {items.map(renderRow)}
                    </div>
                  ))}

                  {/* While dragging: the drop place that pins (or, for a pinned
                      session, unpins). */}
                  {!!dragId && (() => {
                    const draggingPinned = !!allAgents.find(s => s.id === dragId)?.pinned;
                    return (
                      <div
                        className={`side-pin-drop${dropPinZone ? " is-over" : ""}`}
                        onDragOver={e => { e.preventDefault(); setDropPinZone(true); }}
                        onDragLeave={() => setDropPinZone(false)}
                        onDrop={e => { e.preventDefault(); (draggingPinned ? handleDropToUnpin : handleDropToPin)(); }}
                      >
                        {draggingPinned ? <PinOff size={13} /> : <Pin size={13} />}
                        <span>{draggingPinned ? "Drop here to unpin" : "Drop here to pin"}</span>
                      </div>
                    );
                  })()}
                </div>
                )}

                {/* ── Project groups: a quiet heading that folds its agents
                    away (remembered); folded, it still shows a dot when one
                    of them is waiting on you ── */}
                {unpinnedGrouped.map(({ name, items }) => {
                  const folded = !!name && foldedGroups.has(name);
                  const asks = items.some(s => s.status === "waiting" || s.external_state === "needs_you");
                  return (
                    <div key={name || "__none__"}>
                      {name && (
                        <GroupHeader name={name} count={items.length} folded={folded} alert={folded && asks}
                          onToggle={() => toggleGroup(name)} onMenu={(x, y) => setListMenu({ x, y })} />
                      )}
                      <Collapse open={!folded}>{items.map(renderRow)}</Collapse>
                    </div>
                  );
                })}
              </>
            )}
        </div>

        {/* The sessions of the other places the backend shows read-only,
            one section each. Nothing unless the backend has any. */}
        {appMode === "workspace" && <SessionBackendsSections search={searchVal} />}

        {/* Open sessions on the account's other desktops, read-only: they
            run on those machines. Hidden when there are none. */}
        {appMode === "workspace" && <OtherDevicesSection search={searchVal} />}
        </div>
      </ReactLenis>
    </SidebarShell>
  );
}
