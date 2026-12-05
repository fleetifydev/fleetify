import { createPortal } from "react-dom";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";
import { Activity as ActivityIcon, ArrowUp, Check, ChevronsDownUp, ChevronsUpDown, Copy, Crosshair, ExternalLink, Hand, Keyboard, Maximize2, Minus, Plus, Reply, Scan, X } from "lucide-react";
import { useChatStore } from "@/stores/chat-store";
import { archiveSession, fetchMessages } from "@/lib/api";
import { useAppStore } from "@/stores/app-store";
import { parseStoredMessages } from "@/lib/session-messages";
import { usePinnedSessions } from "@/lib/session-pins";
import { LogoMark } from "@/components/brand/logo-mark";
import { folderName } from "@/lib/utils";
import type { Session } from "@/types/session";
import { CAM, decide, drifted, initialPolicy, type Base, type CamEvent, type Cmd, type Ctx, type PolicyState } from "./camera-policy";
import { planFlight, stepFlight, type Flight, type View } from "./camera-flight";
import { FaceCtx, faceRoom, type FaceRoom } from "./card-face";
import { buildColumns, flatColumns, layoutBranches, nodeState, spillColumns, stackRows, STATE_RANK, TREE, type BranchOutput, type NodeState, type Placed, type TreeRow, type TreeSession } from "./roots-layout";
import { C_ORANGE, C_RED, FleetLine, NowCtx, SessionCard, SubagentCard, filesTouched, hasPending, kindOf, lastText, logOf, planOf, sessionActions, targetOf, useTicker } from "./fleet-cards";
import { gist, inWords, modelName } from "./fleet-text";
import { fleetUse, lineOfUse, pickView, useUsageStore } from "@/stores/usage-store";
import { useMetrics } from "@/stores/metrics-store";
import { useShallow } from "zustand/react/shallow";
import { activityOf, matchSessions, type Command, type Findable } from "./fleet-commands";
import { navigate, navMap, type Dir } from "./fleet-nav";
import { CAM_MODES, ISLAND_STYLES, LOOKS, useCamMode, useFleetLook, useIslandStyle, type CamMode, type Look } from "./fleet-look";
import { useHistoryLoading } from "./dive-store";
import { demoAct, isDemo, useFleetDemo } from "./demo-fleet";
import { FleetIsland, type IslandAgent, type IslandDetail, type IslandLive, type IslandNeed } from "./fleet-island";
import { ActionBar, ActivityPanel, AgentFacts, AgentLead, FilterBar, Kbd, KeyLine, Palette, type Filter } from "./fleet-tools";
import { wsManager } from "@/services/ws-manager";

/** Fleet's home: a tree that grows out of Fleetify's mark. Projects branch to
 *  the left and right of the mark, each along its own lane; each project's
 *  sessions hang off its trunk, and the sessions and sub-agents they started
 *  hang off them. The cards (fleet-cards.tsx) tell the whole story and take
 *  every decision; the canvas pans, zooms and flies to any card. */

// a card that changes state rings once in its colour; work in hand rings in the plain light, not a colour of its own
const STATE_COLOR: Record<NodeState, string> = { needs: C_ORANGE, failed: C_RED, working: "rgba(235,235,240,.7)", done: "rgba(160,160,160,.6)" };

interface Props {
  sessions: Session[];
  /** enter a session: its full chat opens beside the map (null closes it) */
  onOpen: (id: string | null) => void;
  /** leave Fleet for the session's own page */
  onLeave?: (id: string) => void;
  /** the session whose chat is open beside the map */
  panelId?: string | null;
  /** places in the window's header for Fleet's toolbars, in line with the title; without them the toolbars float over the canvas */
  head?: { left: HTMLElement | null; right: HTMLElement | null; mid?: HTMLElement | null };
  /** a place on top of the composer: the selected card's bar docks there */
  dock?: HTMLElement | null;
  /** who the composer talks to: the card selected, the cards picked, every working agent; none means Fleet itself */
  onTarget?: (ids: string[] | null, label: string) => void;
  /** Fleet's own session, whose conversation shows under the hub */
  fleetSessionId?: string | null;
}

/* ── the hub ─────────────────────────────────────────────────────────── */


/* The hub is Fleetify's own lockup, the mark beside the wordmark, plain, with nothing around it. */
const MARK = 30;
/** The lockup's box: the cables meet it at its sides, level with its middle. */
const LOCK = { w: 132, h: 40 };
/** Where the lockup's middle sits inside the hub node, and how far its sides reach, px. */
const HUB_CORE = { cy: LOCK.h / 2, half: LOCK.w / 2 + 10 };

type Pick = "needs" | "failed" | "working";
/** Fleetify at the middle of the map: its mark alone (the counts live in the island at the top) */
function Hub({ counts, markRef, fleetBusy, thread }: { counts: Record<NodeState, number>; markRef: RefObject<HTMLDivElement | null>; fleetBusy?: boolean; thread?: ReactNode }) {
  return (
    <>
      <Lockup working={counts.working > 0 || !!fleetBusy} markRef={markRef} />
      {thread}
    </>
  );
}

/** Fleetify's lockup, the one the app uses everywhere (<Logo>): the mark beside
 *  the bold wordmark. Its motion is quiet: the bars draw in from the left and the
 *  word follows; while agents work a slow, soft wave of light passes down the
 *  bars; on hover the two shorter bars reach out, the way a click on it reaches
 *  for the whole fleet. Same geometry as <LogoMark>. */
function Lockup({ working, markRef }: { working: boolean; markRef: RefObject<HTMLDivElement | null> }) {
  const bars = [{ y: 4, w: 18, o: 1 }, { y: 10.5, w: 11, o: 0.85 }, { y: 17, w: 7, o: 0.7 }];
  return (
    <div ref={markRef} className={`fr-lockup${working ? " is-working" : ""}`} style={{ width: LOCK.w, height: LOCK.h }} role="img" aria-label="Fleetify"
      title="Click: back to the middle · double-click: close every card">
      <svg className="fr-mark" viewBox="0 0 24 24" width={MARK} height={MARK} aria-hidden>
        {bars.map((b, i) => <rect key={b.y} className={`b${i + 1}`} x={3} y={b.y} width={b.w} height={3} rx={1.5} fill="currentColor" style={{ ["--o" as string]: b.o }} />)}
      </svg>
      <span className="fr-wordmark">Fleetify</span>
    </div>
  );
}

/** The camera over the tree: where it looks, how close, and where it is heading. */
interface Cam { x: number; y: number; s: number; vx: number; vy: number; init: boolean; userAt: number }
type Who = "user" | "auto";
/** How long the camera keeps its hands off after the user steers, ms. */
const ZOOM = { min: 0.3, max: 2, step: 1.25 };
/** Below this a card cannot be read, so the camera counts it as not shown and will close in on it. */
const READ_Z = 0.8;
/** How far past full size fitting the whole map may go, so a small fleet fills the page. */
const FIT_MAX = 1.25;
/** Room the toolbars take along the top of the view, px: nothing is framed under them. */
const SAFE_TOP = 16;
/** Render a toolbar into the header's slot when there is one, else in place. */
const inHead = (slot: HTMLElement | null | undefined, node: ReactNode) => (slot ? createPortal(node, slot) : node);
/** Room the composer takes at the bottom of the view, px. */
const COMPOSER = 130;
/** A card's title: the size it aims to read at on screen, px, and the least and most it is drawn at on the
 *  map. The most is what a closed card (112px) holds with its three rows without growing. */
const FACE_TEXT = 13, FACE_MIN = 6, FACE_MAX = 22;
/** A closed card's height, px: globals.css draws it this tall (`.fr-srow-main` in Metro), and the layout reads it. */
const CARD_H = 112;
/** The room a closed card's face has, px: the card less its padding (12px above and below) and 2px to spare. */
const FACE_ROOM = CARD_H - 26;
/** Height the selected card's bar adds on top of the composer, px. */
const DOCK_H = 76;

/* ── the tree ────────────────────────────────────────────────────────── */

/** A node's motion: where it is, how fast it moves, where it is going, and
 *  when it may start to show (a staggered entrance). */
interface Motion { x: number; y: number; vx: number; vy: number; tx: number; ty: number; showAt: number; shown: boolean; u: number; ex: number }
interface Draw { at: number; dur: number; done: boolean }
/** A spark: one new step, carried from its card up the branch to the hub. */
interface Spark { id: string; born: number }
const TASK = "task:";
type Edge = "top" | "bottom" | "left" | "right";
const EDGES: Edge[] = ["top", "bottom", "left", "right"];
const EDGE_TURN: Record<Edge, number> = { top: 0, right: 90, bottom: 180, left: 270 };
const worst = (states: NodeState[]): NodeState =>
  states.includes("needs") ? "needs" : states.includes("failed") ? "failed" : states.includes("working") ? "working" : "done";
const ease = (u: number) => 1 - Math.pow(1 - Math.min(1, Math.max(0, u)), 3);
const easeInOut = (u: number) => { const x = Math.min(1, Math.max(0, u)); return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2; };
const SPRING = { k: 220, c: 2 * Math.sqrt(220) };
const APPEAR_MS = 480;
/** the dot grid's spacing behind the map, in world px */
const GRID = 28;
const easeOut = (u: number) => 1 - Math.pow(1 - Math.min(1, Math.max(0, u)), 2.4);
/** an ease-out that overshoots a touch and settles: the mark's arrival */
const easeOutBack = (u: number) => { const x = Math.min(1, Math.max(0, u)), c = 1.4; return 1 + (c + 1) * Math.pow(x - 1, 3) + c * Math.pow(x - 1, 2); };
/** The opening, in ms, per look: the mark alone first, then its roots, then each project's branches and
 *  cards. Light beams is quick, Circuit routes out step by step, Living roots grows slowly. */
const INTRO_BY: Record<Look, { HUB_MS: number; ROOT_AT: number; STAGGER: number; ROOT_MS: number; ROW_STAGGER: number; BRANCH_MS: number }> = {
  metro: { HUB_MS: 620, ROOT_AT: 400, STAGGER: 110, ROOT_MS: 780, ROW_STAGGER: 90, BRANCH_MS: 440 },
  studio: { HUB_MS: 680, ROOT_AT: 380, STAGGER: 90, ROOT_MS: 820, ROW_STAGGER: 80, BRANCH_MS: 520 },
  classic: { HUB_MS: 620, ROOT_AT: 420, STAGGER: 120, ROOT_MS: 760, ROW_STAGGER: 95, BRANCH_MS: 460 },
  beams: { HUB_MS: 560, ROOT_AT: 380, STAGGER: 70, ROOT_MS: 520, ROW_STAGGER: 70, BRANCH_MS: 340 },
  circuit: { HUB_MS: 700, ROOT_AT: 560, STAGGER: 110, ROOT_MS: 760, ROW_STAGGER: 110, BRANCH_MS: 420 },
  roots: { HUB_MS: 760, ROOT_AT: 600, STAGGER: 150, ROOT_MS: 1150, ROW_STAGGER: 130, BRANCH_MS: 640 },
};
const SPARK_MS = 1100;
const SPARK_POOL = 14;
/** a small stable number for a string, to spread things out without randomness */
const hashOf = (s: string) => { let h = 0; for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0; return Math.abs(h); };
/** The monotonic clock the camera keeps its hands-off time on. */
const clockNow = () => performance.now();
/** Wall-clock time, for what is compared with message and step times. */
const wallNow = () => Date.now();
const projectOf = (s: Session) => (s.project_path ? folderName(s.project_path) : "No project");

/** The agents' chat state as the map reads it: live, or, while an agent's page is open in front of it, at most
 *  twice a second (with the latest always delivered), so a streaming reply does not re-render the whole map per token. */
function useMapChat(slow: boolean) {
  const live = useChatStore(s => (slow ? null : s.sessions));
  const [held, setHeld] = useState(() => useChatStore.getState().sessions);
  useEffect(() => {
    if (!slow) return;
    let t = 0;
    const flush = () => { t = 0; setHeld(useChatStore.getState().sessions); };
    flush();
    const unsub = useChatStore.subscribe((s, p) => { if (s.sessions !== p.sessions && !t) t = window.setTimeout(flush, 500); });
    return () => { unsub(); window.clearTimeout(t); };
  }, [slow]);
  return live ?? held;
}

export function FleetRoots({ sessions, onOpen, onLeave, panelId, head, dock, onTarget, fleetSessionId }: Props) {
  // dived, the map is out of sight behind the page: it stops ticking, stops following the window's size and
  // takes the agents' news in slowly, so the page in front has the frames to itself
  const dived = !!panelId;
  const now = useTicker(dived);
  // the house style being tried: its geometry and timing are read here, its paint in globals.css
  const look = useFleetLook(s => s.look);
  const islandStyle = useIslandStyle(s => s.style);
  const demoOn = useFleetDemo(s => s.on);
  const lookRef = useRef(look);
  useLayoutEffect(() => { lookRef.current = look; });
  const intro = () => INTRO_BY[lookRef.current];
  const viewRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const [field, setField] = useState({ w: 0, h: 0 });
  const divedRef = useRef(dived);
  useLayoutEffect(() => { divedRef.current = dived; });
  useEffect(() => {
    const el = viewRef.current;
    if (!el) return;
    // the right panel opens and closes while dived: the map is not laid out for it, and catches up on the way back
    const ro = new ResizeObserver(([e]) => { if (e && !divedRef.current) setField({ w: e.contentRect.width, h: e.contentRect.height }); });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => {
    const el = viewRef.current;
    if (dived || !el) return;
    const w = el.clientWidth, h = el.clientHeight;
    setField(f => (f.w === w && f.h === h ? f : { w, h }));
  }, [dived]);
  // the code highlighter is built once, slowly: build it while the map sits idle, not the first time a page with code opens
  useEffect(() => {
    const go = () => { void import("@/lib/shiki").then(m => m.getHighlighter()).catch(() => {}); };
    // WebKit has no idle callback: a pause after the map has settled does instead
    const idle = typeof window.requestIdleCallback === "function";
    const id = idle ? window.requestIdleCallback(go, { timeout: 4000 }) : window.setTimeout(go, 2500);
    return () => { if (idle) window.cancelIdleCallback(id); else window.clearTimeout(id); };
  }, []);

  const chat = useMapChat(panelId != null && panelId !== "fleet");
  const usage = useUsageStore(useShallow(pickView));
  const liveNow = useUsageStore(s => s.live);
  // each account's sign-in (billing, plan), read from its CLI: on opening, then now and then
  useEffect(() => {
    void useUsageStore.getState().loadAuth();
    const t = window.setInterval(() => { void useUsageStore.getState().loadAuth(); }, 15 * 60_000);
    return () => window.clearInterval(t);
  }, []);
  const byId = useMemo(() => new Map(sessions.map(s => [s.id, s])), [sessions]);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  // cards opened or closed by hand; the rest follow defaultOpen (a waiting card opens while selected)
  const [flip, setFlip] = useState<Map<string, boolean>>(new Map());

  const tree = useMemo(() => sessions.map<TreeSession>(s => {
    const cs = chat[s.id];
    return {
      id: s.id,
      project: projectOf(s),
      state: nodeState(s.status, hasPending(cs), !!cs?.isStreaming),
      parentId: s.parent_id,
      createdAt: new Date(s.created_at).getTime() || 0,
    };
  }), [sessions, chat]);
  // how each agent performs, read while the map is open; the ids at work change as a turn starts or ends, and a
  // turn that ends is read again soon after, so its card shows it
  useMetrics(true, tree.filter(t => t.state === "working").map(t => t.id).join(" "));

  // sessions only: a session's sub-agents live inside its card (a strip of them closed, a list open), not as
  // rows of their own, which stacked a column of near-identical cards under every agent that fans out
  // Metro keeps a project's cards on one edge: no card steps in under the one that started it
  const columns = useMemo(() => {
    // a busy project spills into further stacks beside it, so it spreads across the page instead of running
    // down one side; split before Metro flattens the rows, so a session stays in the stack of the one that
    // started it. How tall a stack may run is what the view holds at the zoom the whole fleet will be shown at.
    const c = buildColumns(tree, expanded), total = c.reduce((a, col) => a + col.rows.length, 0);
    const split = field.h && field.w ? spillColumns(c, stackRows(total, field.w, Math.max(200, field.h - COMPOSER), look === "metro" ? CARD_H : undefined)) : c;
    return look === "metro" ? flatColumns(split) : split;
  }, [tree, expanded, look, field.h, field.w]);

  // a project whose only session carries its own name needs no label: the row stands for both
  const merged = useMemo(() => {
    const m = new Set<string>();
    const norm = (x: string) => x.toLowerCase().replace(/[^a-z0-9]/g, "");
    for (const c of columns) {
      if (c.rows.length !== 1 || c.doneFolded) continue;
      const one = byId.get(c.rows[0]!.id);
      if (one && norm(one.title || "") === norm(c.name)) m.add(c.project);
    }
    return m;
  }, [columns, byId]);

  const projState = useMemo(() => {
    const m = new Map<string, NodeState>();
    for (const c of columns) m.set(c.project, worst(tree.filter(t => t.project === c.name).map(t => t.state)));
    return m;
  }, [columns, tree]);

  // a row shows its details when it needs the user; any row opens or folds by hand
  // a card waiting on the user opens by itself when it is selected; any card opens or closes by hand
  /** the card opened by hand while selected: it stays open while it is selected, and closes when you move on */
  const [selOpen, setSelOpen] = useState<string | null>(null);
  const defaultOpen = (id: string, state: NodeState) => sel === `s:${id}` && (state === "needs" || selOpen === id);
  const isOpen = (id: string, state: NodeState) => flip.get(id) ?? defaultOpen(id, state);
  // a card the user picked holds the camera: the autopilot waits until they let it go
  const userPick = useRef<string | null>(null);
  // opening a card brings all of it into view once it has laid out
  const pendingFocus = useRef<string | null>(null);
  const toggle = (id: string, state: NodeState) => {
    if (!isOpen(id, state)) {
      pendingFocus.current = `s:${id}`; setSel(`s:${id}`); userPick.current = `s:${id}`; setSelOpen(id);
      setFlip(f => { if (!f.has(id)) return f; const n = new Map(f); n.delete(id); return n; });
      return;
    }
    if (userPick.current === `s:${id}`) userPick.current = null;
    if (selOpen === id) setSelOpen(null);
    // whatever else held it open (it asks, or it was opened with others), closed by hand it stays closed
    setFlip(f => new Map(f).set(id, false));
  };

  const counts = { needs: 0, failed: 0, working: 0, done: 0 } as Record<NodeState, number>;
  for (const t of tree) counts[t.state]++;

  // a session not opened since the app started has no messages in memory: load
  // its latest ones, so its card can show what it asked, did, changed and said
  // the app empties transcripts no chat view shows; Fleet shows these, so it holds them
  usePinnedSessions(sessions.map(s => s.id));
  const tried = useRef(new Map<string, number>());
  useEffect(() => {
    let cancelled = false;
    const t = Date.now();
    // a failed load is tried again after a while; a loaded one never again
    const todo = sessions.filter(s => !s.local_only && t - (tried.current.get(s.id) ?? 0) > 30000 && !useChatStore.getState().sessions[s.id]?.messages.length);
    todo.forEach(s => tried.current.set(s.id, t));
    void (async () => {
      for (let i = 0; i < todo.length && !cancelled; i += 3) {
        await Promise.all(todo.slice(i, i + 3).map(async s => {
          const mark = useHistoryLoading.getState().mark;
          mark(s.id, true);
          try {
            const rows = await fetchMessages(s.id, { limit: 40 });
            const st = useChatStore.getState();
            if (cancelled || !Array.isArray(rows) || !rows.length || st.sessions[s.id]?.messages.length) return;
            st.setMessages(s.id, parseStoredMessages(rows));
          } catch { /* tried again later; meanwhile the card shows its live state */ }
          finally { mark(s.id, false); }
        }));
      }
    })();
    return () => { cancelled = true; };
  }, [sessions]);

  // measure every node, lay the tree out, and let a frame loop spring nodes and lines there
  const els = useRef(new Map<string, HTMLDivElement>());
  // node sizes as last measured, so the frame loop never reads layout
  const sizes = useRef(new Map<string, { w: number; h: number }>());
  const layStamp = useRef(0);
  const motion = useRef(new Map<string, Motion>());
  const draws = useRef(new Map<string, Draw>());
  const [lay, setLay] = useState<BranchOutput | null>(null);
  const layRef = useRef<BranchOutput | null>(null);
  const laidOut = useRef(false);
  const reduce = useMemo(() => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches, []);
  const [measureTick, setMeasureTick] = useState(0);
  const markRef = useRef<HTMLDivElement>(null);
  const cam = useRef<Cam>({ x: 0, y: 0, s: 1, vx: 0, vy: 0, init: false, userAt: -Infinity });
  const flight = useRef<Flight | null>(null);
  const fieldRef = useRef(field);
  useEffect(() => { fieldRef.current = field; }, [field]);
  const [zoom, setZoom] = useState(1);
  const zoomShown = useRef(100);
  /** how much a closed card holds at the camera's zoom (card-face.tsx), as the frame loop last set it */
  const [faceRoomAt, setFaceRoomAt] = useState<FaceRoom>({ u: 0, m: 0 });
  const faceAt = useRef<FaceRoom>({ u: 0, m: 0 });

  // ── what the user is doing, read by the camera policy (refs only: no re-renders)
  const sig = useRef({
    lastSteerAt: -Infinity, lastPointerAt: -Infinity, px: 0, py: 0, pointerIn: false,
    hoverId: null as string | null, hoverSince: 0, scrollAt: -Infinity, typing: false, selecting: false,
    pointerDown: false, visible: true, focused: true, lastInputAt: 0, hiddenAt: null as number | null,
  });
  const pol = useRef<PolicyState>(initialPolicy());
  const lastLayoutAt = useRef(0);

  // ── the camera: pan, zoom, fit everything, focus one card
  const clampZ = (z: number) => Math.min(ZOOM.max, Math.max(ZOOM.min, z));
  /** The bar docked on the composer makes it taller: the camera frames above both. */
  const dockedBar = useRef(false);
  /** how much of the bottom Fleet's composer covers, measured (it grows with what is docked in it), with a little air */
  const cover = useRef<number | null>(null);
  const covered = () => cover.current ?? COMPOSER + (dockedBar.current ? DOCK_H : 0);
  useEffect(() => {
    let ro: ResizeObserver | null = null, raf = 0, tries = 0;
    const attach = () => {
      const view = viewRef.current, comp = document.querySelector<HTMLElement>("[data-fleet-composer]");
      if (!view || !comp) { if (tries++ < 60) raf = requestAnimationFrame(attach); return; }
      const fit = () => {
        const v = view.getBoundingClientRect(), c = comp.getBoundingClientRect();
        cover.current = c.height ? Math.max(60, v.bottom - c.top + 14) : null;
        layStamp.current++;
      };
      fit();
      ro = new ResizeObserver(fit);
      ro.observe(comp); ro.observe(view);
    };
    attach();
    return () => { cancelAnimationFrame(raf); ro?.disconnect(); };
  }, []);
  const viewH = () => Math.max(200, field.h - covered());
  /** The camera as (centre, width) in the world, the way flights are planned. */
  const safeCY = () => SAFE_TOP + (viewH() - SAFE_TOP) / 2;
  const toView = (x: number, y: number, s: number): View => [(field.w / 2 - x) / s, (safeCY() - y) / s, field.w / s];
  /** where a move to (tx, ty, ts) really lands: the zoom within its range, and some of the map always in view */
  const clampCam = (tx: number, ty: number, ts: number): [number, number, number] => {
    const L = layRef.current;
    const w = L?.width ?? 0, h = L?.height ?? 0, m = 120;
    ts = clampZ(ts);
    return [Math.min(field.w - m, Math.max(m - w * ts, tx)), Math.min(field.h - m, Math.max(m - h * ts, ty)), ts];
  };
  const moveTo = (tx: number, ty: number, ts: number, animate: boolean, who: Who = "user") => {
    const c = cam.current;
    [tx, ty, ts] = clampCam(tx, ty, ts);
    if (who === "user") {
      const t = clockNow();
      c.userAt = t; sig.current.lastSteerAt = t; sig.current.lastInputAt = t;
      pol.current = decide(pol.current, { type: "steer" }, policyCtx(t))[0];
      setCamBase(pol.current.base);
    } else if (!flight.current && Math.abs(tx - c.x) < 24 && Math.abs(ty - c.y) < 24 && Math.abs(ts - c.s) < 0.02) return;
    c.vx = 0; c.vy = 0;
    if (animate) flight.current = planFlight(toView(c.x, c.y, c.s), toView(tx, ty, ts), who, clockNow(), reduce);
    else { flight.current = null; Object.assign(c, { x: tx, y: ty, s: ts }); }
  };
  const zoomAt = (px: number, py: number, z: number, animate: boolean) => {
    const c = cam.current;
    const k = clampZ(z) / c.s;
    moveTo(px - (px - c.x) * k, py - (py - c.y) * k, c.s * k, animate);
  };
  /** Automatic moves land on whole steps, so two reframes of the same thing ask for the same zoom and the
   *  camera does not creep a percent at a time. */
  const stepZ = (z: number) => Math.round(z * 20) / 20;
  /** What an automatic move should really zoom to. A camera that recomputes the perfect zoom every time pumps
   *  in and out while nothing important changed; this one keeps the zoom it has and only pans, and changes it
   *  only when what it must show no longer fits, or has shrunk so far into the view that it is worth closing in. */
  const steadyZ = (want: number, who: Who) => {
    const cur = cam.current.s;
    if (who !== "auto" || !cur) return stepZ(want);
    // it no longer fits at this zoom: pull back to where it does
    if (want < cur - 0.001) return stepZ(want);
    // too far out to read a card: come in
    if (cur < READ_Z && want >= READ_Z) return stepZ(want);
    // it fits with room to spare: only a real gain is worth closing in
    return want > cur * 1.3 ? stepZ(want) : cur;
  };
  const zoomFull = () => zoomBy(1 / cam.current.s);
  const zoomBy = (f: number) => { const c = cam.current; zoomAt(field.w / 2, safeCY(), c.s * f, true); };
  /** The box the map's parts really fill. The stage around them is at least as wide as the view, so there is
   *  room to pan; framing the stage instead would push a fleet that sits on one side off to one edge. */
  const mapBox = (): Placed | null => {
    const L = layRef.current;
    if (!L) return null;
    const bs: Placed[] = [L.hub, ...Object.values(L.heads), ...Object.values(L.rows), ...Object.values(L.folds)];
    const x0 = Math.min(...bs.map(b => b.x)), y0 = Math.min(...bs.map(b => b.y));
    return { x: x0, y: y0, w: Math.max(...bs.map(b => b.x + b.w)) - x0, h: Math.max(...bs.map(b => b.y + b.h)) - y0 };
  };
  /** the whole map in view, centred on what it actually holds */
  const fitView = (): [number, number, number] | null => {
    const b = mapBox();
    if (!b) return null;
    const room = viewH() - SAFE_TOP - 24;
    // a small fleet may come in past full size rather than sit as a stamp in the middle of an empty page,
    // but only a quarter past: the cards are drawn for 100 %
    const z = clampZ(Math.min(FIT_MAX, (field.w - 48) / b.w, room / b.h));
    const y = b.h * z <= room ? safeCY() - (b.y + b.h / 2) * z : SAFE_TOP - b.y * z;
    return [field.w / 2 - (b.x + b.w / 2) * z, y, z];
  };
  const fit = (who: Who = "user") => {
    const v = fitView();
    if (v) moveTo(v[0], v[1], v[2], true, who);
  };
  const focus = (id: string, who: Who = "user") => {
    const p = motion.current.get(id), el = els.current.get(id);
    if (!p || !el) return;
    // a card still opening counts at the height it is growing to
    const grow = el.querySelector<HTMLElement>(".fr-collapse.is-open"), inner = grow?.firstElementChild as HTMLElement | null;
    const w = el.offsetWidth, h = el.offsetHeight + (grow && inner ? Math.max(0, inner.scrollHeight - grow.offsetHeight) : 0);
    // the card and Fleetify's mark together, both clear of the toolbars along the top,
    // so the way back is always in sight; full size when they fit
    const hp = motion.current.get("fleet"), he = els.current.get("fleet");
    const top = SAFE_TOP, room = viewH() - top - 24;
    const box = { x0: p.tx, y0: p.ty, x1: p.tx + w, y1: p.ty + h };
    if (hp && he && id !== "fleet") {
      const withHub = { x0: Math.min(box.x0, hp.tx), y0: Math.min(box.y0, hp.ty), x1: Math.max(box.x1, hp.tx + he.offsetWidth), y1: Math.max(box.y1, hp.ty + HUB_CORE.cy * 2 + 30) };
      const zHub = Math.min(1, (field.w - 80) / (withHub.x1 - withHub.x0), room / (withHub.y1 - withHub.y0));
      if (zHub >= 0.6) Object.assign(box, withHub);
    }
    const bw = box.x1 - box.x0, bh = box.y1 - box.y0;
    // automatic moves stay between 50 % and 100 %: cards are drawn for 100 %, and below half they cannot be read
    const z = clampZ(steadyZ(Math.min(1, (field.w - 80) / bw, Math.max(who === "auto" ? 0.8 : 0.6, room / bh)), who));
    const y = bh * z <= room ? top + room / 2 - (box.y0 + bh / 2) * z : top - box.y0 * z;
    moveTo(field.w / 2 - (box.x0 + bw / 2) * z, y, z, true, who);
  };
  /** The boxes of everything still at work: the hub, their heads and their cards. */
  const liveBoxes = (): Placed[] => {
    const L = layRef.current;
    if (!L) return [];
    const bs: Placed[] = [L.hub];
    for (const c of columns) for (const r of c.rows) {
      if (r.state === "done") continue;
      const b = L.rows[r.id], hd = L.heads[c.project];
      if (b) bs.push(b);
      if (hd) bs.push(hd);
    }
    return bs;
  };
  // every agent still at work, and the hub, in view
  /** The overview: every agent still at work and the hub; with none at work, the whole map. */
  const liveView = (atZ?: number): [number, number, number] | null => {
    const bs = liveBoxes();
    if (bs.length <= 1) return fitView();
    const x0 = Math.min(...bs.map(b => b.x)), y0 = Math.min(...bs.map(b => b.y));
    const w = Math.max(...bs.map(b => b.x + b.w)) - x0, h = Math.max(...bs.map(b => b.y + b.h)) - y0;
    const room = viewH() - SAFE_TOP - 24;
    const z = atZ ?? clampZ(Math.max(0.5, Math.min(1, (field.w - 80) / w, room / h)));
    const y = h * z <= room ? safeCY() - (y0 + h / 2) * z : SAFE_TOP - y0 * z;
    return [field.w / 2 - (x0 + w / 2) * z, y, z];
  };
  /** The overview as the camera would really take it: the same frame, at a zoom it is willing to keep. */
  const liveFrame = (): [number, number, number] | null => {
    const v = liveView();
    return v ? liveView(clampZ(steadyZ(v[2], "auto"))) : null;
  };
  const frameLive = () => {
    const v = liveFrame();
    if (v) moveTo(v[0], v[1], v[2], true, "auto");
  };
  // the mark in the middle of the view; the camera is handed back to the policy
  const centerHub = () => {
    userPick.current = null;
    const p = motion.current.get("fleet"), el = els.current.get("fleet"), c = cam.current;
    if (!p || !el) return;
    const z = clampZ(Math.min(1, Math.max(0.7, c.s)));
    moveTo(field.w / 2 - (p.tx + el.offsetWidth / 2) * z, safeCY() - (p.ty + HUB_CORE.cy) * z, z, true, "auto");
    c.userAt = -Infinity; sig.current.lastSteerAt = -Infinity;
    pol.current = { ...pol.current, base: "overview", attendId: null, answeredAt: null };
    setCamBase("overview");
  };
  // one side of the map in view: the hub and every project branching to that side
  const fitSide = (side: "left" | "right") => {
    const L = layRef.current;
    if (!L) return;
    const bs = [L.hub, ...columns.filter(c => L.sides[c.project] === side).flatMap(c => [L.heads[c.project], ...c.rows.map(r => L.rows[r.id]), L.folds[c.project]])].filter((b): b is Placed => !!b);
    const x0 = Math.min(...bs.map(b => b.x)), y0 = Math.min(...bs.map(b => b.y));
    const w = Math.max(...bs.map(b => b.x + b.w)) - x0, h = Math.max(...bs.map(b => b.y + b.h)) - y0;
    const room = viewH() - SAFE_TOP - 24;
    const z = clampZ(Math.max(0.5, Math.min(1, (field.w - 80) / w, room / h)));
    const y = h * z <= room ? safeCY() - (y0 + h / 2) * z : SAFE_TOP - y0 * z;
    moveTo(field.w / 2 - (x0 + w / 2) * z, y, z, true);
  };
  /** Every stack of one project: a busy project spills into more than one, and they belong together. */
  const stacksOf = (project: string) => {
    const name = columns.find(c => c.project === project)?.name ?? project;
    return columns.filter(c => c.name === name);
  };
  // a whole project in view: its head, its trunk and every card on it, across all its stacks
  const fitProject = (project: string) => {
    const L = layRef.current, cols = stacksOf(project);
    if (!L || !cols.length) return;
    const bs = cols.flatMap(col => [L.heads[col.project], ...col.rows.map(r => L.rows[r.id]), L.folds[col.project]]).filter((b): b is Placed => !!b);
    if (!bs.length) return;
    const x0 = Math.min(...bs.map(b => b.x)), y0 = Math.min(...bs.map(b => b.y));
    const w = Math.max(...bs.map(b => b.x + b.w)) - x0, h = Math.max(...bs.map(b => b.y + b.h)) - y0;
    const room = viewH() - SAFE_TOP - 24;
    let z = clampZ(Math.min(1, (field.w - 80) / w, room / h));
    if (z < 0.7) z = clampZ(Math.min(1, (field.w - 80) / w));
    const y = h * z <= room ? safeCY() - (y0 + h / 2) * z : SAFE_TOP - y0 * z;
    moveTo(field.w / 2 - (x0 + w / 2) * z, y, z, true);
  };
  // what waits on the user, in the tree's order; the waiting button and N walk through it
  const waiting = columns.flatMap(c => c.rows.filter(r => (r.state === "needs" || r.state === "failed") && !r.id.startsWith(TASK)).map(r => r.id));
  const waitIdx = useRef(-1);
  const [sel, setSel] = useState<string | null>(null);
  /** The selection, for the frame loop and for timers that check it later. */
  const selRef = useRef<string | null>(null);
  /** Where the selection has been, for Backspace. */
  const history = useRef<string[]>([]);
  /** Select a node. A jump frames it (with the hub when they fit); a walk moves the camera only as far as needed. */
  const select = (id: string, how: "jump" | "walk" = "jump") => {
    if (sel && sel !== id) { history.current.push(sel); if (history.current.length > 40) history.current.shift(); }
    setSel(id); userPick.current = id.startsWith("s:") ? id : null;
    if (id === "fleet") centerHub();
    else if (how === "walk") ensureVisible(id);
    else focus(id);
  };
  /** The game camera: a card already in view keeps the camera still; one near or past the edge brings the view along just enough. */
  const ensureVisible = (id: string) => {
    const p = motion.current.get(id), b = sizes.current.get(id), c = cam.current;
    if (!p || !b) return;
    if (c.s < 0.7) { focus(id); return; }
    const m = 48, top = SAFE_TOP + m, bottom = viewH() - m, left = m, right = field.w - m;
    const x0 = c.x + p.tx * c.s, y0 = c.y + p.ty * c.s, x1 = x0 + b.w * c.s, y1 = y0 + Math.min(b.h * c.s, bottom - top);
    let dx = 0, dy = 0;
    if (x0 < left) dx = left - x0; else if (x1 > right) dx = right - x1;
    if (y0 < top) dy = top - y0; else if (y1 > bottom) dy = bottom - y1;
    if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
    moveTo(c.x + dx, c.y + dy, c.s, true);
  };
  /** Tab and N walk what waits on the user, from wherever the selection is. */
  const stepWaiting = (d: 1 | -1) => {
    if (!waiting.length) { say("Nothing is waiting on you"); return; }
    const here = sel?.startsWith("s:") ? waiting.indexOf(sel.slice(2)) : -1;
    const from = here >= 0 ? here : d === 1 ? waitIdx.current : waitIdx.current + 1;
    waitIdx.current = ((from + d) % waiting.length + waiting.length) % waiting.length;
    select(`s:${waiting[waitIdx.current]}`);
  };
  const nextWaiting = () => stepWaiting(1);
  const prevWaiting = () => stepWaiting(-1);
  /** What 1–9 jump to: the cards waiting on the user first, then the rest in the order of the tree. */
  const numbered = [...waiting, ...columns.flatMap(c => c.rows.filter(r => !r.id.startsWith(TASK) && !waiting.includes(r.id)).map(r => r.id))].slice(0, 9);
  const jumpWaiting = (i: number) => {
    const id = numbered[i];
    if (!id) { say(numbered.length ? `Only ${numbered.length} numbered card${numbered.length === 1 ? "" : "s"}` : "No cards to jump to"); return; }
    if (i < waiting.length) waitIdx.current = i;
    select(`s:${id}`);
  };
  /** Backspace: back to what was selected before. */
  const back = () => {
    const prev = history.current.pop();
    if (!prev) return;
    setSel(prev); userPick.current = prev.startsWith("s:") ? prev : null;
    if (prev === "fleet") centerHub(); else focus(prev);
  };
  /** The arrows (and j, k) walk the tree like a cursor: see fleet-nav.ts. */
  const walk = (dir: Dir) => {
    const L = layRef.current;
    if (!L) return;
    const map = navMap("fleet", columns.map(c => ({ project: c.project, rows: c.rows, folded: c.tail && (c.doneFolded > 0 || expanded.has(c.name)), merged: merged.has(c.project) || !c.lead })), L);
    const next = navigate(sel, dir, map);
    if (next) select(next, "walk");
  };
  const clearSel = () => { setSel(null); userPick.current = null; };
  /** O: the selected session's full chat, beside the map. */
  const openSel = () => { if (sel?.startsWith("s:") && !sel.startsWith(`s:${TASK}`)) onOpen(sel.slice(2)); };
  /** Shift+O: leave Fleet for the session's own page. */
  const leave = () => { if (sel?.startsWith("s:") && !sel.startsWith(`s:${TASK}`)) onLeave?.(sel.slice(2)); };

  // ── the camera policy (camera-policy.ts): when the camera moves on its own, and where
  const { mode: camMode, setMode: setCamMode } = useCamMode();
  /** "still" is the one mode where the camera never moves itself; the other two differ in where it goes. */
  const autoOn = camMode !== "still";
  const camModeRef = useRef<CamMode>(camMode);
  useLayoutEffect(() => { camModeRef.current = camMode; });
  const [camBase, setCamBase] = useState<Base>("overview");
  /** Questions and permission requests still open, the oldest first. */
  const needSince = useRef(new Map<string, number>());
  const openQuestions = () => [...needSince.current.entries()].sort((a, b) => a[1] - b[1]).map(([id]) => id);
  /** A card fully inside the safe view at a readable zoom. */
  const inView = (id: string) => {
    const p = motion.current.get(`s:${id}`), b = sizes.current.get(`s:${id}`), c = cam.current;
    if (!p || !b || c.s < READ_Z) return false;
    const x0 = c.x + p.tx * c.s, y0 = c.y + p.ty * c.s, x1 = x0 + b.w * c.s, y1 = y0 + Math.min(b.h, 420) * c.s;
    return x0 >= 0 && x1 <= field.w && y0 >= SAFE_TOP - 4 && y1 <= viewH() + 4;
  };
  const policyCtx = (now: number): Ctx => {
    const s = sig.current, c = cam.current;
    const reading = (!!s.hoverId && now - s.hoverSince >= CAM.HOVER_READ) || now - s.scrollAt < CAM.READ_GRACE || s.typing || s.selecting || !!userPick.current;
    const steering = s.pointerDown || now - s.lastSteerAt < CAM.STEER_QUIET;
    const idleFor = now - s.lastInputAt;
    const pointerBusy = s.focused && s.pointerIn && now - s.lastPointerAt < CAM.POINTER_QUIET;
    const ambient = s.visible && (!s.focused || idleFor >= CAM.AMBIENT_IDLE);
    // how the agents at work sit in the view: any clipped, all gone, or shrunk to a corner
    const bs = liveBoxes().slice(1);
    let clipped = false, anyIn = false;
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const b of bs) {
      const sx0 = c.x + b.x * c.s, sy0 = c.y + b.y * c.s, sx1 = sx0 + b.w * c.s, sy1 = sy0 + Math.min(b.h, 420) * c.s;
      x0 = Math.min(x0, sx0); y0 = Math.min(y0, sy0); x1 = Math.max(x1, sx1); y1 = Math.max(y1, sy1);
      if (sx1 > 0 && sx0 < field.w && sy1 > SAFE_TOP && sy0 < viewH()) anyIn = true;
      if (sx0 < -24 || sx1 > field.w + 24 || sy0 < SAFE_TOP - 24 || sy1 > viewH() + 24) clipped = true;
    }
    const small = bs.length > 0 && (x1 - x0) < field.w * 0.4 && (y1 - y0) < (viewH() - SAFE_TOP) * 0.4;
    // the camera no longer where the overview would put it: the window or the map changed size since it was framed
    // (with nothing at work there are no boxes above to go by, so this is the only sign then)
    const want = liveFrame();
    let drift = false;
    if (want) {
      drift = drifted([c.x, c.y, c.s], clampCam(...want), field.w, viewH());
    }
    return {
      now, reading, idleFor, waiting: openQuestions(), inView,
      mayMove: autoOn && s.visible && !steering && !reading && (ambient || !pointerBusy),
      liveOutOfView: bs.length > 0 && !anyIn, overviewStale: clipped || small || drift,
      layoutStill: now - lastLayoutAt.current,
    };
  };
  const run = (cmd: Cmd) => {
    if (cmd.kind !== "fly") return;
    // keeping the fleet in frame: what needs you is shown where it stands, never by flying to it
    if (cmd.frame === "live" || camModeRef.current === "fleet") frameLive();
    else focus(`s:${cmd.frame.id}`, "auto");
  };
  const step = (ev: CamEvent) => {
    // dived, the map is out of sight: the camera has nothing to look at, and a move planned now would only jump on the way back
    if (divedRef.current && ev.type === "tick") return;
    const now = clockNow();
    const [next, cmd] = decide(pol.current, ev, policyCtx(now));
    pol.current = next;
    if (next.base !== camBase) setCamBase(next.base);
    if (autoOn) run(cmd);
  };
  const recenter = () => { userPick.current = null; sig.current.lastSteerAt = -Infinity; step({ type: "recenter" }); };
  // ── handy things: open and close cards in bulk, a short note, a menu, a search, a key sheet
  const [toast, setToast] = useState<string | null>(null);
  const toastTimer = useRef(0);
  const say = (text: string) => { setToast(text); window.clearTimeout(toastTimer.current); toastTimer.current = window.setTimeout(() => setToast(null), 2600); };
  /** Open or close these rows, whatever they were. */
  const setOpenMany = (rows: TreeRow[], open: boolean) => setFlip(f => {
    const n = new Map(f);
    for (const r of rows) n.set(r.id, open);
    return n;
  });
  const allRows = columns.flatMap(c => c.rows);
  const anyOpen = allRows.some(r => isOpen(r.id, r.state));
  /** Double-click on Fleetify (or C): close every card; again, open the ones that need you. */
  const toggleAll = () => {
    userPick.current = null;
    // closing all forgets what was opened by hand; a waiting card still opens when it is next selected
    if (anyOpen) { setFlip(new Map(allRows.filter(r => defaultOpen(r.id, r.state)).map(r => [r.id, false]))); centerHub(); say("All cards closed · double-click Fleetify to open what needs you"); return; }
    const needs = allRows.filter(r => r.state === "needs");
    setFlip(new Map(needs.map(r => [r.id, true])));
    say(needs.length ? `Opened ${needs.length} that need${needs.length === 1 ? "s" : ""} you` : "Nothing needs you right now");
  };
  /** Double-click on a project: close its cards, or open all of them. */
  const toggleProject = (project: string) => {
    const rows = stacksOf(project).flatMap(c => c.rows).filter(r => !r.id.startsWith(TASK));
    if (!rows.length) return;
    const open = !rows.some(r => isOpen(r.id, r.state));
    setOpenMany(rows, open);
    if (open) window.setTimeout(() => api.current.fitProject(project), 80);
  };
  /** The hub's counts: each one walks through its own kind. */
  const pickIdx = useRef<Record<Pick, number>>({ needs: -1, failed: -1, working: -1 });
  const onPick = (k: Pick) => {
    if (k === "working") { frameLive(); return; }
    const ids = allRows.filter(r => r.state === k && !r.id.startsWith(TASK)).map(r => r.id);
    if (!ids.length) return;
    pickIdx.current[k] = (pickIdx.current[k] + 1) % ids.length;
    const id = `s:${ids[pickIdx.current[k]]}`;
    select(id);
    ring(els.current.get(id), k === "needs" ? C_ORANGE : C_RED);
  };
  const toggleFold = (project: string) => setExpanded(e => { const n = new Set(e); if (n.has(project)) n.delete(project); else n.add(project); return n; });
  /** Space: open or close the selected card; on a project, all its cards; on the finished ones, unfold them. */
  const toggleSel = () => {
    if (!sel) return;
    if (sel.startsWith("head:")) { toggleProject(sel.slice(5)); return; }
    if (sel.startsWith("fold:")) { toggleFold(sel.slice(5)); return; }
    if (!sel.startsWith("s:")) return;
    const r = allRows.find(x => `s:${x.id}` === sel);
    if (r) toggle(r.id, r.state);
  };

  // right-click on a card: what the card can do, without opening it
  /** the menu's place in the view: at the pointer, or (`up`) above the bar's ⋯ button, its right edge on the button's */
  const [menu, setMenu] = useState<{ x: number; y: number; id: string; up?: boolean } | null>(null);
  const onMenu = (e: ReactMouseEvent<HTMLDivElement>) => {
    const n = (e.target as HTMLElement).closest<HTMLElement>(".fr-node");
    const id = n?.dataset.id;
    if (!id?.startsWith("s:") || id.startsWith(`s:${TASK}`)) return;
    e.preventDefault();
    const r = viewRef.current?.getBoundingClientRect();
    setMenu({ x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0), id: id.slice(2) });
    setSel(id);
  };
  const runAction = async (label: string, fn: () => Promise<unknown>) => {
    setMenu(null);
    try { await fn(); say(`${label}: done`); } catch { say(`${label} did not work`); }
  };
  const copy = (label: string, text: string) => { setMenu(null); void navigator.clipboard?.writeText(text).then(() => say(`${label} copied`), () => say("Could not copy")); };

  // ── the command palette (⌘K or /): every session and every command, in one list
  const [palette, setPalette] = useState<string | null>(null);
  const findable = useMemo<Findable[]>(() => sessions.map(x => ({ id: x.id, title: x.title, project: projectOf(x), branch: x.worktree_branch, model: x.model_name, state: tree.find(t => t.id === x.id)?.state ?? "done" })), [sessions, tree]);
  const hits = useMemo(() => (palette?.trim() ? matchSessions(palette, findable).map(f => f.id) : []), [palette, findable]);
  // ── the status filter: one kind stays lit, the rest steps back
  const [filter, setFilterState] = useState<Filter>(null);
  /** What stays lit: the sessions the palette finds while typing, else the ones the filter keeps. */
  const keep = useMemo(() => (palette?.trim() ? new Set(hits) : filter ? new Set(tree.filter(t => t.state === filter).map(t => t.id)) : null), [palette, hits, filter, tree]);
  /** Every agent in view whose card is in this set, with the hub. */
  const frameIds = (ids: string[]) => {
    const L = layRef.current;
    if (!L) return;
    const bs = [L.hub, ...ids.map(id => L.rows[id]).filter((b): b is Placed => !!b)];
    if (bs.length <= 1) return;
    const x0 = Math.min(...bs.map(b => b.x)), y0 = Math.min(...bs.map(b => b.y));
    const w = Math.max(...bs.map(b => b.x + b.w)) - x0, h = Math.max(...bs.map(b => b.y + Math.min(b.h, 420))) - y0;
    const room = viewH() - SAFE_TOP - 24;
    const z = clampZ(Math.max(0.45, Math.min(1, (field.w - 80) / w, room / h)));
    const y = h * z <= room ? safeCY() - (y0 + h / 2) * z : SAFE_TOP - y0 * z;
    moveTo(field.w / 2 - (x0 + w / 2) * z, y, z, true);
  };
  const setFilter = (f: Filter) => {
    setFilterState(f);
    if (!f) return;
    const ids = tree.filter(t => t.state === f).map(t => t.id);
    // finished cards are folded away: unfold them to show them
    if (f === "done") setExpanded(new Set(columns.map(c => c.name)));
    window.setTimeout(() => api.current.frameIds(ids), f === "done" ? 160 : 0);
  };
  /** Go to a session: unfold its project if it is folded away, or open its full chat. */
  const goSession = (id: string, chat = false) => {
    if (chat) { onOpen(id); return; }
    if (!layRef.current?.rows[id]) {
      const sx = byId.get(id);
      if (sx) setExpanded(e => new Set(e).add(projectOf(sx)));
      pendingFocus.current = `s:${id}`; setSel(`s:${id}`); userPick.current = `s:${id}`;
      return;
    }
    select(`s:${id}`);
  };
  // ── several cards at once: shift- or cmd-click picks them, the bar acts on all
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const togglePick = (id: string) => setPicked(p => {
    const n = new Set(p);
    if (!n.size && sel?.startsWith("s:") && !sel.startsWith(`s:${TASK}`) && sel.slice(2) !== id) n.add(sel.slice(2));
    if (n.has(id)) n.delete(id); else n.add(id);
    return n;
  });
  // ── answering from anywhere: allow, deny, reply
  const answer = (id: string, allow: boolean, always = false) => {
    const pr = useChatStore.getState().sessions[id]?.permissionRequest;
    if (!pr) return;
    void wsManager.sendPermissionResponse(id, pr.id, allow, always);
    say(allow ? (always ? `Always allowed ${pr.tool_name}` : `Allowed ${pr.tool_name}`) : `Denied ${pr.tool_name}`);
    advanceFrom(id);
  };
  // ── the answer loop: answer the selected card, and after a beat the next one that waits is selected
  /** An answer picked from the keys (1–9) on a one-question card, sent with Enter. */
  const [pick, setPick] = useState<{ sid: string; label: string } | null>(null);
  const advanceFrom = (id: string) => { window.setTimeout(() => api.current.advance(id), CAM.AFTER_ANSWER); };
  const advance = (id: string) => {
    if (selRef.current !== `s:${id}`) return; // the user moved on themself
    // questions first (the oldest), then failures
    const next = openQuestions().find(w => w !== id) ?? waiting.find(w => w !== id);
    if (next) { select(`s:${next}`); say(`Next: ${byId.get(next)?.title || "Session"}`); }
    else { setSel(null); userPick.current = null; frameLive(); say("All clear · nothing is waiting on you"); }
  };
  /** Reply: with the composer docked, it already talks to the selected agent, so just go there; without it, the card's own box. */
  const replyTo = (id: string) => {
    if (panelId) {
      if (sel !== `s:${id}`) select(`s:${id}`);
      window.setTimeout(() => document.querySelector<HTMLTextAreaElement>("[data-fleet-composer] textarea")?.focus(), 30);
      return;
    }
    if (dock) {
      if (sel !== `s:${id}`) select(`s:${id}`);
      window.setTimeout(() => document.querySelector<HTMLTextAreaElement>("[data-fleet-composer] textarea")?.focus(), 30);
      return;
    }
    const r = allRows.find(x => x.id === id);
    if (r && !isOpen(r.id, r.state)) toggle(r.id, r.state); else select(`s:${id}`);
    window.setTimeout(() => document.querySelector<HTMLTextAreaElement>(`.fr-node[data-id="s:${id}"] .fr-reply textarea`)?.focus(), 360);
  };
  const stopAll = (ids: string[]) => {
    let n = 0;
    for (const id of ids) {
      if (isDemo(id)) { n++; demoAct(id, "stop"); continue; }
      const sx = byId.get(id);
      const a = sx ? sessionActions(sx, true).find(x => x.key === "stop") : undefined;
      if (a) { n++; void a.fn().catch(() => {}); }
    }
    say(n ? `Stopping ${n} agent${n === 1 ? "" : "s"}` : "Nothing to stop");
  };
  // ── the activity feed: what every agent did, newest first
  const [activity, setActivity] = useState(false);
  const [seenAt, setSeenAt] = useState(wallNow);
  const feed = useMemo(() => activityOf(sessions.map(x => {
    const cs = chat[x.id], st = tree.find(t => t.id === x.id)?.state ?? "done";
    const last = cs?.messages?.[cs.messages.length - 1]?.timestamp;
    return {
      id: x.id, createdAt: new Date(x.created_at).getTime() || 0, state: st,
      needSince: last ? new Date(last).getTime() : undefined, lastAt: last ? new Date(last).getTime() : undefined,
      steps: logOf(cs).filter(e => !/^todowrite$/i.test(e.name)).map(e => ({ id: e.id, startedAt: e.startedAt, endedAt: e.endedAt, status: e.status, text: `${kindOf(e.name).verb} ${targetOf(e)}`.trim() })),
    };
  })), [sessions, chat, tree]);
  const unread = activity ? 0 : feed.filter(e => e.at > seenAt && e.kind !== "step").length;
  const toggleActivity = () => { setActivity(a => !a); setSeenAt(wallNow()); };

  const closePalette = () => setPalette(null);
  const [help, setHelp] = useState(false);
  /** Esc closes the top-most thing: the menu, the key sheet, the palette, the picks, then the selection. */
  const escape = () => {
    if (menu) setMenu(null);
    else if (help) setHelp(false);
    else if (palette !== null) closePalette();
    else if (panelId) onOpen(null);
    else if (picked.size) setPicked(new Set());
    else if (filter) setFilterState(null);
    else clearSel();
  };
  const openSearch = () => { setPalette(q => q ?? ""); setMenu(null); setHelp(false); };
  const toggleHelp = () => setHelp(h => !h);
  // the menu closes on a press anywhere else, a scroll, or leaving the window
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("pointerdown", close);
    window.addEventListener("wheel", close, { passive: true });
    window.addEventListener("blur", close);
    return () => { window.removeEventListener("pointerdown", close); window.removeEventListener("wheel", close); window.removeEventListener("blur", close); };
  }, [menu]);
  /** The menu's items say what they do in data-act; one handler does it. */
  const onMenuClick = (e: ReactMouseEvent<HTMLDivElement>) => {
    const act = (e.target as HTMLElement).closest<HTMLElement>("[data-act]")?.dataset.act;
    const ms = menu ? byId.get(menu.id) : undefined;
    if (!act || !ms) return;
    const row = allRows.find(r => r.id === ms.id);
    if (act === "toggle" && row) { setMenu(null); toggle(row.id, row.state); }
    else if (act === "open") { setMenu(null); onOpen(ms.id); }
    else if (act === "reply") { setMenu(null); replyTo(ms.id); }
    else if (act === "branch" && ms.worktree_branch) copy("Branch", ms.worktree_branch);
    else if (act === "path") copy("Path", ms.worktree_path ?? ms.project_path ?? "");
    else if (act.startsWith("do:")) {
      const a = sessionActions(ms, row?.state === "working").find(x => x.key === act.slice(3));
      if (a) void runAction(a.label, a.fn);
    }
  };

  // ── every command, in one list: the palette shows it, the bar and the key sheet draw on it
  const selId = sel?.startsWith("s:") && !sel.startsWith(`s:${TASK}`) ? sel.slice(2) : null;
  const selS = selId ? byId.get(selId) : undefined;
  const selRow = selId ? allRows.find(r => r.id === selId) : undefined;
  const selPerm = selId ? chat[selId]?.permissionRequest ?? null : null;
  const working = tree.filter(t => t.state === "working").map(t => t.id);
  const commands: Command[] = [];
  if (selId && selS && selRow) {
    const t = selS.title || "this session";
    if (selPerm) commands.push(
      { id: "allow", group: "selection", label: `Allow ${selPerm.tool_name} for ${t}`, keywords: "yes approve permission", key: "A" },
      { id: "deny", group: "selection", label: `Deny ${selPerm.tool_name} for ${t}`, keywords: "no reject permission", key: "D" },
      { id: "always", group: "selection", label: `Always allow ${selPerm.tool_name}`, keywords: "approve permission" },
    );
    commands.push(
      { id: "chat", group: "selection", label: `Dive into ${t}`, keywords: "open enter full chat cockpit", key: "↵" },
      { id: "leave", group: "selection", label: `Go to ${t}'s own page`, keywords: "leave navigate", key: "⇧O" },
      { id: "reply", group: "selection", label: `Talk to ${t}`, keywords: "reply message send tell", key: "R" },
      { id: "card", group: "selection", label: isOpen(selRow.id, selRow.state) ? `Close the card of ${t}` : `Open the card of ${t}`, keywords: "expand collapse details", key: "Space" },
      ...sessionActions(selS, selRow.state === "working").map(a => ({ id: `do:${a.key}`, group: "selection" as const, label: `${a.label} ${t}` })),
    );
    if (selS.worktree_branch) commands.push({ id: "branch", group: "selection", label: "Copy its branch name", keywords: "git" });
  }
  commands.push(
    { id: "next", group: "go", label: "Next one that needs you", keywords: "waiting question permission", key: "Tab" },
    { id: "prev", group: "go", label: "Previous one that needs you", keywords: "waiting back", key: "⇧Tab" },
    { id: "back", group: "go", label: "Back to the last selected", keywords: "previous history", key: "⌫" },
    { id: "failed", group: "go", label: "Next failed agent", keywords: "error broken" },
    { id: "live", group: "go", label: "Every agent at work", keywords: "working running live" },
    { id: "hub", group: "go", label: "Back to Fleetify", keywords: "home center hub", key: "H" },
    { id: "all", group: "cards", label: anyOpen ? "Close every card" : "Open the cards that need you", keywords: "collapse expand fold", key: "C" },
    ...([["needs", "Needs you"], ["working", "Working"], ["failed", "Failed"], ["done", "Done"]] as [NodeState, string][]).map(([k, l]) => ({ id: `f:${k}`, group: "view" as const, label: `Show only: ${l}`, keywords: "filter" })),
    ...(filter ? [{ id: "f:none", group: "view" as const, label: "Show everything", keywords: "filter clear all" }] : []),
    { id: "activity", group: "view", label: activity ? "Hide the activity feed" : "Show the activity feed", keywords: "log history events timeline", key: "L" },
    { id: "fit", group: "view", label: "Fit everything", keywords: "zoom out overview", key: "0" },
    { id: "ztoggle", group: "view", label: "Zoom to the selection, or back out", keywords: "close up overview", key: "Z" },
    { id: "full", group: "view", label: "Full size", keywords: "zoom 100 actual" },
    { id: "zin", group: "view", label: "Zoom in", key: "+" },
    { id: "zout", group: "view", label: "Zoom out", key: "−" },
    { id: "keys", group: "view", label: "Keyboard shortcuts", keywords: "help keys", key: "?" },
    ...CAM_MODES.map(m => ({ id: `cam:${m.id}`, group: "camera" as const, label: `Camera: ${m.label}${m.id === camMode ? " (now)" : ""}`, keywords: `auto follow fleet still ${m.hint}` })),
    { id: "recenter", group: "camera", label: "Re-center the camera", keywords: "auto" },
    // a make-believe fleet to try the design on, in development builds only
    ...(import.meta.env.DEV ? [demoOn
      ? { id: "demo:off", group: "view" as const, label: "Demo: remove the fake agents", keywords: "demo fake test mock sample" }
      : { id: "demo:on", group: "view" as const, label: "Demo: fill Fleet with fake agents", keywords: "demo fake test mock sample" }] : []),
    ...ISLAND_STYLES.map(st => ({ id: `island:${st.id}`, group: "view" as const, label: `Island: ${st.label}${st.id === islandStyle ? " (now)" : ""}`, keywords: "island top bar style design rings live activity" })),
    ...LOOKS.map(l => ({ id: `look:${l.id}`, group: "view" as const, label: `Look: ${l.label}${l.id === look ? " (now)" : ""}`, keywords: `look style theme design ${l.hint}` })),
  );
  commands.push({ id: "fleet:new", group: "fleet", label: "Start a new session", keywords: "new agent create spawn open" });
  if (working.length) commands.push({ id: "fleet:all", group: "fleet", label: `Message every working agent (${working.length})`, keywords: "broadcast tell all" });
  if (working.length) commands.push({ id: "stopall", group: "fleet", label: `Stop every agent at work (${working.length})`, keywords: "abort kill halt", danger: true });

  // a one-question, one-answer card can be answered from the keys
  const selAsk = selId ? chat[selId]?.askQuestion ?? null : null;
  const simpleAsk = selAsk && selAsk.questions.length === 1 && !selAsk.questions[0]!.multiSelect ? selAsk : null;
  const askOptions = simpleAsk ? simpleAsk.questions[0]!.options.map(o => o.label) : [];
  const pickLabel = pick && pick.sid === selId && askOptions.includes(pick.label) ? pick.label : null;
  const sendPick = () => {
    if (!selId || !simpleAsk || !pickLabel) return;
    const q = simpleAsk.questions[0]!;
    void wsManager.sendAskQuestionResponse(selId, simpleAsk.id, true, [{ header: q.header, question: q.question, selected: [pickLabel] }]);
    say(`Answered: ${pickLabel}`);
    setPick(null);
    advanceFrom(selId);
  };
  /** 1–9: an answer on the selected card when it asks one, else the waiting card with that number. */
  const digit = (n: number) => {
    if (simpleAsk && selId) { const label = askOptions[n - 1]; if (label) setPick({ sid: selId, label }); return; }
    jumpWaiting(n - 1);
  };
  /** Enter: send the picked answer; talk to the selected agent; show a project; unfold the finished. */
  const enter = () => {
    if (pickLabel) { sendPick(); return; }
    // in the cockpit, Enter goes to Fleet's composer, which talks to this agent
    if (panelId) { window.setTimeout(() => document.querySelector<HTMLTextAreaElement>("[data-fleet-composer] textarea")?.focus(), 20); return; }
    if (!sel) { nextWaiting(); return; }
    if (sel === "fleet") {
      if (fleetCs?.messages?.length) onOpen("fleet");
      else window.setTimeout(() => document.querySelector<HTMLTextAreaElement>("[data-fleet-composer] textarea")?.focus(), 30);
      return;
    }
    if (sel.startsWith("head:")) { fitProject(sel.slice(5)); return; }
    if (sel.startsWith("fold:")) { toggleFold(sel.slice(5)); return; }
    // a card: dive into it
    if (selId) openSel();
  };
  /** Z: close up on the selection, or back out to every agent at work. */
  const zoomToggle = () => {
    if (sel && sel !== "fleet" && cam.current.s < 0.9) focus(sel);
    else frameLive();
  };
  const goHub = () => { if (panelId) surface(); select("fleet"); };
  /** The keyboard is in use: show the number badges and the key prompts. */
  const [kbd, setKbd] = useState(false);
  const kbdOn = () => setKbd(true);
  const clearPicks = () => setPicked(new Set());
  // inside the cockpit, moving to another agent (Tab, a number) brings that agent into it
  useEffect(() => { if (panelId && selId && selId !== panelId) onOpen(selId); }, [panelId, selId, onOpen]);
  /** Back to the map: the cockpit closes itself, with its animation. */
  const surface = () => window.dispatchEvent(new Event("fleet:surface"));

  // the composer talks to the one card selected; several picked, or none, and it talks to Fleet again
  // Fleet selected: the composer talks to Fleet, or (Message every working agent) to all of them at once
  const [broadcast, setBroadcast] = useState(false);
  const [confirmStop, setConfirmStop] = useState(false);
  const fleetSel = sel === "fleet";
  const targetIds = picked.size ? [...picked] : selId ? [selId] : fleetSel && broadcast && working.length ? working : null;
  const targetLabel = picked.size ? `${picked.size} agents` : selId ? selS?.title || "this agent" : `every working agent (${working.length})`;
  const targetKey = targetIds ? targetIds.join(",") : "";
  useEffect(() => { onTarget?.(targetKey ? targetKey.split(",") : null, targetKey ? targetLabel : fleetSel ? "Fleet" : ""); dockedBar.current = !!(dock && (targetKey || fleetSel)); }, [targetKey, targetLabel, onTarget, dock, fleetSel]);
  useEffect(() => () => onTarget?.(null, ""), [onTarget]);
  const openBarMenu = (anchor: DOMRect) => {
    if (!selId) return;
    const r = viewRef.current?.getBoundingClientRect();
    setMenu({ x: anchor.right - (r?.left ?? 0), y: anchor.top - (r?.top ?? 0) - 6, id: selId, up: true });
  };
  /** Run a command by its id: the palette, the bar, the menu and the keys all come here. */
  const runCommand = (id: string) => {
    const sid = selId, ss = selS, sr = selRow;
    if (id.startsWith("opt:")) { if (sid) setPick({ sid, label: id.slice(4) }); return; }
    if (id.startsWith("f:")) { setFilter(id === "f:none" ? null : (id.slice(2) as NodeState)); return; }
    if (id.startsWith("do:") && ss) {
      const a = sessionActions(ss, sr?.state === "working").find(x => x.key === id.slice(3));
      if (a) void runAction(a.label, a.fn);
      return;
    }
    const pickedRows = allRows.filter(r => picked.has(r.id));
    switch (id) {
      case "allow": if (sid) answer(sid, true); break;
      case "deny": if (sid) answer(sid, false); break;
      case "always": if (sid) answer(sid, true, true); break;
      case "chat": if (sid) onOpen(sid); break;
      case "surface": surface(); break;
      case "leave": if (sid) onLeave?.(sid); break;
      case "reply": if (sid) replyTo(sid); break;
      case "card": case "answer": if (sr) toggle(sr.id, sr.state); break;
      case "stop": if (sid) stopAll([sid]); break;
      case "branch": if (ss?.worktree_branch) copy("Branch", ss.worktree_branch); break;
      case "next": nextWaiting(); break;
      case "prev": prevWaiting(); break;
      case "back": back(); break;
      case "ztoggle": zoomToggle(); break;
      case "send": sendPick(); break;
      case "failed": onPick("failed"); break;
      case "live": frameLive(); break;
      case "hub": setSel(null); centerHub(); break;
      case "all": toggleAll(); break;
      case "activity": toggleActivity(); break;
      case "fit": fit(); break;
      case "full": zoomBy(1 / cam.current.s); break;
      case "zin": zoomBy(ZOOM.step); break;
      case "zout": zoomBy(1 / ZOOM.step); break;
      case "keys": toggleHelp(); break;
      case "cam:follow": case "cam:fleet": case "cam:still": {
        const m = CAM_MODES.find(x => `cam:${x.id}` === id)!;
        setCamMode(m.id); say(`Camera: ${m.label}`);
        if (m.id !== "still") recenter();
        break;
      }
      case "recenter": recenter(); break;
      case "island:rings": case "island:live": {
        const st = ISLAND_STYLES.find(x => `island:${x.id}` === id)!;
        useIslandStyle.getState().setStyle(st.id); say(`Island: ${st.label}`); break;
      }
      case "demo:on": useFleetDemo.getState().start(); say("Demo: fake agents on the map"); break;
      case "demo:off": useFleetDemo.getState().stop(); say("Demo: fake agents removed"); break;
      case "look:metro": case "look:studio": case "look:classic": case "look:beams": case "look:circuit": case "look:roots": {
        const l = LOOKS.find(x => `look:${x.id}` === id)!;
        useFleetLook.getState().setLook(l.id); say(`Look: ${l.label}`); break;
      }
      case "stopall": stopAll(working); break;
      case "fleet:new": window.dispatchEvent(new Event("fleet:new-agent")); break;
      case "fleet:all": setSel("fleet"); setBroadcast(b => !b); window.setTimeout(() => document.querySelector<HTMLTextAreaElement>("[data-fleet-composer] textarea")?.focus(), 30); break;
      case "fleet:stop":
        if (!confirmStop) { setConfirmStop(true); window.setTimeout(() => setConfirmStop(false), 3000); }
        else { setConfirmStop(false); stopAll(working); }
        break;
      case "pick:open": setOpenMany(pickedRows, true); break;
      case "pick:close": setOpenMany(pickedRows, false); break;
      case "pick:frame": frameIds([...picked]); break;
      case "pick:stop": stopAll(working.filter(w => picked.has(w))); break;
    }
  };

  // Fleet's own session: busy while it works; its thread opens under the hub when the hub is selected,
  // or by itself for a minute after Fleet last spoke while nothing else is selected
  const fleetCs = fleetSessionId ? chat[fleetSessionId] : undefined;
  const fleetBusy = !!(fleetCs?.isStreaming || fleetCs?.streamingText);
  /** The keys that do something right now, shown along the bottom while the keyboard is in use, the way a game shows its button prompts. */
  const prompts: [string, string][] = (() => {
    if (panelId === "fleet") return [["R", "write to Fleet"], ["Tab", "next waiting"], ["Esc", "back to map"]];
    if (sel === "fleet") return [["↵", fleetCs?.messages?.length ? "open the conversation" : "talk to Fleet"], ["←→", "enter a side"], ["Tab", "next waiting"], ["⌘K", "search"]];
    if (panelId) return [...(selPerm ? [["A", "allow"], ["D", "deny"]] as [string, string][] : []), ["Tab", "next waiting"], ["I", "workspace"], ["Esc", "back to map"]];
    if (!sel) return [["←→", "enter a side"], ["Tab", waiting.length ? `next waiting (${waiting.length})` : "next waiting"], ["⌘K", "search"], ["?", "all keys"]];
    if (sel.startsWith("head:")) return [["↑↓", "move"], ["↵", "show the project"], ["Space", "open its cards"], ["H", "hub"]];
    if (sel.startsWith("fold:")) return [["↑↓", "move"], ["Space", "show the finished"], ["H", "hub"]];
    if (selPerm) return [["A", "allow"], ["D", "deny"], ["↵", "reply"], ["Tab", "next"], ["⌫", "back"]];
    if (simpleAsk) return [[`1–${Math.min(9, askOptions.length)}`, "pick"], ...(pickLabel ? [["↵", "send"] as [string, string]] : []), ["Space", selRow && isOpen(selRow.id, selRow.state) ? "close" : "open"], ["Tab", "next"]];
    return [["↑↓←→", "move"], ["↵", "dive in"], ["R", "talk"], ["Space", selRow && isOpen(selRow.id, selRow.state) ? "close" : "open"], ["Z", "zoom"], ["Tab", "next waiting"]];
  })();

  const api = useRef({ moveTo, zoomAt, zoomBy, fit, focus, walk, nextWaiting, openSel, clearSel, step, recenter, fitProject, toggleAll, toggleSel, openSearch, escape, toggleHelp, frameIds, answer, replyTo, toggleActivity, selPerm: selPerm as unknown, selId, prevWaiting, back, digit, enter, zoomToggle, goHub, kbdOn, advance, leave, dived: !!panelId });
  useLayoutEffect(() => { api.current = { moveTo, zoomAt, zoomBy, fit, focus, walk, nextWaiting, openSel, clearSel, step, recenter, fitProject, toggleAll, toggleSel, openSearch, escape, toggleHelp, frameIds, answer, replyTo, toggleActivity, selPerm, selId, prevWaiting, back, digit, enter, zoomToggle, goHub, kbdOn, advance, leave, dived: !!panelId }; });


  // what changed in the fleet, gathered over a short window into one decision
  const seenStates = useRef(new Map<string, NodeState>());
  const batch = useRef({ needs: new Set<string>(), failed: new Set<string>(), fresh: new Set<string>(), resolved: new Set<string>(), timer: 0 });
  useEffect(() => {
    if (!lay) return;
    const rows = columns.flatMap(c => c.rows);
    const first = seenStates.current.size === 0;
    const b = batch.current, t = clockNow();
    for (const r of rows) {
      const was = seenStates.current.get(r.id), session = !r.id.startsWith(TASK);
      if (session && r.state === "needs" && !needSince.current.has(r.id)) needSince.current.set(r.id, t);
      if (session && r.state !== "needs") needSince.current.delete(r.id);
      if (first) continue;
      if (session && r.state === "needs" && was !== "needs") b.needs.add(r.id);
      if (session && r.state === "failed" && was !== "failed") b.failed.add(r.id);
      if (!was && r.state !== "done") b.fresh.add(r.id);
      if (was === "needs" && r.state !== "needs") b.resolved.add(r.id);
    }
    for (const [id, st] of seenStates.current) if (st === "needs" && !rows.some(r => r.id === id)) { b.resolved.add(id); needSince.current.delete(id); }
    seenStates.current = new Map(rows.map(r => [r.id, r.state]));
    // Fleet opened: the overview, never a flight to a question that was already waiting
    if (first) { api.current.step({ type: "enter" }); return; }
    if (!b.needs.size && !b.failed.size && !b.fresh.size && !b.resolved.size) return;
    window.clearTimeout(b.timer);
    b.timer = window.setTimeout(() => {
      const ev: CamEvent = { type: "changes", needs: [...b.needs], failed: [...b.failed], fresh: [...b.fresh], resolved: [...b.resolved] };
      b.needs.clear(); b.failed.clear(); b.fresh.clear(); b.resolved.clear();
      // (a question the camera held back for is not announced: the island's waiting count already rises)
      api.current.step(ev);
    }, CAM.EVENT_BATCH);
  }, [lay, columns]);

  // a quiet look at deferred work four times a second: no timers that fire on stale assumptions
  useEffect(() => {
    const id = window.setInterval(() => api.current.step({ type: "tick" }), 250);
    return () => window.clearInterval(id);
  }, []);

  // the signals: typing, selecting, a pressed pointer, the window shown or hidden, focused or not
  const [welcome, setWelcome] = useState<{ needs: number; failed: number; done: number } | null>(null);
  const awaySnap = useRef<{ needs: number; failed: number; done: number } | null>(null);
  const countsRef = useRef({ needs: 0, failed: 0, done: 0 });
  useEffect(() => { countsRef.current = { needs: counts.needs, failed: counts.failed, done: counts.done }; });
  useEffect(() => {
    const s = sig.current;
    const editable = (t: EventTarget | null) => !!(t as HTMLElement | null)?.closest?.("input, textarea, [contenteditable='true']");
    const fin = (e: FocusEvent) => { s.typing = editable(e.target); };
    const fout = () => { s.typing = false; };
    const selc = () => {
      const se = document.getSelection();
      s.selecting = !!se && !se.isCollapsed && !!viewRef.current?.contains(se.anchorNode);
    };
    const down = () => { s.pointerDown = true; s.lastInputAt = clockNow(); flight.current = null; };
    const up = () => { s.pointerDown = false; };
    const key = () => { s.lastInputAt = clockNow(); setWelcome(null); };
    const focusW = () => { s.focused = true; };
    const blurW = () => { s.focused = false; };
    let returnTimer = 0;
    const vis = () => {
      if (document.hidden) {
        s.visible = false; s.hiddenAt = clockNow();
        awaySnap.current = { ...countsRef.current };
        // finish any flight at its end: no animation while hidden
        const f = flight.current;
        if (f) { flight.current = { ...f, dur: 0 }; }
        return;
      }
      s.visible = true;
      const away = s.hiddenAt === null ? 0 : clockNow() - s.hiddenAt;
      s.hiddenAt = null;
      window.clearTimeout(returnTimer);
      returnTimer = window.setTimeout(() => {
        const was = awaySnap.current, nowC = countsRef.current;
        if (was && away > 5000) {
          const d = { needs: Math.max(0, nowC.needs - was.needs), failed: Math.max(0, nowC.failed - was.failed), done: Math.max(0, nowC.done - was.done) };
          if (d.needs || d.failed || d.done) { setWelcome(d); window.setTimeout(() => setWelcome(null), 6000); }
        }
        api.current.step({ type: "return" });
      }, CAM.RETURN_DELAY);
    };
    document.addEventListener("focusin", fin);
    document.addEventListener("focusout", fout);
    document.addEventListener("selectionchange", selc);
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("pointerup", up, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("focus", focusW);
    window.addEventListener("blur", blurW);
    document.addEventListener("visibilitychange", vis);
    return () => {
      document.removeEventListener("focusin", fin);
      document.removeEventListener("focusout", fout);
      document.removeEventListener("selectionchange", selc);
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("pointerup", up, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("focus", focusW);
      window.removeEventListener("blur", blurW);
      document.removeEventListener("visibilitychange", vis);
      window.clearTimeout(returnTimer);
    };
  }, []);
  // the pointer: moving over the canvas means the user may be about to click; resting on a card means reading
  const onViewPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const s = sig.current;
    if (e.buttons === 0) s.pointerDown = false;
    if (e.buttons === 0) recheckHover(e.target as Element);
    if (Math.hypot(e.clientX - s.px, e.clientY - s.py) < 4) return;
    s.px = e.clientX; s.py = e.clientY;
    const t = clockNow();
    s.lastPointerAt = t; s.lastInputAt = t; s.hoverSince = t;
    if (welcome) setWelcome(null);
    if (kbd) setKbd(false);
  };

  // trackpad and wheel: two fingers pan, pinch (or ctrl/cmd + wheel) zooms at the pointer
  useEffect(() => {
    const el = viewRef.current;
    if (!el) return;
    const local = (e: { clientX: number; clientY: number }) => { const r = el.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top] as const; };
    const wheel = (e: WheelEvent) => {
      // a card's own scrolling area scrolls itself while it can
      const sc = (e.target as HTMLElement | null)?.closest<HTMLElement>(".fr-scrollable");
      if (sc && !e.ctrlKey && !e.metaKey && ((e.deltaY > 0 && sc.scrollTop + sc.clientHeight < sc.scrollHeight - 1) || (e.deltaY < 0 && sc.scrollTop > 0))) { sig.current.scrollAt = clockNow(); return; }
      e.preventDefault();
      const c = cam.current;
      if (e.ctrlKey || e.metaKey) { const [x, y] = local(e); api.current.zoomAt(x, y, c.s * Math.exp(-e.deltaY * 0.008), false); return; }
      const sideways = e.shiftKey && !e.deltaX;
      const dx = sideways ? e.deltaY : e.deltaX, dy = sideways ? 0 : e.deltaY;
      // a mouse wheel's coarse notches glide; a trackpad's fine deltas follow the fingers
      const notch = e.deltaMode !== 0 || (Number.isInteger(e.deltaY) && Math.abs(e.deltaY) >= 40 && !e.deltaX);
      const b = c;
      api.current.moveTo(b.x - dx * (e.deltaMode === 1 ? 16 : 1), b.y - dy * (e.deltaMode === 1 ? 16 : 1), c.s, notch);
    };
    // WebKit's own pinch events, which the macOS webview sends
    let g0 = 1;
    const gs = (e: Event) => { e.preventDefault(); g0 = cam.current.s; };
    const gc = (e: Event) => {
      e.preventDefault();
      const ge = e as unknown as { scale: number; clientX: number; clientY: number };
      const [x, y] = local(ge);
      api.current.zoomAt(x, y, g0 * ge.scale, false);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    el.addEventListener("gesturestart", gs);
    el.addEventListener("gesturechange", gc);
    return () => { el.removeEventListener("wheel", wheel); el.removeEventListener("gesturestart", gs); el.removeEventListener("gesturechange", gc); };
  }, []);

  // keys, when no text field has focus: + and - zoom, 0 fits everything, 1 is full size
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      const typing = !!t?.closest("input, textarea, [contenteditable='true']");
      // inside the cockpit Fleet's keys still work; arrows, Space and the zoom keys stay the cockpit's (its pages scroll with them)
      if (api.current.dived && !/^(Tab|n|N|a|A|d|D|r|R|h|H|l|L|\/|\?|Enter|[1-9])$/.test(e.key) && !((e.metaKey || e.ctrlKey) && (e.key === "k" || e.key === "f"))) return;
      // ⌘K opens Fleet's search from anywhere, a field too (left to a field, macOS types a control character into it); ⌘F only off fields
      if ((e.metaKey || e.ctrlKey) && (e.key === "k" || e.key === "K" || (e.key === "f" && !typing))) { e.preventDefault(); api.current.openSearch(); return; }
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && !typing) { e.preventDefault(); api.current.openSel(); return; }
      if (e.metaKey || e.ctrlKey || e.altKey || typing) return;
      const k = e.key;
      if (k === "=" || k === "+") api.current.zoomBy(ZOOM.step);
      else if (k === "-") api.current.zoomBy(1 / ZOOM.step);
      else if (k === "0") api.current.fit();
      else if (k === "z" || k === "Z") api.current.zoomToggle();
      else if (k === "ArrowUp" || k === "k") api.current.walk("up");
      else if (k === "ArrowDown" || k === "j") api.current.walk("down");
      else if (k === "ArrowLeft") api.current.walk("left");
      else if (k === "ArrowRight") api.current.walk("right");
      else if (k === "Tab") { if (e.shiftKey) api.current.prevWaiting(); else api.current.nextWaiting(); }
      else if (k === "n") api.current.nextWaiting();
      else if (k === "N") api.current.prevWaiting();
      else if (/^[1-9]$/.test(k)) api.current.digit(Number(k));
      else if (k === "Backspace") api.current.back();
      else if (k === "h" || k === "H") api.current.goHub();
      else if (k === "o") api.current.openSel();
      else if (k === "O") api.current.leave();
      else if (e.key === "Enter") api.current.enter();
      else if (e.key === "Escape") api.current.escape();
      else if (e.key === "/") api.current.openSearch();
      else if (e.key === "?") api.current.toggleHelp();
      else if (e.key === " ") api.current.toggleSel();
      else if (e.key === "c" || e.key === "C") api.current.toggleAll();
      else if (e.key === "l" || e.key === "L") api.current.toggleActivity();
      else if ((e.key === "r" || e.key === "R") && api.current.selId) api.current.replyTo(api.current.selId);
      else if ((e.key === "a" || e.key === "A") && api.current.selId && api.current.selPerm) api.current.answer(api.current.selId, true);
      else if ((e.key === "d" || e.key === "D") && api.current.selId && api.current.selPerm) api.current.answer(api.current.selId, false);
      else return;
      e.preventDefault();
      api.current.kbdOn();
    };
    // Esc in the composer hands the keys back to the canvas (unless the composer used it, say to close a popup)
    const escOut = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const a = document.activeElement as HTMLElement | null;
      if (a?.closest("[data-fleet-composer]")) { a.blur(); api.current.kbdOn(); }
    };
    window.addEventListener("keydown", key);
    window.addEventListener("keydown", escOut);
    return () => { window.removeEventListener("keydown", key); window.removeEventListener("keydown", escOut); };
  }, []);

  // dragging pans the canvas from anywhere, a card included, once the pointer has
  // moved a few pixels; buttons, fields and scrolling lists keep their own gestures.
  // A flick carries on a little.
  const drag = useRef<{ x: number; y: number; x0: number; y0: number; vx: number; vy: number; on: boolean; id: number } | null>(null);
  const dragged = useRef(false);
  const onDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    const t = e.target as HTMLElement;
    if (e.button !== 0 && e.button !== 1) return;
    if (e.button === 0 && t.closest("button, input, textarea, select, a, [role='tab'], .fr-scrollable, .fr-embed")) return;
    drag.current = { x: e.clientX, y: e.clientY, x0: e.clientX, y0: e.clientY, vx: 0, vy: 0, on: false, id: e.pointerId };
    Object.assign(cam.current, { vx: 0, vy: 0 });
  };
  const onMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    // the button came up outside the window: that press is over, a plain move is no drag
    if (e.buttons === 0) { drag.current = null; sig.current.pointerDown = false; return; }
    if (!d.on) {
      if (Math.hypot(e.clientX - d.x0, e.clientY - d.y0) < 5) return;
      d.on = true;
      e.currentTarget.setPointerCapture(d.id);
      e.currentTarget.classList.add("is-dragging");
      flight.current = null;
    }
    d.vx = e.clientX - d.x; d.vy = e.clientY - d.y; d.x = e.clientX; d.y = e.clientY;
    const c = cam.current;
    moveTo(c.x + d.vx, c.y + d.vy, c.s, false);
  };
  const onUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    drag.current = null;
    if (!d?.on) return;
    dragged.current = true;
    e.currentTarget.classList.remove("is-dragging");
    if (!reduce) Object.assign(cam.current, { vx: d.vx, vy: d.vy });
  };
  // the click that ends a drag is not a click on what lies under the pointer
  const onClickCapture = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (!dragged.current) return;
    dragged.current = false;
    e.stopPropagation();
    e.preventDefault();
  };
  // a click selects what it lands on; a click on a project brings the whole project into view
  const onClickView = (e: ReactMouseEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest(".fr-fleetthread")) return;
    const n = (e.target as HTMLElement).closest<HTMLElement>(".fr-node");
    const id = n?.dataset.id;
    if (!id) return;
    if ((e.shiftKey || e.metaKey) && id.startsWith("s:") && !id.startsWith(`s:${TASK}`)) { togglePick(id.slice(2)); return; }
    if (picked.size) setPicked(new Set());
    setSel(id);
    userPick.current = id.startsWith("s:") ? id : null;
    if (id.startsWith("head:")) fitProject(id.slice(5));
    if (id === "fleet") centerHub();
  };
  // double-click a card to look at it closely, the empty canvas to see everything
  const onDouble = (e: ReactMouseEvent<HTMLDivElement>) => {
    const t = e.target as HTMLElement;
    if (t.closest("button")) return;
    const n = t.closest<HTMLElement>(".fr-node");
    const id = n?.dataset.id;
    if (id === "fleet") toggleAll();
    else if (id?.startsWith("head:")) toggleProject(id.slice(5));
    else if (id?.startsWith("s:")) focus(id);
    else if (!n) fit();
  };

  // cards change height as their activity changes: re-measure when any node resizes
  useEffect(() => {
    const ro = new ResizeObserver(() => setMeasureTick(t => t + 1));
    for (const el of els.current.values()) ro.observe(el);
    return () => ro.disconnect();
  }, [columns, flip]);

  useLayoutEffect(() => {
    if (!field.w) return;
    const box = (id: string) => { const el = els.current.get(id); const b = { w: el?.offsetWidth ?? 0, h: el?.offsetHeight ?? 0 }; sizes.current.set(id, b); return b; };
    const out = layoutBranches({
      W: field.w, H: Math.max(200, field.h - COMPOSER), hub: box("fleet"), card: look === "metro" ? CARD_H : undefined,
      // every stack where it stood and the hub in its place: a session that starts, finishes or arrives moves only
      // the cards of its own column, never the rest of the map
      keep: layRef.current ?? undefined,
      columns: columns.map(c => ({
        project: c.project, head: box(`head:${c.project}`),
        rows: c.rows.map(r => ({ id: r.id, depth: r.depth, box: box(`s:${r.id}`) })),
        fold: c.tail && (c.doneFolded || expanded.has(c.name)) ? box(`fold:${c.project}`) : undefined,
      })),
    });
    const t0 = performance.now();
    const first = !laidOut.current;
    // The opening, on first show: Fleetify's mark arrives alone; then the lines grow out of it, a light
    // at each tip, the first project first; a project's name lands as its root gets there, and each card
    // as its own line reaches it. Nothing arrives before the line that leads to it.
    const delayOf = new Map<string, number>([["fleet", 0]]);
    columns.forEach((c, s) => {
      const rootAt = intro().ROOT_AT + s * intro().STAGGER, headAt = rootAt + intro().ROOT_MS - 90;
      delayOf.set(`root:${c.project}`, rootAt);
      delayOf.set(`head:${c.project}`, headAt);
      delayOf.set(`trunk:${c.project}`, headAt);
      c.rows.forEach((r, i) => {
        const brAt = headAt + 40 + i * intro().ROW_STAGGER;
        delayOf.set(`br:${r.id}`, brAt);
        delayOf.set(`trunk:${r.id}`, brAt + intro().BRANCH_MS - 60);
        delayOf.set(`s:${r.id}`, brAt + intro().BRANCH_MS - 70);
      });
      const foldAt = headAt + 40 + c.rows.length * intro().ROW_STAGGER;
      delayOf.set(`br:fold:${c.project}`, foldAt);
      delayOf.set(`fold:${c.project}`, foldAt + intro().BRANCH_MS - 70);
    });
    const targets = new Map<string, { x: number; y: number }>([["fleet", out.hub]]);
    for (const [p, v] of Object.entries(out.heads)) targets.set(`head:${p}`, v);
    for (const [id, v] of Object.entries(out.rows)) targets.set(`s:${id}`, v);
    for (const [p, v] of Object.entries(out.folds)) targets.set(`fold:${p}`, v);
    const m = motion.current;
    for (const [id, t] of targets) {
      const cur = m.get(id);
      if (cur) { cur.tx = t.x; cur.ty = t.y; continue; }
      // a node grows out of what it hangs from: on first show the hub, later its parent
      let from: { x: number; y: number } | undefined;
      const col = columns.find(c => c.rows.some(r => `s:${r.id}` === id) || `head:${c.project}` === id);
      const row = col?.rows.find(r => `s:${r.id}` === id);
      // on first show every node waits at its own place, unseen, for the line that leads to it: nothing flies
      // out of the hub, so the lines draw along their final shape and never chase a moving end
      if (id.startsWith("head:")) from = undefined;
      else if (!first) from = row?.parent ? targets.get(`s:${row.parent}`) : col ? targets.get(`head:${col.project}`) : undefined;
      // on the way in a card slides the last stretch from the hub's side, as if carried by its line
      const side = col ? out.sides[col.project] : undefined;
      const ex = first && id.startsWith("s:") ? (side === "left" ? 18 : -18) : 0;
      m.set(id, { x: from?.x ?? t.x, y: from?.y ?? t.y, vx: 0, vy: 0, tx: t.x, ty: t.y, showAt: t0 + (first ? delayOf.get(id) ?? 0 : 0), shown: false, u: 0, ex });
    }
    for (const id of [...m.keys()]) if (!targets.has(id)) m.delete(id);
    // lines draw themselves in: on first show in the growth order, later as they appear
    const d = draws.current;
    const live = new Set<string>();
    for (const c of columns) {
      const keys = [`root:${c.project}`, `trunk:${c.project}`, ...c.rows.map(r => `br:${r.id}`), ...c.rows.filter(r => c.rows.some(x => x.parent === r.id)).map(r => `trunk:${r.id}`),
        ...(c.tail && (c.doneFolded || expanded.has(c.name)) ? [`br:fold:${c.project}`] : [])];
      for (const k of keys) {
        live.add(k);
        if (!d.has(k)) d.set(k, { at: t0 + (first ? delayOf.get(k) ?? 0 : 80), dur: k.startsWith("root:") ? (first ? intro().ROOT_MS : 640) : first ? intro().BRANCH_MS : 420, done: reduce });
      }
    }
    // the shared run out of the hub draws first: the lines then grow out of its station
    for (const k of ["spine:left", "spine:right"]) {
      live.add(k);
      if (!d.has(k)) d.set(k, { at: t0, dur: first ? 320 : 240, done: reduce });
    }
    for (const k of [...d.keys()]) if (!live.has(k)) d.delete(k);
    if (first) introEnd.current = t0 + Math.max(0, ...delayOf.values()) + intro().ROOT_MS + 200;
    laidOut.current = true;
    layStamp.current++;
    lastLayoutAt.current = clockNow();
    layRef.current = out;
    // the camera opens on the hub, as wide as the tree, at full size when it fits,
    // and keeps the hub there as the tree grows until the user moves it
    const cm = cam.current;
    if (!cm.init) {
      // where the camera would go on its own (the overview), so the opening plays in place and nothing slides after it
      const v = liveView();
      if (v) Object.assign(cm, { x: v[0], y: v[1], s: v[2], init: true });
      else {
        const s0 = Math.max(0.55, Math.min(1, (field.w - 32) / out.width));
        const vh = Math.max(200, field.h - COMPOSER), hubMid = out.hub.y + out.hub.h / 2;
        const y0 = out.height * s0 <= vh ? (vh - out.height * s0) / 2 : Math.min(0, Math.max(vh - out.height * s0, vh / 2 - hubMid * s0));
        Object.assign(cm, { s: s0, x: (field.w - out.width * s0) / 2, y: y0, init: true });
      }
      setZoom(cm.s);
    }
    setLay(out);
    const pf = pendingFocus.current;
    if (pf && targets.has(pf)) { pendingFocus.current = null; requestAnimationFrame(() => api.current.focus(pf, "user")); }
    // liveView reads the layout through refs, set above: it adds nothing this effect should rerun for
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [field, columns, expanded, measureTick, flip, reduce, tree, look]);

  // a card that changes state rings once in its new colour
  const prevState = useRef(new Map<string, NodeState>());
  useEffect(() => {
    const prev = prevState.current;
    for (const c of columns) for (const r of c.rows) {
      const was = prev.get(r.id);
      prev.set(r.id, r.state);
      if (!was || was === r.state || reduce) continue;
      ring(els.current.get(`s:${r.id}`), STATE_COLOR[r.state]);
    }
  }, [columns, reduce]);

  // every new step sends a spark from its card up the branch to the hub
  const sparks = useRef<Spark[]>([]);
  const seen = useRef(new Map<string, number>());
  useEffect(() => {
    const t = performance.now();
    for (const c of columns) for (const r of c.rows) {
      let n: number;
      if (r.id.startsWith(TASK)) {
        const [sid, tid] = r.id.slice(TASK.length).split(":");
        n = sid && tid ? chat[sid]?.subagentTasks[tid]?.content.filter(b => b.type === "tool_use").length ?? 0 : 0;
      } else n = chat[r.id]?.processLog.length ?? 0; // live steps only: history loading in is not a new step
      const was = seen.current.get(r.id);
      seen.current.set(r.id, n);
      if (was !== undefined && n > was && !reduce && sparks.current.length < SPARK_POOL) sparks.current.push({ id: r.id, born: t });
    }
  }, [columns, chat, reduce]);

  // ── lines: computed from the live (springing) positions every frame
  const svgRef = useRef<SVGSVGElement>(null);
  const tipsRef = useRef<SVGGElement>(null);
  /** Metro: the station on each side where the shared line turns off toward the projects */
  const junctions = useRef<(SVGGElement | null)[]>([]);
  /** where each station stands in the world, for its card */
  const jnAt = useRef<Record<"left" | "right", { x: number; y: number } | null>>({ left: null, right: null });
  /** when the opening is over: until then the lines grow with an ease-out, after it as before */
  const introEnd = useRef(0);
  const [hover, setHover] = useState<string | null>(null);
  /** the station under the pointer and where it stood when the pointer came, for its card */
  const [jnPop, setJnPop] = useState<{ side: "left" | "right"; at: { x: number; y: number }; closing?: boolean } | null>(null);
  /** the station's card goes out with a short fade, not all at once */
  const jnOpen = useRef(false);
  const closeJnPop = useCallback(() => {
    if (!jnOpen.current) return;
    jnOpen.current = false;
    setJnPop(p => (p && !p.closing ? { ...p, closing: true } : p));
    window.setTimeout(() => setJnPop(p => (p?.closing ? null : p)), 160);
  }, []);
  /** What the pointer is on, asked again: when the map moves under a resting pointer (a camera flight, a pan,
   *  a click that brings a side into view) the browser sends no "left", and a hover would stay lit. */
  const recheckHover = useCallback((el: Element | null) => {
    const n = el?.closest?.(".fr-node[data-id], .fr-junction[data-jn]");
    const id = n ? n.getAttribute("data-id") ?? n.getAttribute("data-jn") : null;
    setHover(h => (h && h !== id ? null : h));
    if (sig.current.hoverId && sig.current.hoverId !== id) sig.current.hoverId = null;
    if (!id?.startsWith("jn:")) closeJnPop();
  }, [closeJnPop]);
  const path = useRef(new Map<string, SVGPathElement>());
  /** Living roots: the tapered shape drawn for each root */
  const tapers = useRef(new Map<string, SVGPathElement>());
  /** the light that rides a working agent's whole route to the hub: one group of strokes per agent */
  const flows = useRef(new Map<string, SVGGElement>());
  const glowEls = useRef<SVGGElement[]>([]);
  const flowKeys = columns.flatMap(c => c.rows.filter(r => r.state === "working").map(r => r.id));
  const sockets = useRef(new Map<string, SVGGElement>());
  const upBtn = useRef<HTMLButtonElement>(null);
  const cursorRef = useRef<HTMLDivElement>(null);
  /** the off-screen pills, one per edge of the view */
  const edgeEls = useRef<Record<Edge, HTMLButtonElement | null>>({ top: null, bottom: null, left: null, right: null });
  /** what the frame loop reads about the waiting ones: who, in what state, named what */
  const waitingRef = useRef<string[]>([]);
  const byRowState = useRef(new Map<string, NodeState>());
  const titleRef = useRef(new Map<string, string>());
  useEffect(() => {
    waitingRef.current = waiting;
    byRowState.current = new Map(tree.map(t => [t.id, t.state]));
    titleRef.current = new Map(sessions.map(x => [x.id, x.title || "Session"]));
  });
  // a new look redraws the cables in its own way on the next frame
  useEffect(() => { layStamp.current++; }, [look]);
  // a cable that starts to flow gets its shape on the next frame
  const flowSig = flowKeys.join("|");
  useEffect(() => { layStamp.current++; }, [flowSig]);
  // the frame loop places the up button; a new selection asks it for one more frame
  useEffect(() => { selRef.current = sel; layStamp.current++; }, [sel]);

  useEffect(() => {
    let raf = 0, last = performance.now();
    const P = (id: string) => { const p = motion.current.get(id), b = sizes.current.get(id); return p && b ? { x: p.x, y: p.y, w: b.w, h: b.h } : null; };
    let drawnStamp = -1, upAnchored = false;
    const gridAt = { x: NaN, y: NaN, s: NaN };
    // the lights that draw the lines in, one per line while it grows
    const tips = new Map<string, SVGCircleElement>();
    const tipFor = (key: string) => {
      let t = tips.get(key);
      const g = tipsRef.current;
      if (!t && g) {
        t = document.createElementNS("http://www.w3.org/2000/svg", "circle");
        t.setAttribute("r", key.startsWith("root:") ? "3" : "2.4");
        t.setAttribute("class", "fr-tip");
        t.style.opacity = "0";
        g.appendChild(t);
        tips.set(key, t);
      }
      return t ?? null;
    };
    const dropTip = (key: string) => { tips.get(key)?.remove(); tips.delete(key); };
    /** the lit cable: the hovered (else the selected) node's whole way to the hub. A light runs out from the hub
     *  to it, a ring answers at its socket, then the cable breathes; let go, it fades. Two layers, so the old one
     *  fades while the new one runs. */
    const glow = [{ id: null as string | null, at: 0, out: 0, d: "", len: 0 }, { id: null as string | null, at: 0, out: 0, d: "", len: 0 }];
    let glowCur = 0;
    const byRow = new Map(columns.flatMap(c => c.rows.map(r => [r.id, r.state] as const)));
    /** every node's way to the hub, as last drawn */
    let lastLight = new Map<string, string>();
    const RUN = 560;
    const stepGlow = (now: number) => {
      // Metro draws no running light (see globals.css): nothing to step
      if (lookRef.current === "metro") return;
      const hov = sig.current.hoverId, pick = selRef.current;
      const want = hov && lastLight.has(hov) ? hov : pick && lastLight.has(pick) ? pick : null;
      if (want !== glow[glowCur]!.id) {
        const old = glow[glowCur]!;
        if (old.id) old.out = now;
        glowCur = 1 - glowCur;
        Object.assign(glow[glowCur]!, { id: want, at: now, out: 0, d: "", len: 0 });
      }
      glow.forEach((gl, i) => {
        const g = glowEls.current[i];
        if (!g || !gl.id) return;
        const t = now - gl.at, d = lastLight.get(gl.id) ?? gl.d;
        // at rest (run over, ring gone, same route, not fading): CSS keeps it breathing, nothing to do here
        if (!gl.out && d === gl.d && t > RUN + 600) return;
        const paths = g.querySelectorAll("path");
        if (d !== gl.d) { gl.d = d; paths.forEach(pa => pa.setAttribute("d", d)); gl.len = paths[0]?.getTotalLength() ?? 0; }
        const fade = gl.out ? 1 - (now - gl.out) / 320 : 1;
        if (fade <= 0) { gl.id = null; g.style.opacity = "0"; g.classList.remove("is-lit"); return; }
        const u = reduce ? 1 : ease(t / RUN), len = gl.len;
        // the run: the light grows from the hub end out to the node
        paths.forEach(pa => { pa.style.strokeDasharray = `${len} ${len}`; pa.style.strokeDashoffset = String(-len * (1 - u)); });
        g.style.opacity = String(Math.max(0, Math.min(1, fade * Math.min(1, t / 90 + 0.2))));
        g.classList.toggle("is-lit", u >= 1 && !gl.out);
        g.dataset.state = gl.id.startsWith("s:") ? byRow.get(gl.id.slice(2)) ?? "" : "";
        const [spark, ring] = g.querySelectorAll("circle");
        if (!spark || !ring || !(len > 0) || !d) return;
        const pt = paths[0]!.getPointAtLength(len * (1 - u));
        spark.setAttribute("cx", String(pt.x)); spark.setAttribute("cy", String(pt.y));
        spark.style.opacity = reduce ? "0" : u < 1 ? "1" : String(Math.max(0, 1 - (t - RUN) / 260));
        // the node answers: a ring opens at its socket as the light arrives
        const at = paths[0]!.getPointAtLength(0), r = (t - RUN + 80) / 520;
        ring.setAttribute("cx", String(at.x)); ring.setAttribute("cy", String(at.y));
        ring.setAttribute("r", String(3 + ease(r) * 9));
        ring.style.opacity = reduce || r <= 0 || r >= 1 ? "0" : String(0.6 * (1 - r));
      });
    };
    /** the selected node's place last frame: the camera follows its moves so it holds still on screen */
    let anchor: { id: string | null; x: number; y: number } = { id: null, x: 0, y: 0 };
    /** the focus cursor: a ring that glides from the last selection to the new one */
    const cur = { x: 0, y: 0, w: 0, h: 0, vx: 0, vy: 0, vw: 0, vh: 0, on: false };
    const stepCam = (dt: number) => {
      const c = cam.current, st = stageRef.current;
      if (!st) return false;
      const moving = !!flight.current || !!c.vx || !!c.vy;
      const f = flight.current;
      if (f) {
        const { view, done } = stepFlight(f, performance.now()), fd = fieldRef.current;
        c.s = fd.w / view[2];
        c.x = fd.w / 2 - view[0] * c.s;
        c.y = SAFE_TOP + (Math.max(200, fd.h - covered()) - SAFE_TOP) / 2 - view[1] * c.s;
        if (done) flight.current = null;
      } else if (c.vx || c.vy) {
        const f = Math.pow(0.92, dt * 60);
        c.x += c.vx * dt * 60; c.y += c.vy * dt * 60; c.vx *= f; c.vy *= f;
        if (Math.abs(c.vx) < 0.15 && Math.abs(c.vy) < 0.15) { c.vx = 0; c.vy = 0; }
      }
      st.style.transform = `translate(${c.x}px, ${c.y}px) scale(${c.s})`;
      // the dot grid behind the map is part of the world: it pans and scales with the camera (coarser when far out)
      const vw = viewRef.current;
      if (vw && (c.x !== gridAt.x || c.y !== gridAt.y || c.s !== gridAt.s)) {
        Object.assign(gridAt, { x: c.x, y: c.y, s: c.s });
        const g = GRID * c.s * (c.s < 0.6 ? 2 : 1);
        vw.style.backgroundPosition = `${c.x}px ${c.y}px`;
        vw.style.backgroundSize = `${g}px ${g}px`;
      }
      // A card's face (globals.css, .fr-face) is drawn to read at about the same size on screen at any zoom, up to
      // what a card has room for as the camera draws back, and only a little larger as it comes closer: the card
      // grows on screen and its text does not, so up close it has room for more, and lays out that much more
      // (card-face.tsx; Metro only, where a closed card is drawn at a fixed height). Quarter pixels, so the text is
      // laid out again only when its size really changes; the cards render again only when what they hold does.
      const faceFs = Math.round(Math.min(FACE_MAX, Math.max(FACE_MIN, (FACE_TEXT * Math.max(1, c.s) ** 0.15) / c.s)) * 4) / 4;
      const fs = `${faceFs}px`;
      if (st.style.getPropertyValue("--fr-face-fs") !== fs) st.style.setProperty("--fr-face-fs", fs);
      const room = lookRef.current === "metro" ? faceRoom(faceFs, FACE_ROOM) : { u: 0, m: 0 };
      if (room.u !== faceAt.current.u || room.m !== faceAt.current.m) { faceAt.current = room; setFaceRoomAt(room); }
      const pct = Math.round(c.s * 100);
      if (pct !== zoomShown.current) { zoomShown.current = pct; setZoom(c.s); }
      return moving;
    };
    /** where the camera stood last frame, and since when, so a hover is checked again once it settles */
    const camSeen = { x: NaN, y: NaN, s: NaN, at: 0, due: false };
    // one failed frame must never end the loop: the map would freeze mid-way (the opening stuck half drawn)
    let failed = false;
    const frame = (now: number) => {
      try { tick(now); } catch (err) {
        if (!failed) { failed = true; console.error("[fleet] a frame of the map failed; it carries on", err); }
        raf = requestAnimationFrame(frame);
      }
    };
    const tick = (now: number) => {
      const dt = Math.min(1 / 30, (now - last) / 1000);
      last = now;
      // dived, the map is behind the page: nothing to draw, and its reads would lay the page out every frame
      if (divedRef.current) { raf = requestAnimationFrame(frame); return; }
      stepCam(dt);
      {
        const c = cam.current;
        if (c.x !== camSeen.x || c.y !== camSeen.y || c.s !== camSeen.s) { camSeen.x = c.x; camSeen.y = c.y; camSeen.s = c.s; camSeen.at = now; camSeen.due = true; }
        else if (camSeen.due && now - camSeen.at > 120) {
          camSeen.due = false;
          const sg = sig.current;
          if (sg.pointerIn) recheckHover(document.elementFromPoint(sg.px, sg.py));
        }
      }
      // an off-screen question or failure gets a chip on the edge of the view, on the line
      // from the view's centre to the card, pointing at it: the camera stays where it is
      // what waits on the user out of sight: one quiet pill per edge of the view, pointing that way, named after
      // the nearest one with a count for the rest; nothing piles up over the cards
      {
        const fd = fieldRef.current, c = cam.current;
        const vh = Math.max(200, fd.h - covered()), cx0 = fd.w / 2, cy0 = SAFE_TOP + (vh - SAFE_TOP) / 2;
        const groups: Record<Edge, { id: string; x: number; y: number; d: number; failed: boolean }[]> = { top: [], bottom: [], left: [], right: [] };
        const L = 24, R = fd.w - 24, T = SAFE_TOP + 16, B = vh - 16;
        for (const id of waitingRef.current) {
          const p = motion.current.get(`s:${id}`), b = sizes.current.get(`s:${id}`);
          if (!p || !b) continue;
          const x0 = c.x + p.x * c.s, y0 = c.y + p.y * c.s, x1 = x0 + b.w * c.s, y1 = y0 + b.h * c.s;
          // a card with any of it in view needs no pointer
          if (Math.min(x1, fd.w) - Math.max(x0, 0) > 24 && Math.min(y1, vh) - Math.max(y0, SAFE_TOP) > 4) continue;
          const dx = (x0 + x1) / 2 - cx0, dy = (y0 + Math.min(y1, y0 + 60 * c.s)) / 2 - cy0;
          const tx = dx > 0 ? (R - cx0) / dx : dx < 0 ? (L - cx0) / dx : Infinity;
          const ty = dy > 0 ? (B - cy0) / dy : dy < 0 ? (T - cy0) / dy : Infinity;
          const k = Math.min(tx, ty);
          const edge: Edge = tx < ty ? (dx > 0 ? "right" : "left") : dy > 0 ? "bottom" : "top";
          groups[edge].push({ id, x: cx0 + dx * k, y: cy0 + dy * k, d: Math.hypot(dx, dy), failed: byRowState.current.get(id) === "failed" });
        }
        for (const edge of EDGES) {
          const el = edgeEls.current[edge], g = groups[edge].sort((a, b) => a.d - b.d);
          if (!el) continue;
          if (!g.length) { delete el.dataset.on; el.dataset.ids = ""; continue; }
          const ids = g.map(x => x.id).join(" ");
          if (el.dataset.ids !== ids) {
            el.dataset.ids = ids;
            const name = el.querySelector<HTMLElement>(".t"), more = el.querySelector<HTMLElement>(".n");
            if (name) name.textContent = titleRef.current.get(g[0]!.id) ?? "Session";
            if (more) more.textContent = g.length > 1 ? `+${g.length - 1}` : "";
            el.classList.toggle("is-failed", g.every(x => x.failed));
          }
          // on its edge, where the group lies on average, kept clear of the corners
          const w = el.offsetWidth || 140, avg = (f: (q: (typeof g)[number]) => number) => g.reduce((a, q) => a + f(q), 0) / g.length;
          const x = edge === "left" ? L + w / 2 : edge === "right" ? R - w / 2 : Math.max(L + w / 2 + 40, Math.min(R - w / 2 - 40, avg(q => q.x)));
          const y = edge === "top" ? T : edge === "bottom" ? B : Math.max(T + 40, Math.min(B - 40, avg(q => q.y)));
          el.style.transform = `translate(${x}px, ${y}px) translate(-50%, -50%)`;
          el.dataset.on = "1";
        }
      }
      // the way back to Fleetify only shows while its mark is out of sight; checked every
      // frame, since the camera moves without a new layout
      const ub0 = upBtn.current, hb = P("fleet");
      if (ub0) {
        let hubSeen = false;
        if (ub0.dataset.fleet && hb) {
          const fd = fieldRef.current, cm = cam.current;
          const mx0 = cm.x + hb.x * cm.s, my0 = cm.y + hb.y * cm.s, mx1 = mx0 + hb.w * cm.s, my1 = my0 + HUB_CORE.cy * 2 * cm.s;
          hubSeen = mx0 >= 0 && mx1 <= fd.w && my0 >= SAFE_TOP - 10 && my1 <= Math.max(200, fd.h - covered());
        }
        if (upAnchored && !hubSeen) ub0.dataset.on = "1"; else delete ub0.dataset.on;
      }
      // the focus cursor springs to the selected node's box, a little outside it
      const cursorEl = cursorRef.current, rid = selRef.current;
      if (cursorEl) {
        // the ring hugs the selected card as it is now (its live size, not the last layout's), and only a card:
        // the hub shows its selection by itself, and a node that went away takes the ring with it
        const rp = rid && rid !== "fleet" ? motion.current.get(rid) : undefined, rEl = rid && rid !== "fleet" ? els.current.get(rid) : undefined;
        if (rp && rEl && rEl.isConnected && rp.shown) {
          const tx = rp.x, ty = rp.y, tw = rEl.offsetWidth, th = Math.min(rEl.offsetHeight, 2000);
          // the first time it lands in place; after that it glides from wherever it last was, even after a gap
          if (!cur.on) {
            if (cur.w === 0) Object.assign(cur, { x: tx, y: ty, w: tw, h: th });
            Object.assign(cur, { vx: 0, vy: 0, vw: 0, vh: 0, on: true });
            cursorEl.dataset.on = "1";
          }
          // an ease-out follow, the same at any frame rate: it leaves at once and slows into place, never overshooting
          if (reduce) Object.assign(cur, { x: tx, y: ty, w: tw, h: th });
          else {
            const mv = 1 - Math.exp(-dt * 12), sz = 1 - Math.exp(-dt * 10);
            cur.x += (tx - cur.x) * mv; cur.y += (ty - cur.y) * mv;
            cur.w += (tw - cur.w) * sz; cur.h += (th - cur.h) * sz;
            if (Math.abs(tx - cur.x) < 0.3 && Math.abs(ty - cur.y) < 0.3 && Math.abs(tw - cur.w) < 0.3 && Math.abs(th - cur.h) < 0.3) Object.assign(cur, { x: tx, y: ty, w: tw, h: th });
          }
          cursorEl.style.transform = `translate(${cur.x}px, ${cur.y}px)`;
          cursorEl.style.width = `${cur.w}px`; cursorEl.style.height = `${cur.h}px`;
        } else if (cur.on) { cur.on = false; delete cursorEl.dataset.on; }
      }
      stepGlow(now);
      // nothing moving, nothing drawing in, no spark in flight, no new layout: rest
      let busy = drawnStamp !== layStamp.current || sparks.current.length > 0;
      if (!busy) for (const p of motion.current.values()) if (!p.shown || p.x !== p.tx || p.y !== p.ty) { busy = true; break; }
      if (!busy) for (const d of draws.current.values()) if (!d.done) { busy = true; break; }
      if (!busy) { raf = requestAnimationFrame(frame); return; }
      drawnStamp = layStamp.current;
      for (const [id, p] of motion.current) {
        const el = els.current.get(id);
        if (!el) continue;
        if (reduce) { p.x = p.tx; p.y = p.ty; p.vx = p.vy = 0; }
        else if (now >= p.showAt || p.shown) {
          // a spring, a touch under critical damping: quick, with no visible bounce
          p.vx += (SPRING.k * (p.tx - p.x) - SPRING.c * p.vx) * dt;
          p.vy += (SPRING.k * (p.ty - p.y) - SPRING.c * p.vy) * dt;
          p.x += p.vx * dt; p.y += p.vy * dt;
          if (Math.abs(p.tx - p.x) < 0.2 && Math.abs(p.vx) < 2) { p.x = p.tx; p.vx = 0; }
          if (Math.abs(p.ty - p.y) < 0.2 && Math.abs(p.vy) < 2) { p.y = p.ty; p.vy = 0; }
        }
        // the entrance: fades up and settles to full size, once
        const isHub = id === "fleet";
        const u = reduce ? 1 : (isHub ? easeOutBack : ease)((now - p.showAt) / (isHub ? intro().HUB_MS : APPEAR_MS));
        p.u = p.shown ? 1 : Math.min(1, u);
        if (!p.shown) {
          const lk = lookRef.current;
          const flicker = lk === "circuit" && !isHub && u > 0 && u < 0.7 ? (Math.sin(now / 23 + p.tx) > 0.2 ? 1 : 0.25) : 1;
          el.style.opacity = String(Math.min(1, isHub ? u * 1.6 : u) * flicker);
          el.style.scale = String(isHub ? (lk === "circuit" ? 0.92 + 0.08 * u : lk === "studio" ? 0.9 + 0.1 * u : 0.55 + 0.45 * u) : lk === "roots" ? 0.82 + 0.18 * u : lk === "studio" ? 0.985 + 0.015 * u : 0.96 + 0.04 * u);
          if (isHub) el.style.filter = u < 1 && lk !== "studio" ? `blur(${(1 - Math.min(1, u)) * 6}px)` : "";
          if (lk === "studio" && !isHub) el.style.translate = `0 ${6 * (1 - Math.min(1, u))}px`;
          else if (p.ex) el.style.translate = `${p.ex * (1 - Math.min(1, u))}px 0`;
          if (isHub && !el.dataset.rang && u > 0.35) { el.dataset.rang = "1"; el.classList.add("fr-hub-ring"); }
          if (u >= 1 && now - p.showAt >= (isHub ? intro().HUB_MS : APPEAR_MS)) { p.shown = true; el.style.opacity = ""; el.style.scale = ""; el.style.translate = ""; el.style.filter = ""; }
        }
        el.style.transform = `translate(${p.x}px, ${p.y}px)`;
        if (!el.dataset.placed && u > 0) el.dataset.placed = "1";
        if (!p.shown || p.x !== p.tx || p.y !== p.ty) drawnStamp = -1;
      }
      // the selected card holds still on screen while the tree moves around it (a card above opens, a new one arrives)
      const as = selRef.current, ap = as ? motion.current.get(as) : undefined;
      if (ap && anchor.id === as && !flight.current && !drag.current?.on) {
        const dx = ap.x - anchor.x, dy = ap.y - anchor.y;
        if (dx || dy) {
          const c = cam.current, stg = stageRef.current;
          c.x -= dx * c.s; c.y -= dy * c.s;
          if (stg) stg.style.transform = `translate(${c.x}px, ${c.y}px) scale(${c.s})`;
        }
      }
      anchor = { id: as, x: ap?.x ?? 0, y: ap?.y ?? 0 };
      const f = P("fleet"), L0 = layRef.current;
      if (L0 && f) {
        const set = (key: string, d: string) => {
          const el = path.current.get(key);
          if (!el) return;
          el.setAttribute("d", d);
          // Living roots: a root is a shape, wide where it leaves the core and fine at its end, grown with its line
          const tp = tapers.current.get(key);
          if (tp) {
            if (lookRef.current !== "roots" || !d) tp.setAttribute("d", "");
            else {
              const len = el.getTotalLength(), dr0 = draws.current.get(key);
              const grown = dr0 && !dr0.done ? Math.max(0, Math.min(1, (now - dr0.at) / dr0.dur)) : 1;
              const reach = len * easeOut(grown), n = 26, L: string[] = [], R: string[] = [];
              if (reach > 1) {
                for (let i = 0; i <= n; i++) {
                  const at = (reach * i) / n, a = el.getPointAtLength(at), b = el.getPointAtLength(Math.min(len, at + 1));
                  const tx = b.x - a.x, ty = b.y - a.y, l = Math.hypot(tx, ty) || 1, w = 3.4 * (1 - at / len) + 0.45;
                  L.push(`${(a.x - (ty / l) * w).toFixed(1)} ${(a.y + (tx / l) * w).toFixed(1)}`);
                  R.push(`${(a.x + (ty / l) * w).toFixed(1)} ${(a.y - (tx / l) * w).toFixed(1)}`);
                }
                tp.setAttribute("d", `M${L.join(" L")} L${R.reverse().join(" L")}Z`);
              } else tp.setAttribute("d", "");
            }
          }
          const dr = draws.current.get(key);
          if (dr && !dr.done) {
            const first0 = now < introEnd.current;
            const len = el.getTotalLength(), u = (first0 ? easeOut : easeInOut)((now - dr.at) / dr.dur);
            // an empty line (a project whose one row stands for its label has no trunk or branch) has nothing to
            // draw: WebKit throws on a point along an empty path, which would stop every frame after it
            if (!d || !(len > 0)) { dr.done = true; el.style.strokeDasharray = ""; el.style.strokeDashoffset = ""; dropTip(key); return; }
            el.style.strokeDasharray = `${len} ${len}`;
            el.style.strokeDashoffset = String(len * (1 - u));
            // the light that draws it: it rides the tip, brightest mid-way, and goes out as the line arrives
            const tip = tipFor(key);
            if (tip && now >= dr.at && u < 1) {
              const pt = el.getPointAtLength(len * u);
              tip.setAttribute("cx", String(pt.x)); tip.setAttribute("cy", String(pt.y));
              tip.style.opacity = String(Math.sin(Math.min(1, u) * Math.PI) * 0.95);
            }
            if (u >= 1) { dr.done = true; el.style.strokeDasharray = ""; el.style.strokeDashoffset = ""; dropTip(key); }
          }
        };
        const attach = (r: { y: number; h: number }) => r.y + Math.min(17, r.h / 2);
        const rr = 12;
        const cx = f.x + f.w / 2, cy = f.y + HUB_CORE.cy;
        // open, the hub is a card: the roots leave from its sides, not from under it
        const hubHalf = els.current.get("fleet")?.classList.contains("is-open") ? f.w / 2 + 6 : HUB_CORE.half;
        // each side's roots leave the mark at their own height, top to bottom in the
        // order of their projects, so no two curves ever cross
        const port = new Map<string, number>();
        for (const side of ["left", "right"] as const) {
          const list = columns.filter(c => L0.sides[c.project] === side).map(c => ({ p: c.project, y: P(`head:${c.project}`)?.y ?? cy })).sort((a, b) => a.y - b.y);
          const spread = lookRef.current === "metro" ? 0 : Math.min(MARK * 0.7, Math.max(0, list.length - 1) * 9);
          list.forEach((c, i) => port.set(c.p, cy - spread / 2 + (list.length > 1 ? (spread * i) / (list.length - 1) : 0)));
        }
        const metro = lookRef.current === "metro";
        const circuit = lookRef.current === "circuit" || metro;
        const bend = metro ? rr : 10;
        /** Metro: where each side's shared line turns off toward its projects, for its station */
        const junction: Record<"left" | "right", { x: number; y: number } | null> = { left: null, right: null };
        const curve = (x0: number, y0: number, x1: number, y1: number) => {
          const mx = (x0 + x1) / 2;
          if (!circuit) return `M${x0} ${y0} C${mx} ${y0} ${mx} ${y1} ${x1} ${y1}`;
          // Circuit: a trace, straight then square, its corners rounded
          const dy = y1 - y0, dx = x1 - x0, r = Math.min(bend, Math.abs(dy) / 2, Math.abs(dx) / 4);
          if (Math.abs(dy) < 1 || r < 1) return `M${x0} ${y0} L${x1} ${y1}`;
          const sx = Math.sign(dx), sy = Math.sign(dy);
          return `M${x0} ${y0} L${mx - sx * r} ${y0} Q${mx} ${y0} ${mx} ${y0 + sy * r} L${mx} ${y1 - sy * r} Q${mx} ${y1} ${mx + sx * r} ${y1} L${x1} ${y1}`;
        };
        const routeOf = new Map<string, string>();
        /** each node's way to the hub, drawn from the node: a card's whole route, a project's root */
        const lightOf = new Map<string, string>();
        // where each node's cable meets it, for the "up" button on the selected node's cable
        const anchors = new Map<string, { x: number; y: number; left: boolean }>();
        // where each project's root ends: at its label, or at its one row when the label is merged into it
        const endOf = (c: (typeof columns)[number]) => {
          const h = P(`head:${c.project}`);
          if (!h) return null;
          const left = L0.sides[c.project] === "left";
          const single = merged.has(c.project) ? c.rows[0] : undefined;
          const sr = single ? P(`s:${single.id}`) : null;
          return { hx: sr ? (left ? sr.x + sr.w : sr.x) : left ? h.x + h.w : h.x, hy: sr ? attach(sr) : h.y + h.h / 2 };
        };
        // Metro: a side's lines run out of the hub as one line into its station, and leave the station straight
        // up or down along one trunk, each turning off, on a rounded corner, level with its own project
        const lane = new Map<string, number>();
        for (const side of ["left", "right"] as const) set(`spine:${side}`, "");
        if (metro) for (const side of ["left", "right"] as const) {
          const sg = side === "left" ? -1 : 1, x0 = cx + sg * hubHalf;
          const ends = columns.filter(c => L0.sides[c.project] === side).flatMap(c => { const e = endOf(c); return e ? [{ p: c.project, ...e }] : []; });
          if (!ends.length) continue;
          // from the layout's places, not the nodes' current ones: the station never slides while nodes move
          const placed = columns.filter(c => L0.sides[c.project] === side).flatMap(c => { const hd = L0.heads[c.project]; return hd ? [sg < 0 ? hd.x + hd.w : hd.x] : []; });
          const near = placed.length ? (sg < 0 ? Math.max(...placed) : Math.min(...placed)) : sg < 0 ? Math.max(...ends.map(e => e.hx)) : Math.min(...ends.map(e => e.hx));
          const base = x0 + (near - x0) * 0.4;
          for (const e of ends) lane.set(e.p, base);
          junction[side] = { x: base, y: cy };
          // every line on this side leaves Fleetify along the same run into the station: draw that run once,
          // so a shared stretch is one line and not a dozen lines stacked on each other
          set(`spine:${side}`, `M${x0} ${cy} L${base} ${cy}`);
        }
        /** a Metro line through its points: straight runs with rounded corners, except the corner `square`
         *  (the turn at the station, hidden under it, so every line leaves the station itself) */
        const poly = (raw: [number, number][], square: number) => {
          const pts = raw.filter((q, i) => i === 0 || Math.hypot(q[0] - raw[i - 1]![0], q[1] - raw[i - 1]![1]) > 0.5);
          let dd = `M${pts[0]![0]} ${pts[0]![1]}`;
          for (let i = 1; i < pts.length - 1; i++) {
            const [x0, y0] = pts[i - 1]!, [x, y] = pts[i]!, [x1, y1] = pts[i + 1]!;
            const l0 = Math.hypot(x - x0, y - y0), l1 = Math.hypot(x1 - x, y1 - y);
            const r = raw.indexOf(pts[i]!) === square ? 0 : Math.min(bend, l0 / 2, l1 / 2);
            if (r < 0.5) { dd += ` L${x} ${y}`; continue; }
            dd += ` L${x - ((x - x0) / l0) * r} ${y - ((y - y0) / l0) * r} Q${x} ${y} ${x + ((x1 - x) / l1) * r} ${y + ((y1 - y) / l1) * r}`;
          }
          const last = pts[pts.length - 1]!;
          return pts.length > 1 ? `${dd} L${last[0]} ${last[1]}` : dd;
        };
        /** a Metro route from the hub port to a project: along its side's trunk for the first column; for an outer
         *  column, up to the clear band over the columns, across, and down the gap inside that column */
        const routeTo = (project: string, px0: number, py0: number, lx: number, hx0: number, hy0: number): [number, number][] => {
          const k = L0.cols?.[project] ?? 0, gx = L0.gutters?.[project];
          return k > 0 && gx !== undefined
            // always over the top: every line to an outer column shares one way round, so the inner column is
            // edged on one side only, never boxed in by lines going over and under it
            ? [[px0, py0], [lx, py0], [lx, L0.band], [gx, L0.band], [gx, hy0], [hx0, hy0]]
            : [[px0, py0], [lx, py0], [lx, hy0], [hx0, hy0]];
        };
        for (const c of columns) {
          const h = P(`head:${c.project}`);
          if (!h) continue;
          const left = L0.sides[c.project] === "left", s = left ? -1 : 1;
          const py = port.get(c.project) ?? cy, px = cx + s * hubHalf;
          const single = merged.has(c.project) ? c.rows[0] : undefined;
          // a project with one session of the same name has no label: its root goes straight to the row
          const sr = single ? P(`s:${single.id}`) : null;
          const hx = sr ? (left ? sr.x + sr.w : sr.x) : left ? h.x + h.w : h.x;
          const hy = sr ? attach(sr) : h.y + h.h / 2;
          // the root: one hairline curve out of the mark and level into the project
          const lx = lane.get(c.project);
          const way = metro && lx !== undefined ? routeTo(c.project, px, py, lx, hx, hy) : null;
          const rootD = way ? poly(way.slice(1), -1) : curve(px, py, hx, hy);
          const backD = way ? poly([...way].reverse(), way.length - 2) : curve(hx, hy, px, py);
          set(`root:${c.project}`, rootD);
          lightOf.set(`head:${c.project}`, backD);
          anchors.set(single ? `s:${single.id}` : `head:${c.project}`, { x: hx, y: hy, left });
          // the way back to the hub, the same shape as the root (Circuit and Metro run square), without its move
          const back = backD.replace(/^M[^LCQ]+/, "");
          if (single && sr) {
            const sk = sockets.current.get(single.id);
            // the socket arrives with its card, not before the line reaches it
            if (sk) { sk.setAttribute("transform", `translate(${hx} ${hy})`); const su = motion.current.get(`s:${single.id}`)?.u ?? 1; sk.style.opacity = su < 1 ? String(su) : ""; }
            routeOf.set(single.id, `M${hx} ${hy} ${back}`);
            set(`trunk:${c.project}`, "");
            set(`br:${single.id}`, "");
            continue;
          }
          // one trunk down the column, and one under every card that started others;
          // each card hangs off it on a short rounded branch
          const trunkX = left ? h.x + h.w - 10 : h.x + 10;
          const lastOf = new Map<string, number>();
          const ys = new Map<string, number>();
          for (const row of c.rows) {
            const r = P(`s:${row.id}`);
            if (!r) continue;
            const my = attach(r);
            ys.set(row.id, my);
            lastOf.set(row.depth > 0 && row.parent ? row.parent : "", my);
          }
          const fold = P(`fold:${c.project}`);
          if (fold) lastOf.set("", attach(fold));
          const top = lastOf.get("");
          set(`trunk:${c.project}`, top !== undefined ? `M${trunkX} ${h.y + h.h + 3} L${trunkX} ${top - rr}` : "");
          const up = new Map<string, string>();
          // the route passes under the project's label; its light skips that stretch, so it never crosses the name
          const across = `L${trunkX} ${h.y + h.h} L${trunkX} ${hy} L${hx} ${hy} `, under = `L${trunkX} ${h.y + h.h + 3} M${hx} ${hy} `;
          for (const row of c.rows) {
            const r = P(`s:${row.id}`), my = ys.get(row.id);
            if (!r || my === undefined) continue;
            const ax = left ? r.x + r.w : r.x;
            let fx = trunkX, rest: string;
            if (row.depth > 0 && row.parent) {
              const par = P(`s:${row.parent}`), pmy = ys.get(row.parent), pu = up.get(row.parent);
              if (!par || pmy === undefined || !pu) continue;
              fx = left ? par.x + par.w - 14 : par.x + 14;
              rest = `L${fx} ${par.y + par.h} L${fx} ${pmy} ${pu.replace(/^M[^L]+/, "")}`;
            } else rest = `${across}${back}`;
            const last = lastOf.get(row.id);
            if (last !== undefined) set(`trunk:${row.id}`, `M${left ? r.x + r.w - 14 : r.x + 14} ${r.y + r.h} L${left ? r.x + r.w - 14 : r.x + 14} ${last - rr}`);
            set(`br:${row.id}`, `M${fx} ${my - rr} Q${fx} ${my} ${fx + s * rr} ${my} L${ax} ${my}`);
            anchors.set(`s:${row.id}`, { x: ax, y: my, left });
            const sk = sockets.current.get(row.id);
            if (sk) { sk.setAttribute("transform", `translate(${ax} ${my})`); const su = motion.current.get(`s:${row.id}`)?.u ?? 1; sk.style.opacity = su < 1 ? String(su) : ""; }
            const u = `M${ax} ${my} L${fx + s * rr} ${my} Q${fx} ${my} ${fx} ${my - rr} ${rest}`;
            up.set(row.id, u);
            routeOf.set(row.id, u);
            lightOf.set(`s:${row.id}`, u.replace(across, under));
          }
          if (fold) {
            const my = attach(fold), ax = left ? fold.x + fold.w : fold.x;
            set(`br:fold:${c.project}`, `M${trunkX} ${my - rr} Q${trunkX} ${my} ${trunkX + s * rr} ${my} L${ax} ${my}`);
          }
        }
        for (const side of ["left", "right"] as const) {
          const el = junctions.current[side === "left" ? 0 : 1], at = junction[side];
          jnAt.current[side] = at;
          if (!el) continue;
          if (at) {
            el.setAttribute("transform", `translate(${at.x} ${at.y})`); el.style.display = "";
            const starts = columns.filter(c => L0.sides[c.project] === side).map(c => draws.current.get(`root:${c.project}`)).filter((d): d is Draw => !!d);
            const t = starts.some(d => d.done) ? 1 : starts.length ? Math.max(0, Math.min(1, (now - Math.min(...starts.map(d => d.at))) / 260)) : 1;
            el.style.opacity = t >= 1 ? "" : String(t);
          } else el.style.display = "none";
        }
        // the way up sits on the selected node's own cable, just above where it meets the node
        const ub = upBtn.current, an = selRef.current ? anchors.get(selRef.current) : undefined;
        upAnchored = false;
        const sb = selRef.current ? P(selRef.current) : null;
        if (ub && an && sb) { ub.style.transform = `translate(${an.left ? sb.x - 8 : sb.x + sb.w + 8}px, ${sb.y + 3}px) translateX(${an.left ? "-100%" : "0"})`; upAnchored = true; }
        // a working agent's light rides its whole route, card to hub, in one piece: no seams where the cables join
        for (const [id, g] of flows.current) {
          const d = routeOf.get(id) ?? "";
          // the light starts once its card has arrived: on the way in, nothing runs ahead of the line that leads to it
          // (visibility, not opacity: the comet's own animation drives its opacity)
          const hide = (motion.current.get(`s:${id}`)?.u ?? 1) < 1 ? "hidden" : "";
          if (g.style.visibility !== hide) g.style.visibility = hide;
          if (g.dataset.d === d) continue;
          g.dataset.d = d;
          g.querySelectorAll("path").forEach(p => p.setAttribute("d", d));
        }
        for (const [id, d] of routeOf) if (!lightOf.has(`s:${id}`)) lightOf.set(`s:${id}`, d);
        lastLight = lightOf;
        // a new step's spark rides its branch to the mark
        const svg = svgRef.current;
        if (!reduce && svg) {
          // sparks: each new step rides its branch to the hub, which answers with a beat
          const pool = svg.querySelectorAll<SVGGElement>("g[data-spark]");
          sparks.current = sparks.current.filter(sp => {
            const u = (now - sp.born) / SPARK_MS;
            if (u >= 1) {

              return false;
            }
            return !!routeOf.get(sp.id);
          });
          pool.forEach((g, i) => {
            const sp = sparks.current[i];
            if (!sp) { g.style.opacity = "0"; return; }
            const tr = g.querySelector("path"), d = routeOf.get(sp.id)!;
            if (!tr) return;
            tr.setAttribute("d", d);
            const len = tr.getTotalLength();
            if (!d || !(len > 0)) { g.style.opacity = "0"; return; }
            const u = easeInOut((now - sp.born) / SPARK_MS), at = u * len, pt = tr.getPointAtLength(at);
            // a bright head with a short tail behind it
            tr.style.strokeDasharray = `${Math.min(56, at)} ${len + 60}`;
            tr.style.strokeDashoffset = String(-Math.max(0, at - 56));
            g.querySelectorAll("circle").forEach(cl => { cl.setAttribute("cx", String(pt.x)); cl.setAttribute("cy", String(pt.y)); });
            g.style.opacity = String(Math.sin(Math.min(1, u * 1.05) * Math.PI));
          });
        }
      }
      raf = requestAnimationFrame(frame);
    };
    const start = () => { if (!raf) { last = performance.now(); raf = requestAnimationFrame(frame); } };
    const stop = () => { cancelAnimationFrame(raf); raf = 0; };
    const vis = () => (document.hidden ? stop() : start());
    document.addEventListener("visibilitychange", vis);
    start();
    return () => { stop(); document.removeEventListener("visibilitychange", vis); for (const t of tips.values()) t.remove(); tips.clear(); };
  }, [columns, merged, reduce, recheckHover]);

  // hover: the path from a node back to the hub comes forward
  const lit = useMemo(() => {
    if (!hover) return null;
    const set = new Set<string>(["fleet"]);
    if (hover.startsWith("jn:")) {
      for (const c of columns) if (lay?.sides[c.project] === hover.slice(3)) {
        set.add(`head:${c.project}`); set.add(`root:${c.project}`); set.add(`trunk:${c.project}`);
        c.rows.forEach(r => { set.add(`s:${r.id}`); set.add(`br:${r.id}`); set.add(`trunk:${r.id}`); });
      }
      return set;
    }
    for (const c of columns) {
      if (hover === `head:${c.project}`) { set.add(hover); set.add(`root:${c.project}`); set.add(`trunk:${c.project}`); c.rows.forEach(r => { set.add(`s:${r.id}`); set.add(`br:${r.id}`); set.add(`trunk:${r.id}`); }); }
      const row = c.rows.find(r => `s:${r.id}` === hover);
      if (!row) continue;
      set.add(`head:${c.project}`); set.add(`root:${c.project}`);
      let cur: TreeRow | undefined = row;
      while (cur) { set.add(`s:${cur.id}`); set.add(`br:${cur.id}`); set.add(`trunk:${cur.parent ?? c.project}`); const pid: string | null = cur.parent; cur = pid ? c.rows.find(r => r.id === pid) : undefined; }
    }
    return set;
  }, [hover, columns, lay]);

  /** While a search or filter is on: what it keeps, their sub-agents, their projects and the hub stay lit. */
  const keepNode = (id: string) => {
    if (!keep || id === "fleet") return true;
    if (id.startsWith("head:") || id.startsWith("fold:")) { const pr = id.slice(id.indexOf(":") + 1); return [...keep].some(h => byId.get(h) && projectOf(byId.get(h)!) === pr); }
    const rid = id.slice(2);
    return keep.has(rid.startsWith(TASK) ? rid.slice(TASK.length).split(":")[0]! : rid);
  };
  /** With the keyboard in use, each waiting card carries its number for 1–9 (unless the digits pick an answer). */
  const badgeOf = (id: string) => {
    if (!kbd || simpleAsk || !id.startsWith("s:")) return null;
    const i = numbered.indexOf(id.slice(2));
    return i >= 0 ? String(i + 1) : null;
  };
  const node = (id: string, cls: string, child: ReactNode, onClick?: () => void) => (
    <div key={id} data-id={id} ref={el => { if (el) els.current.set(id, el); else els.current.delete(id); }}
      className={`fr-node ${cls}${sel === id ? " is-selected" : ""}${!keepNode(id) ? " is-dim" : ""}${palette?.trim() && id.startsWith("s:") && keep?.has(id.slice(2)) ? " is-hit" : ""}${id.startsWith("s:") && picked.has(id.slice(2)) ? " is-picked" : ""}`}
      onPointerEnter={() => { setHover(id); sig.current.hoverId = id; sig.current.hoverSince = clockNow(); }}
      onPointerLeave={() => { setHover(h => (h === id ? null : h)); if (sig.current.hoverId === id) sig.current.hoverId = null; }} onClick={onClick}>
      {child}
      {badgeOf(id) && <span className={`fr-kbadge${waiting.includes(id.slice(2)) ? " is-waiting" : ""}`} aria-hidden>{badgeOf(id)}</span>}
    </div>
  );

  const edgeKeys: { key: string; cls: string }[] = [{ key: "spine:left", cls: "spine" }, { key: "spine:right", cls: "spine" }];
  for (const c of columns) {
    edgeKeys.push({ key: `trunk:${c.project}`, cls: "trunk" });
    for (const r of c.rows) {
      if (c.rows.some(x => x.parent === r.id)) edgeKeys.push({ key: `trunk:${r.id}`, cls: "trunk" });
      edgeKeys.push({ key: `br:${r.id}`, cls: `br br--${r.state}${r.depth ? " br--child" : ""}` });
    }
    if (c.tail && (c.doneFolded || expanded.has(c.name))) edgeKeys.push({ key: `br:fold:${c.project}`, cls: "br br--done" });
  }
  // one level up from what is selected: a sub-agent's session, a session's project, a project's Fleetify
  const up = (() => {
    if (!sel || sel === "fleet") return null;
    if (sel.startsWith("head:")) return { to: "fleet", label: "Fleetify" };
    const id = sel.slice(2);
    for (const c of columns) {
      const row = c.rows.find(r => r.id === id);
      if (!row) continue;
      if (row.parent) return { to: `s:${row.parent}`, label: byId.get(row.parent)?.title || "Session" };
      if (merged.has(c.project)) return { to: "fleet", label: "Fleetify" };
      return { to: `head:${c.project}`, label: c.name };
    }
    return null;
  })();
  const goUp = () => {
    if (!up) return;
    if (up.to === "fleet") { setSel(null); centerHub(); return; }
    if (up.to.startsWith("head:")) { setSel(up.to); userPick.current = null; fitProject(up.to.slice(5)); return; }
    select(up.to);
  };
  const pathRef = (key: string) => (el: SVGPathElement | null) => { if (el) path.current.set(key, el); else path.current.delete(key); };
  const taperRef = (key: string) => (el: SVGPathElement | null) => { if (el) tapers.current.set(key, el); else tapers.current.delete(key); };
  const flowRef = (key: string) => (el: SVGGElement | null) => { if (el) flows.current.set(key, el); else flows.current.delete(key); };
  // cards widen to use the room each side of the hub, within limits
  const cardW = Math.round(Math.max(400, Math.min(440, (field.w - 150) / 2 - TREE.rootGap - TREE.pad - TREE.branch - TREE.indent - 6)));

  /** Fleet's island: the agents, what the working ones are doing, the oldest thing waiting, and the toolbar. */
  const island = () => {
    const stateOf = new Map(tree.map(t => [t.id, t.state]));
    /** what an agent is doing (its step under way, else its last), as the cards say it */
    const doing = (id: string) => {
      const cs = chat[id], log = logOf(cs).filter(e => !/^todowrite$/i.test(e.name));
      const run = [...log].reverse().find(e => e.status === "running") ?? log[log.length - 1];
      return run ? inWords(run) : cs?.streamingThinking ? "Thinking" : "";
    };
    const agents: IslandAgent[] = sessions.map(x => {
      const cs = chat[x.id], state = stateOf.get(x.id) ?? "done";
      const last = cs?.messages?.[cs.messages.length - 1]?.timestamp;
      const pr = cs?.permissionRequest, q = cs?.askQuestion?.questions?.[0];
      // a line that says where it is: what it asks, what it is doing, or what it last said (never a raw command line when done)
      const said = gist(lastText(cs, "assistant") ?? "").text;
      const sub = pr ? `wants to run ${pr.command || pr.tool_name}` : q ? q.question : state === "working" ? doing(x.id) : state === "failed" ? (said || "stopped with an error") : said || doing(x.id);
      return { id: x.id, title: x.title || "Session", state, sub, project: projectOf(x), at: last ? new Date(last).getTime() || undefined : new Date(x.created_at).getTime() || undefined, perm: !!pr };
    });
    const live: IslandLive[] = agents.filter(a => a.state === "working").map(a => {
      const cs = chat[a.id], todos = planOf(logOf(cs));
      // the run started with the user's last message
      const asked = [...(cs?.messages ?? [])].reverse().find(m => m.role === "user")?.timestamp;
      return { id: a.id, title: a.title, text: doing(a.id) || "Thinking", since: asked ? new Date(asked).getTime() || undefined : undefined,
        plan: todos.length ? { done: todos.filter(t => t.status === "completed").length, total: todos.length } : undefined };
    });
    // the one waiting longest: by when its last message came, from state (not the camera's refs, read while rendering)
    const lastAt = (id: string) => { const m = chat[id]?.messages; return m?.length ? new Date(m[m.length - 1]!.timestamp).getTime() || 0 : 0; };
    const firstNeed = sessions.map(x => x.id).filter(id => chat[id]?.permissionRequest || chat[id]?.askQuestion).sort((a, b) => lastAt(a) - lastAt(b))[0];
    let need: IslandNeed | null = null;
    if (firstNeed) {
      const cs = chat[firstNeed], pr = cs?.permissionRequest, q = cs?.askQuestion?.questions?.[0];
      const title = byId.get(firstNeed)?.title || "Session";
      if (pr) need = { id: firstNeed, title, kind: "perm", text: String(pr.command || pr.tool_name || "a tool") };
      else if (q) need = { id: firstNeed, title, kind: "ask", text: q.question };
    }
    /** everything the island's detail shows about one agent */
    const detailOf = (id: string): IslandDetail => {
      const x = byId.get(id), cs = chat[id], log = logOf(cs), steps = log.filter(e => !/^todowrite$/i.test(e.name));
      const state = stateOf.get(id) ?? "done", pr = cs?.permissionRequest, ask = cs?.askQuestion, q0 = ask?.questions?.[0];
      const todos = planOf(log), cur = todos.find(t => t.status === "in_progress");
      const errored = [...steps].reverse().find(e => e.status === "errored");
      const reply = lastText(cs, "assistant");
      const now: IslandDetail["now"] = pr ? { kind: "perm", text: String(pr.command || pr.tool_name || "a tool") }
        : q0 ? { kind: "ask", text: q0.question, options: !q0.multiSelect && ask!.questions.length === 1 ? q0.options.map(o => o.label) : undefined }
        : state === "working" ? { kind: "step", text: doing(id) || "thinking" }
        : state === "failed" ? { kind: "failed", text: (typeof errored?.output === "string" && errored.output.trim() ? errored.output.trim().split("\n")[0]! : "") || (reply ? gist(reply).text : "It stopped with an error") }
        : reply ? { kind: "reply", text: gist(reply).text } : { kind: "idle", text: "Nothing yet" };
      return {
        project: x ? projectOf(x) : "", branch: x?.worktree_branch ?? null, model: modelName(x?.model_name), cost: x ? lineOfUse(x, usage, Date.now(), { estimate: true })?.text ?? "" : "",
        task: lastText(cs, "user", true) ?? undefined, now,
        steps: steps.length, failed: steps.filter(e => e.status === "errored").length, files: filesTouched(log).length,
        plan: todos.length ? { done: todos.filter(t => t.status === "completed").length, total: todos.length, current: cur ? cur.activeForm || cur.content : undefined } : undefined,
        since: x ? new Date(x.created_at).getTime() || undefined : undefined,
      };
    };
    /** a new session, in a project when one is given: the composer opens with it */
    const newSessionIn = (path?: string) => {
      if (!path) { window.dispatchEvent(new Event("fleet:new-agent")); return; }
      void useAppStore.getState().openComposer().then(() => useAppStore.getState().setComposerField({ projectPath: path }));
    };
    const answerAsk = (id: string, label: string) => {
      const ask = useChatStore.getState().sessions[id]?.askQuestion, q0 = ask?.questions?.[0];
      if (!ask || !q0) return;
      void wsManager.sendAskQuestionResponse(id, ask.id, true, [{ header: q0.header, question: q0.question, selected: [label] }]);
      say(`Answered: ${label}`);
    };
    return (
      <FleetIsland use={fleetUse(sessions, usage)} liveNow={liveNow} detailOf={detailOf} sessionOf={id => byId.get(id)}
        actionsOf={id => { const sx = byId.get(id); return sx ? sessionActions(sx, (stateOf.get(id) ?? "done") === "working").map(a => ({ key: a.key, label: a.label, danger: a.key === "stop" || a.key === "restart", run: () => { void a.fn().catch(() => {}); } })) : []; }}
        onStopMany={ids => stopAll(ids)} onArchive={ids => { void Promise.allSettled(ids.map(id => archiveSession(id))); say(`Archived ${ids.length} agent${ids.length === 1 ? "" : "s"}`); }}
        onFitProject={fitProject} onNewSession={newSessionIn} onMessageAll={() => runCommand("fleet:all")} onAlways={id => answer(id, true, true)} onAnswer={answerAsk} onReply={id => replyTo(id)} search={{ query: palette, setQuery: setPalette, close: closePalette, commands, sessions: findable, onRun: runCommand, onSession: goSession }} agents={agents} counts={counts} live={live} need={need} waiting={waiting.length} note={toast} filter={filter}
        camera={{
          mode: !autoOn ? "still" : camBase === "user" ? "user" : "follow",
          onMode: () => { if (!autoOn) { setCamMode("follow"); recenter(); } else if (camBase === "user") recenter(); else setCamMode("still"); },
          zoom, onZoomIn: () => zoomBy(ZOOM.step), onZoomOut: () => zoomBy(1 / ZOOM.step), onFullSize: zoomFull, onFit: () => fit(),
          anyOpen, onToggleAll: toggleAll,
        }}
        feed={feed.filter(e => e.kind !== "step").slice(0, 4)} unread={unread} now={now} titleOf={id => byId.get(id)?.title || "Session"}
        onFilter={setFilter} onSearch={openSearch} onAllow={id => answer(id, true)} onDeny={id => answer(id, false)} onGo={id => goSession(id)} onDive={id => onOpen(id)} onStop={id => stopAll([id])}
        onNextWaiting={nextWaiting} onActivity={toggleActivity} onHelp={toggleHelp} />
    );
  };

  return (
    <NowCtx.Provider value={now}><FaceCtx.Provider value={faceRoomAt}>
      <div className={`fr-map${panelId ? " is-dived" : ""}`}>
        <div ref={viewRef} className={`fr-view${keep ? " is-searching" : ""}`} onContextMenu={onMenu} onPointerMoveCapture={onViewPointerMove} onPointerEnter={() => { sig.current.pointerIn = true; }} onPointerLeave={() => { sig.current.pointerIn = false; sig.current.hoverId = null; }} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={onUp} onClickCapture={onClickCapture} onClick={onClickView} onDoubleClick={onDouble}>
            <div ref={stageRef} className="fr-stage" style={{ width: lay?.width ?? "100%", height: lay?.height ?? "100%", ["--fr-card-w" as string]: `${cardW}px`, ["--fr-body-max" as string]: `${Math.max(220, field.h - COMPOSER - 210)}px` }}>
              <svg ref={svgRef} aria-hidden className="fr-lines" width={lay?.width ?? 0} height={lay?.height ?? 0}>
                {/* a root is brightest where it leaves Fleetify and fades toward its project: light from the core */}
                <defs>
                  {lay && columns.map((c, i) => {
                    const hx = lay.hub.x + lay.hub.w / 2, end = lay.heads[c.project] ?? lay.rows[c.rows[0]?.id ?? ""];
                    if (!end) return null;
                    const ex = lay.sides[c.project] === "left" ? end.x + end.w : end.x;
                    return (
                      <linearGradient key={c.project} id={`fr-rootg-${i}`} gradientUnits="userSpaceOnUse" x1={hx} y1={0} x2={ex} y2={0}>
                        <stop offset="0" stopColor="var(--c-high)" stopOpacity=".42" />
                        <stop offset="1" stopColor="var(--c-high)" stopOpacity=".1" />
                      </linearGradient>
                    );
                  })}
                </defs>
                {columns.map(c => (
                  <path key={`taper:${c.project}`} ref={taperRef(`root:${c.project}`)}
                    className={`fr-taper fr-taper--${projState.get(c.project)}${lit?.has(`root:${c.project}`) ? " is-on" : ""}`} />
                ))}
                {/* status roots first, quiet ones over them: where Metro's lines share a run out of the hub, that run stays
                    neutral; a lit (hovered) root goes over everything, so its whole way to the hub shows */}
                {columns.map((c, i) => ({ c, i })).sort((a, b) => (lit?.has(`root:${a.c.project}`) ? 1 : 0) - (lit?.has(`root:${b.c.project}`) ? 1 : 0)
                  || STATE_RANK[projState.get(a.c.project) ?? "done"] - STATE_RANK[projState.get(b.c.project) ?? "done"]).map(({ c, i }) => (
                  <path key={`root:${c.project}`} ref={pathRef(`root:${c.project}`)} style={{ ["--fr-root-paint" as string]: `url(#fr-rootg-${i})` }}
                    className={`fr-edge fr-root fr-root--${projState.get(c.project)}${lit?.has(`root:${c.project}`) ? " is-on" : ""}`} />
                ))}
                {edgeKeys.map(e => (
                  <path key={e.key} ref={pathRef(e.key)}
                    className={`fr-edge ${e.cls.split(" ").map(c => `fr-edge--${c}`).join(" ")}${lit?.has(e.key) ? " is-on" : ""}`} />
                ))}
                {!reduce && flowKeys.map(k => (
                  // each agent's light starts at its own moment, so several working agents never pulse in step
                  <g key={`flow:${k}`} ref={flowRef(k)} className="fr-comet" style={{ ["--fr-comet-at" as string]: `${-((hashOf(k) % 1000) / 1000) * 2.2}s` }}>
                    <path className="glow" /><path className="tail" /><path className="body" /><path className="head" />
                  </g>
                ))}
                {columns.flatMap(c => c.rows.map(r => (
                  <g key={`sk-${r.id}`} data-sk={r.id} ref={el => { if (el) sockets.current.set(r.id, el); else sockets.current.delete(r.id); }} className={`fr-socket fr-socket--${r.state}`}>
                    <circle className="dot" r={r.depth ? 2.4 : 3} />
                  </g>
                )))}
                <g ref={tipsRef} className="fr-tips" />
                {[0, 1].map(i => (
                  <g key={`glow-${i}`} ref={el => { if (el) glowEls.current[i] = el; }} className="fr-glow" style={{ opacity: 0 }}>
                    <path className="halo" /><path className="core" /><circle className="spark" r={2.6} /><circle className="ring" r={3} />
                  </g>
                ))}
                {Array.from({ length: SPARK_POOL }, (_, i) => (
                  <g key={`spark-${i}`} data-spark={i} className="fr-spark" style={{ opacity: 0 }}>
                    <path className="track" />
                    <circle className="halo" r={8} /><circle className="core" r={2.6} />
                  </g>
                ))}
                {/* Metro's stations, last so nothing shows through them: one ring, in the colour of the most urgent
                    line leaving it. Hover lights that side's lines and says what is on it; a click brings the side into view. */}
                {(["left", "right"] as const).map((side, i) => {
                  const ps = columns.filter(c => lay?.sides[c.project] === side);
                  return (
                    <g key={`jn-${side}`} ref={el => { junctions.current[i] = el; }} style={{ display: "none" }}
                      className={`fr-junction fr-junction--${worst(ps.map(c => projState.get(c.project) ?? "done"))}${hover === `jn:${side}` ? " is-hover" : ""}`}
                      data-jn={`jn:${side}`}
                      onPointerEnter={() => { setHover(`jn:${side}`); sig.current.hoverId = `jn:${side}`; sig.current.hoverSince = clockNow(); const at = jnAt.current[side]; jnOpen.current = !!at; setJnPop(at ? { side, at } : null); }}
                      onPointerLeave={() => { setHover(h => (h === `jn:${side}` ? null : h)); if (sig.current.hoverId === `jn:${side}`) sig.current.hoverId = null; closeJnPop(); }}
                      onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); setHover(null); sig.current.hoverId = null; closeJnPop(); fitSide(side); }}>
                      <circle className="hit" r={14} />
                      <circle className="ring" r={4.5} />
                    </g>
                  );
                })}
              </svg>

              <div ref={cursorRef} className="fr-cursor" aria-hidden />
              <button ref={upBtn} type="button" className="fr-up" data-fleet={up?.to === "fleet" ? "1" : undefined} onClick={e => { e.stopPropagation(); goUp(); }} title={up ? `Up to ${up.label}` : undefined} aria-hidden={!up}>
                <ArrowUp size={11} strokeWidth={2.4} />{up?.to === "fleet" && <LogoMark size={13} ariaLabel="" />}<span>{up?.label}</span>
              </button>
              {jnPop && (() => {
                const { side, at } = jnPop;
                const ps = columns.filter(c => lay?.sides[c.project] === side && c.lead), agents = tree.filter(t => ps.some(c => c.name === t.project));
                const n = (st: NodeState) => agents.filter(t => t.state === st).length;
                return (
                  <div className={`fr-jn-pop fr-jn-pop--${side}${jnPop.closing ? " is-closing" : ""}`} style={{ transform: `translate(${at.x + (side === "left" ? 16 : -16)}px, ${at.y + 44}px)${side === "right" ? " translateX(-100%)" : ""}` }}>
                    <div className="fr-jn-h"><b>{ps.length} project{ps.length === 1 ? "" : "s"}</b><span>{agents.length} agent{agents.length === 1 ? "" : "s"}</span></div>
                    {(n("needs") > 0 || n("failed") > 0 || n("working") > 0) && (
                      <div className="fr-jn-sum">
                        {n("needs") > 0 && <span className="t-needs">{n("needs")} need{n("needs") === 1 ? "s" : ""} you</span>}
                        {n("failed") > 0 && <span className="t-failed">{n("failed")} failed</span>}
                        {n("working") > 0 && <span className="t-working">{n("working")} working</span>}
                      </div>
                    )}
                    {ps.map(c => (
                      <div key={c.project} className="fr-jn-row"><i className={`d-${projState.get(c.project) ?? "done"}`} /><span>{c.name}</span><em>{agents.filter(t => t.project === c.name).length}</em></div>
                    ))}
                    <div className="fr-jn-f">Click to bring this side into view</div>
                  </div>
                );
              })()}
              {node("fleet", "fr-hub", (
                <Hub counts={counts} markRef={markRef} fleetBusy={fleetBusy} thread={null} />
              ))}

              {columns.map(c => {
                const inProj = tree.filter(t => t.project === c.name);
                const projUse = fleetUse(sessions.filter(s => projectOf(s) === c.name), usage);
                const projMoney = projUse.paid > 0 ? `$${projUse.paid.toFixed(2)}` : "";
                const side = lay?.sides[c.project] ?? "right";
                return (
                  <div key={c.project} style={{ display: "contents" }}>
                    {node(`head:${c.project}`, `fr-proj fr-proj--${projState.get(c.project)} fr-proj--${side}${merged.has(c.project) ? " fr-proj--merged" : ""}${c.lead ? "" : " fr-proj--cont"}`, merged.has(c.project) ? null : !c.lead ? (
                      // a spill stack says whose cards these are, quietly: the counts stay with the project's own label
                      <span className="fr-proj-name">{c.name}</span>
                    ) : (
                      <>
                        {(projState.get(c.project) === "needs" || projState.get(c.project) === "failed") && <i className={`fr-proj-dot d-${projState.get(c.project)}`} />}
                        <span className="fr-proj-name">{c.name}</span>
                        <span className="fr-proj-n">{inProj.length}</span>
                        {projMoney && <span className="fr-proj-n" title="Paid per use, on API keys">{projMoney}</span>}
                      </>
                    ))}
                    {c.rows.map(r => {
                      const cls = `fr-row fr-row--${side}`;
                      if (r.id.startsWith(TASK)) {
                        const [sid, tid] = r.id.slice(TASK.length).split(":");
                        const task = sid && tid ? chat[sid]?.subagentTasks[tid] : undefined;
                        if (!task) return null;
                        return node(`s:${r.id}`, cls, <SubagentCard task={task} open={isOpen(r.id, r.state)} onToggle={() => toggle(r.id, r.state)} />);
                      }
                      const s = byId.get(r.id);
                      if (!s) return null;
                      return node(`s:${r.id}`, cls, <SessionCard session={s} cs={chat[s.id]} state={r.state} open={isOpen(s.id, r.state)} onToggle={() => toggle(s.id, r.state)} onOpen={() => onOpen(s.id)} talk={!!dock && !picked.size && selId === s.id}
                        from={look === "metro" && s.parent_id ? byId.get(s.parent_id)?.title || undefined : undefined} />);
                    })}
                    {c.tail && (c.doneFolded > 0 || expanded.has(c.name)) && node(`fold:${c.project}`, `fr-row fr-row--${side} fr-click`, (
                      <span className="fr-fold">{expanded.has(c.name) ? "Hide finished" : <><Check size={11} strokeWidth={2.4} />{c.doneFolded} done</>}</span>
                    ), () => setExpanded(e => { const n = new Set(e); if (n.has(c.name)) n.delete(c.name); else n.add(c.name); return n; }))}
                  </div>
                );
              })}
            </div>
        </div>
        <div className="fr-chips">
          {EDGES.map(edge => (
            <button key={edge} type="button" className={`fr-chip fr-chip--${edge}`} ref={el => { edgeEls.current[edge] = el; }}
              onClick={e => {
                // each press goes to the next one that way, nearest first
                const ids = (e.currentTarget.dataset.ids ?? "").split(" ").filter(Boolean);
                if (!ids.length) return;
                const at = sel?.startsWith("s:") ? ids.indexOf(sel.slice(2)) : -1;
                select(`s:${ids[(at + 1) % ids.length]}`);
              }} title="Waiting on you over there: show it">
              <ArrowUp size={11} strokeWidth={2.6} style={{ transform: `rotate(${EDGE_TURN[edge]}deg)` }} />
              <span className="t" /><em className="n" />
            </button>
          ))}
        </div>
        {welcome && (
          <button type="button" className="fr-welcome" onClick={() => { setWelcome(null); recenter(); }}>
            While you were away:
            {welcome.needs > 0 && <b className="n">{welcome.needs} need{welcome.needs === 1 ? "s" : ""} you</b>}
            {welcome.failed > 0 && <b className="f">{welcome.failed} failed</b>}
            {welcome.done > 0 && <b>{welcome.done} finished</b>}
          </button>
        )}
        {menu && (() => {
          const ms = byId.get(menu.id);
          if (!ms) return null;
          const row = allRows.find(r => r.id === menu.id);
          const live = row?.state === "working";
          const folder = ms.worktree_path ?? ms.project_path;
          const fd = field;
          return (
            <div className={`fr-menu${menu.up ? " is-up" : ""}`} role="menu" style={menu.up ? { right: Math.max(8, fd.w - menu.x), bottom: Math.max(8, fd.h - menu.y) } : { left: Math.min(menu.x, fd.w - 220), top: Math.min(menu.y, Math.max(0, fd.h - COMPOSER - 260)) }} onPointerDown={e => e.stopPropagation()} onClick={onMenuClick}>
              <div className="fr-menu-h">{ms.title || "Session"}</div>
              {row && <button type="button" role="menuitem" data-act="toggle">{isOpen(row.id, row.state) ? <ChevronsDownUp size={13} /> : <ChevronsUpDown size={13} />}{isOpen(row.id, row.state) ? "Close card" : "Open card"}<kbd>Space</kbd></button>}
              <button type="button" role="menuitem" data-act="open"><ExternalLink size={13} />Open the full chat<kbd>↵</kbd></button>
              {!dock && <button type="button" role="menuitem" data-act="reply"><Reply size={13} />Reply<kbd>R</kbd></button>}
              <i />
              {sessionActions(ms, live).map(a => (
                <button key={a.key} type="button" role="menuitem" className={a.key === "stop" ? "is-danger" : undefined} data-act={`do:${a.key}`}>{a.icon}{a.label}</button>
              ))}
              <i />
              {ms.worktree_branch && <button type="button" role="menuitem" data-act="branch"><Copy size={13} />Copy branch</button>}
              {folder && <button type="button" role="menuitem" data-act="path"><Copy size={13} />Copy folder path</button>}
            </div>
          );
        })()}
        {/* dived, the map is out of sight: its filters and camera controls step aside */}
        {/* the island in the middle of the header holds the toolbar; without its slot, the toolbar as it was */}
        {!panelId && head?.mid && createPortal(island(), head.mid)}
        {!panelId && !head?.mid && inHead(head?.left, <FilterBar filter={filter} counts={counts} compact={field.w < 1180} inHead={!!head?.left} onFilter={setFilter} onPalette={openSearch} />)}
        {palette !== null && !(head?.mid && !panelId) && (
          <Palette commands={commands} sessions={findable} query={palette} setQuery={setPalette} onClose={closePalette} onSession={goSession} onRun={runCommand} />
        )}
        {palette === null && !picked.size && (fleetSel || !sel) && dock && inHead(dock, (
          <ActionBar docked title="Fleet" state={null} lead={<LogoMark size={14} ariaLabel="" />}
            details={broadcast ? <span className="fr-facts-line"><span>{`Your message goes to every working agent (${working.length})`}</span></span>
              : <FleetLine sessionId={fleetSessionId ?? null} onOpen={() => onOpen("fleet")} idle="Starts, steers and stops your agents" />}
            hints={kbd ? prompts : undefined} onClose={clearSel} onAction={runCommand}
            actions={[
              { id: "fleet:new", label: "New session" },
              ...(working.length ? [{ id: "fleet:all", label: broadcast ? "Talk to Fleet" : `Message all working (${working.length})`, tone: broadcast ? "tint" as const : undefined }] : []),
              ...(working.length ? [{ id: "fleet:stop", label: confirmStop ? `Confirm: stop ${working.length}` : `Stop all (${working.length})`, tone: "danger" as const }] : []),
            ]} />
        ))}
        {palette === null && picked.size > 0 && inHead(dock, (
          <ActionBar docked={!!dock} title={`${picked.size} selected`} state={null} onClose={clearPicks} onAction={runCommand} actions={[
            { id: "pick:open", label: "Open cards" },
            { id: "pick:close", label: "Close cards" },
            { id: "pick:frame", label: "Show them" },
            ...(working.some(id => picked.has(id)) ? [{ id: "pick:stop", label: `Stop ${working.filter(id => picked.has(id)).length}`, tone: "danger" as const }] : []),
          ]} />
        ))}
        {palette === null && !picked.size && selId && selS && selRow && inHead(dock, (() => { const cardAsks = !panelId && isOpen(selRow.id, selRow.state) && (!!selPerm || !!simpleAsk); return (
          <ActionBar docked={!!dock} title={selS.title || "Session"} state={selRow.state} sub={projectOf(selS)} onClose={clearSel}
            // dived, the header already says who it is and the way back: the composer is only who it writes to
            lead={<AgentLead tool={selS.tool} state={selRow.state} />} details={panelId ? undefined : <AgentFacts session={selS} cs={chat[selS.id]} />} hints={dock && kbd ? prompts : undefined}
            // the open card on the map already asks, with its own buttons: the composer does not ask twice (A, D and 1–9 still answer)
            ask={cardAsks ? undefined : selPerm ? `${selPerm.tool_name}${selPerm.command ? `: ${selPerm.command}` : ""}` : simpleAsk ? simpleAsk.questions[0]!.question : undefined}
            onMore={panelId ? undefined : openBarMenu} onAction={runCommand}
            actions={[
              ...(cardAsks ? [] : selPerm ? [
                { id: "deny", label: "Deny", key: "D" },
                { id: "allow", label: "Allow", key: "A", tone: "tint" as const },
                { id: "always", label: "Always allow", tone: "primary" as const },
              ] : simpleAsk ? [
                ...askOptions.slice(0, 9).map((o, i) => ({ id: `opt:${o}`, label: o, key: String(i + 1), tone: pickLabel === o ? "tint" as const : undefined })),
                ...(pickLabel ? [{ id: "send", label: "Send", key: "↵", tone: "primary" as const }] : []),
              ] : selRow.state === "needs" && !isOpen(selRow.id, selRow.state) ? [{ id: "answer", label: "Answer", key: "Space", tone: "primary" as const }] : []),
              // docked, the composer below is the reply box
              ...(dock ? [] : [{ id: "reply", label: "Reply", key: "R" }]),
              ...(panelId ? [] : [{ id: "chat", label: "Dive in", key: "↵" }]),
              ...(selRow.state === "working" ? [{ id: "stop", label: "Stop", tone: "danger" as const }] : []),
            ]} />
        ); })())}
        {activity && <ActivityPanel items={feed} now={now} titleOf={id => byId.get(id)?.title || "Session"} onPick={goSession} onClose={toggleActivity} />}
        {help && (
          <div className="fr-help" role="dialog" aria-label="Keyboard shortcuts" onPointerDown={e => e.stopPropagation()}>
            <div className="fr-help-h"><Keyboard size={13} />Shortcuts<button type="button" aria-label="Close" onClick={() => setHelp(false)}><X size={12} /></button></div>
            {[["⌘K", "Find a session or run any command"], ...commands.filter(c => c.key && c.group !== "selection").map(c => [c.key!, c.label]), ["← ↑ → ↓  j k", "Move; left and right cross over the hub"], ["↵", "Dive into the selected agent (Esc comes back)"], ["R", "Talk to it from here"], ["⇧O", "Go to its own page"], ["A  D", "Allow or deny its request"], ["1–9", "Pick an answer, or jump to a numbered card"], ["Space", "Open or close the card"], ["Esc", "Back out"]].map(([k, v]) => <div key={k} className="fr-help-row"><kbd>{k}</kbd><span>{v}</span></div>)}
            <div className="fr-help-foot">Double-click Fleetify to close every card · double-click a project to open or close its cards · shift-click to pick several · right-click a card for more</div>
          </div>
        )}
        {toast && !head?.mid && <div className="fr-toast" role="status">{toast}</div>}
        {kbd && palette === null && !dock && (
          <div className="fr-prompts" aria-hidden style={{ bottom: COMPOSER + 12 }}>
            {prompts.map(([k, v]) => <span key={k + v}><Kbd k={k} />{v}</span>)}
          </div>
        )}
        {kbd && palette === null && dock && !picked.size && !!sel && !fleetSel && !(selId && selS && selRow) && inHead(dock, (
          <div className="fr-bar is-docked is-hints"><KeyLine items={prompts} /></div>
        ))}
        {!panelId && !head?.mid && inHead(head?.right, <div className={`fr-zoom${head?.right ? " in-head" : ""}${field.w < 820 ? " is-narrow" : ""}`} role="toolbar" aria-label="Zoom">
          {/* following, paused while the user steers (then a click re-centres), or turned off */}
          <div className="fr-cam" role="group" aria-label="Camera">
            {CAM_MODES.map(m => {
              const on = camMode === m.id;
              // the camera is the user's until they hand it back: the mode they chose says "Re-center" meanwhile
              const paused = on && m.id !== "still" && camBase === "user";
              const Icon = m.id === "follow" ? Crosshair : m.id === "fleet" ? Scan : Hand;
              return (
                <button key={m.id} type="button" className={`fr-cam-b${on ? " on" : ""}${paused ? " is-paused" : ""}`} aria-pressed={on}
                  title={paused ? `You are steering it. Click to hand the camera back. — ${m.hint}` : m.hint}
                  onClick={() => { setCamMode(m.id); if (m.id !== "still") recenter(); }}>
                  <Icon size={12} />{on && <em>{paused ? "Re-center" : m.label}</em>}
                </button>
              );
            })}
          </div>
          {waiting.length > 0 && <button type="button" className="fr-zoom-wait" title="Go to the next one waiting on you (N)" onClick={nextWaiting}><i />{waiting.length} waiting</button>}
          <button type="button" aria-label="Zoom out" title="Zoom out (−)" onClick={() => zoomBy(1 / ZOOM.step)}><Minus size={13} /></button>
          <button type="button" className="fr-zoom-pct" title="Full size (1)" onClick={() => zoomBy(1 / cam.current.s)}>{Math.round(zoom * 100)}%</button>
          <button type="button" aria-label="Zoom in" title="Zoom in (+)" onClick={() => zoomBy(ZOOM.step)}><Plus size={13} /></button>
          <i />
          <button type="button" aria-label="Fit everything" title="Fit everything (0)" onClick={() => fit()}><Maximize2 size={12} /></button>
          <button type="button" aria-label={anyOpen ? "Close every card" : "Open what needs you"} title={anyOpen ? "Close every card (C)" : "Open what needs you (C)"} onClick={toggleAll}>{anyOpen ? <ChevronsDownUp size={13} /> : <ChevronsUpDown size={13} />}</button>
          <i />
          <button type="button" aria-label="Activity" title="Activity (L)" className={`fr-zoom-act${activity ? " is-on" : ""}`} onClick={toggleActivity}><ActivityIcon size={13} />{unread > 0 && <em>{unread > 9 ? "9+" : unread}</em>}</button>
          <button type="button" aria-label="Keyboard shortcuts" title="Shortcuts (?)" onClick={toggleHelp}><Keyboard size={13} /></button>
        </div>)}
      </div>
    </FaceCtx.Provider></NowCtx.Provider>
  );
}

/** A card rings once in a colour: on a change of state, or when the hub jumps to it. */
function ring(node: HTMLElement | undefined, color: string) {
  const card = node?.firstElementChild as HTMLElement | null;
  card?.animate([
    { boxShadow: `0 0 0 0 ${color}`, offset: 0 },
    { boxShadow: `0 0 0 3px ${color}`, offset: 0.18 },
    { boxShadow: "0 0 0 16px transparent", offset: 1 },
  ], { duration: 1100, easing: "cubic-bezier(.2,.7,.2,1)" });
}
