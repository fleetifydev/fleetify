/** Fleet's island: the one live object at the top of the map, the way a phone's island holds what is going on.
 *  At rest it breathes and counts the agents; while they work it says what they are doing, one after another;
 *  when one needs the user it opens to ask, with the answer at hand; a finish or a failure passes through it as a
 *  short note. Hovered or clicked it opens into everything the map's toolbar had: search, the filters, the camera,
 *  the latest activity and the keys. The camera's state and the count of agents waiting split off it as two small
 *  bubbles when there is something to say about them.
 *
 *  It grows and shrinks from its middle on a spring: its frame takes the measured size of what is inside, so only
 *  the island is laid out again, never the page. */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Activity as ActivityIcon, Check, Crosshair, Hand, Plus, Search, Square, TriangleAlert } from "lucide-react";
import { useIslandStyle } from "./fleet-look";
import type { Section } from "./fleet-island-panel";
import { LogoMark } from "@/components/brand/logo-mark";
import type { Session } from "@/types/session";
import { contextLevel, providerName, resetsIn, useUsageStore, windowLabel, type FleetUse, type LiveState, type WindowStatus } from "@/stores/usage-store";
import { ControlPanel, type AgentAction } from "./fleet-island-panel";
import type { Activity, Command, Findable } from "./fleet-commands";
import type { NodeState } from "./roots-layout";
import { ago, type Filter } from "./fleet-tools";

export interface IslandAgent {
  id: string; title: string; state: NodeState;
  /** what it is doing, or its last word */
  sub?: string;
  /** when it last did something */
  at?: number;
  /** it asks for a permission (Allow / Deny answer it here) */
  perm?: boolean;
  project?: string;
}
/** what the island's detail shows about the agent picked in its list */
export interface IslandDetail {
  project: string; branch?: string | null; model?: string; cost?: string;
  /** what it was asked to do */
  task?: string;
  /** where it is: a permission it wants, a question, the step under way, a failure, or its last word */
  now: { kind: "perm" | "ask" | "step" | "failed" | "reply" | "idle"; text: string; options?: string[] };
  steps: number; failed: number; files: number;
  plan?: { done: number; total: number; current?: string };
  since?: number;
}
/** what one agent at work is doing now */
export interface IslandLive { id: string; title: string; text: string; since?: number; plan?: { done: number; total: number } }
/** the oldest thing waiting on the user */
export interface IslandNeed { id: string; title: string; kind: "perm" | "ask"; text: string }
export interface IslandCamera {
  mode: "follow" | "user" | "still";
  onMode: () => void;
  zoom: number;
  onZoomIn: () => void; onZoomOut: () => void; onFullSize: () => void; onFit: () => void;
  anyOpen: boolean; onToggleAll: () => void;
}

/** ⌘K: the island is the search. `query` is null while it is not searching. */
export interface IslandSearch {
  query: string | null;
  setQuery: (q: string) => void;
  close: () => void;
  commands: Command[];
  sessions: Findable[];
  onRun: (id: string) => void;
  /** go to a session; with `chat`, open its full chat */
  onSession: (id: string, chat: boolean) => void;
}

interface Props {
  search: IslandSearch;
  /** what each agent is going through right now (retries, compacting, model switch, thinking) */
  liveNow: Record<string, LiveState>;
  /** the fleet's use: subscription accounts with their windows, money paid per use, estimates */
  use: FleetUse;
  sessionOf: (id: string) => Session | undefined;
  actionsOf: (id: string) => AgentAction[];
  onStopMany: (ids: string[]) => void;
  onArchive: (ids: string[]) => void;
  onFitProject: (project: string) => void;
  onNewSession: (projectPath?: string) => void;
  onMessageAll: () => void;
  detailOf: (id: string) => IslandDetail;
  onAlways: (id: string) => void;
  /** answer a one-question ask with one of its options */
  onAnswer: (id: string, label: string) => void;
  /** write to it (the composer, aimed at it) */
  onReply: (id: string) => void;
  agents: IslandAgent[];
  counts: Record<NodeState, number>;
  live: IslandLive[];
  need: IslandNeed | null;
  waiting: number;
  /** a note the map has to pass on (an answer sent, the next one up): shown for a moment */
  note: string | null;
  filter: Filter;
  camera: IslandCamera;
  feed: Activity[];
  unread: number;
  now: number;
  titleOf: (id: string) => string;
  onFilter: (f: Filter) => void;
  onSearch: () => void;
  onAllow: (id: string) => void;
  onDeny: (id: string) => void;
  onGo: (id: string) => void;
  /** dive into its page */
  onDive: (id: string) => void;
  onStop: (id: string) => void;
  onNextWaiting: () => void;
  onActivity: () => void;
  onHelp: () => void;
}

type Mode = "rest" | "event" | "open";
interface Event { key: number; tone: "done" | "failed" | "info"; text: string; id?: string }

const EVENT_MS = 3600, CLOSE_DELAY = 260;
interface Fact {
  key: string; kind: "window" | "retry" | "context" | "wait" | "done" | "run" | "delta";
  value: string; label: string; warn: boolean; pct?: number; tone?: NodeState;
  act?: () => void; hint?: string;
}
const GAUGE_R = 6.5, GAUGE_C = 2 * Math.PI * GAUGE_R;
/** A value whose characters roll in place when they change (48% → 49%), the way iOS moves a number: only the
 *  characters that changed move, the rest hold still. */
function Rolling({ text }: { text: string }) {
  // a character rolls only when it is new in its place since the value last changed: not on the first draw, not where it held
  const [cur, setCur] = useState(text);
  const [prev, setPrev] = useState<string | null>(null);
  if (text !== cur) { setPrev(cur); setCur(text); }
  const before = prev === null ? null : new Set([...prev].map((ch, i) => `${i}:${ch}`));
  return <>{[...text].map((ch, i) => { const k = `${i}:${ch}`; return <span key={k} className={before && !before.has(k) && /\d/.test(ch) ? "fx-roll" : undefined}>{ch === " " ? "\u00a0" : ch}</span>; })}</>;
}

/** A fact's small mark, all of one family: the same circle, the same weight. A share fills it (a plan window, a
 *  context); a time is a small clock (a wait, a run); a retry is an arc turning on it; work finished is a tick in it;
 *  a change across the fleet is a dot that pings once. */
function FactVisual({ f }: { f: Fact }) {
  if (f.kind === "delta") return <i className={`fx-dot t-${f.tone}`} />;
  const share = f.kind === "window" || f.kind === "context";
  return (
    <svg className={`fx-mark k-${f.kind} t-${f.tone ?? "ok"}`} width="18" height="18" viewBox="-9 -9 18 18" aria-hidden>
      <circle r={GAUGE_R} className="track" />
      {share && <circle r={GAUGE_R} className="fill" transform="rotate(-90)" strokeDasharray={`${((f.pct ?? 0) / 100) * GAUGE_C} ${GAUGE_C}`} />}
      {(f.kind === "wait" || f.kind === "run") && <path className="hand" d={f.kind === "wait" ? "M0 0 V-3.8 M0 0 L2.6 1.6" : "M0 0 V-4 M0 0 L-2.4 -1.8"} />}
      {f.kind === "retry" && <circle r={GAUGE_R} className="arc" strokeDasharray={`${GAUGE_C * 0.3} ${GAUGE_C}`} />}
      {f.kind === "done" && <path className="tick" d="M-2.8 0.2 L-0.8 2.2 L3 -2" />}
    </svg>
  );
}
const RING_R = 14, RING_C = 2 * Math.PI * RING_R, PLAN_R = 8, PLAN_C = 2 * Math.PI * PLAN_R;

export function FleetIsland(p: Props) {
  const islandStyle = useIslandStyle(st => st.style);
  // ── passing notes, about the fleet as a whole: what the map says (an answer sent, a look chosen) and a plan
  // window nearing its limit. One agent's news is not the island's: its card, the map and the waiting count say it
  const [event, setEvent] = useState<Event | null>(null);
  const seq = useRef(0);
  const queue = useRef<Event[]>([]);
  const push = (e: Omit<Event, "key">) => { queue.current.push({ ...e, key: ++seq.current }); setEvent(cur => cur ?? queue.current.shift() ?? null); };
  useEffect(() => {
    if (!event) return;
    const t = window.setTimeout(() => setEvent(queue.current.shift() ?? null), EVENT_MS);
    return () => window.clearTimeout(t);
  }, [event]);
  useEffect(() => { if (p.note) push({ tone: "info", text: p.note }); }, [p.note]);
  const windowSeen = useRef<Map<string, WindowStatus> | null>(null);
  useEffect(() => {
    // what the windows were when Fleet opened is not news: the first look only takes them in
    const first = windowSeen.current === null;
    const seen = windowSeen.current ?? (windowSeen.current = new Map());
    for (const pl of p.use.plans) for (const w of pl.windows) {
      const k = `${pl.key}:${w.id}`, was = seen.get(k);
      seen.set(k, w.status);
      if (first || w.status === "ok" || was === w.status) continue;
      const pct = w.used == null ? "" : ` at ${Math.round(w.used * 100)}%`;
      push({ tone: w.status === "limited" ? "failed" : "info", text: `${providerName(pl.provider)} ${windowLabel(w).toLowerCase()} limit${w.status === "limited" ? " reached" : pct}${w.resetsAt ? ` · resets ${resetsIn(w.resetsAt)}` : ""}` });
    }
  }, [p.use]);

  // ── open: on hover (after a beat, so passing over it does nothing), held open by a click; Esc or leaving closes it
  const [hoverOpen, setOpen] = useState(false);
  /** the section the control center opens on, when something in the line asked for one */
  const [section0, setSection0] = useState<Section | undefined>(undefined);
  /** the stop-everything quick action asks once: the first press arms it, the second stops */
  const [armStop, setArmStop] = useState(false);
  const [heldByClick, setHeld] = useState(false);
  // searching (⌘K, or a click in its field) opens it and holds it open until it is closed
  const searching = p.search.query !== null;
  const open = hoverOpen || searching, held = heldByClick || searching;
  const closeAll = () => { setOpen(false); setHeld(false); setSection0(undefined); if (searching) p.search.close(); };
  const timer = useRef(0);
  const armed = useRef(false);
  // after a press inside the closed island (Re-center), it stays shut until the pointer has left it
  const quiet = useRef(false);
  const enter = () => { if (quiet.current) return; armed.current = true; window.clearTimeout(timer.current); timer.current = window.setTimeout(() => setOpen(true), 140); };
  const leave = () => { quiet.current = false; armed.current = false; window.clearTimeout(timer.current); if (!held) timer.current = window.setTimeout(() => setOpen(false), CLOSE_DELAY); };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const closeAllRef = useRef(closeAll);
  useLayoutEffect(() => { closeAllRef.current = closeAll; });
  useEffect(() => {
    if (!open) return;
    // Esc closes it; inside its field the field steps back first (out of the actions, then the query, then shut)
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !(e.target as HTMLElement | null)?.closest?.(".fr-isl-field")) { e.stopPropagation(); e.preventDefault(); closeAllRef.current(); } };
    const away = (e: PointerEvent) => { if (!(e.target as HTMLElement | null)?.closest(".fr-is-wrap")) closeAllRef.current(); };
    window.addEventListener("keydown", key, true);
    window.addEventListener("pointerdown", away, true);
    return () => { window.removeEventListener("keydown", key, true); window.removeEventListener("pointerdown", away, true); };
  }, [open]);

  // ── what the fleet should know now, in turn: the plan's windows and when they reset, agents retrying, agents near
  // their context limit, the oldest wait, what finished lately, the longest run. What needs care comes first and
  // is drawn a shade brighter; the slot moves on every few seconds.
  const contexts = useUsageStore(st => st.context);
  // ── the right-hand gauge: what the fleet should know now, read at a glance. Each fact is a small visual, a value
  // and a caption ("61%" over "Weekly · resets Thu"), and each leads somewhere on a press. What needs care stays up
  // longer. Nothing here repeats the left side (the counts): only what it does not say.
  const openAt = (sec: Section) => { setSection0(sec); setOpen(true); setHeld(true); };
  const facts: Fact[] = [];
  {
    const now = p.now, warn: Fact[] = [], info: Fact[] = [];
    for (const pl of p.use.plans) for (const w of pl.windows) {
      if (w.used == null || w.id === "overage") continue;
      const pct = Math.round(w.used * 100), hot = w.status !== "ok";
      (hot ? warn : info).push({ key: `w:${pl.key}:${w.id}`, kind: "window", pct, tone: w.status === "limited" ? "failed" : hot ? "needs" : undefined,
        value: w.status === "limited" ? "Limit" : `${pct}%`, label: `${windowLabel(w)}${hot ? " · see what uses it" : w.resetsAt ? ` · resets ${resetsIn(w.resetsAt, now)}` : ""}`,
        warn: hot, act: () => openAt("providers"), hint: "Show the limits and what uses them" });
    }
    const retrying = p.live.filter(l => p.liveNow[l.id] && p.liveNow[l.id]!.tone !== "info");
    if (retrying.length) {
      // the value stays short (the attempt), the name goes under it
      const one = retrying[0]!, said = p.liveNow[one.id]!.text, att = /(\d+\/\d+)/.exec(said)?.[1];
      warn.push({ key: "retry", kind: "retry", value: retrying.length === 1 ? (att ? `Retry ${att}` : "Retrying") : `${retrying.length} retrying`,
        label: retrying.length === 1 ? one.title : "agents hit API trouble", warn: true, act: () => p.onGo(one.id), hint: `${said} · go to it` });
    }
    const full = p.agents.filter(a => a.state === "working" && (contextLevel(contexts[a.id])?.pct ?? 0) >= 80)
      .sort((a, b) => (contextLevel(contexts[b.id])?.pct ?? 0) - (contextLevel(contexts[a.id])?.pct ?? 0));
    if (full.length) warn.push({ key: "ctx", kind: "context", pct: contextLevel(contexts[full[0]!.id])?.pct ?? 0, tone: "needs", value: String(full.length),
      label: `near the context limit`, warn: true, act: () => p.onGo(full[0]!.id), hint: "Go to the fullest one" });
    const waiting = p.agents.filter(a => a.state === "needs" && a.at).sort((a, b) => a.at! - b.at!);
    if (waiting.length) {
      const old = waiting[0]!, long = now - old.at! > 10 * 60_000;
      (long ? warn : info).push({ key: "wait", kind: "wait", value: ago(now, old.at!), label: "oldest wait", warn: long, act: () => p.onGo(old.id), hint: `Go to ${old.title}` });
    }
    const finished = p.agents.filter(a => a.state === "done" && a.at && now - a.at < 3600_000).length;
    if (finished) info.push({ key: "done", kind: "done", value: String(finished), label: "finished · last hour", warn: false, act: p.onActivity, hint: "Show the activity" });
    const runs = p.live.filter(l => l.since).sort((a, b) => a.since! - b.since!);
    if (runs.length) info.push({ key: "run", kind: "run", value: ago(now, runs[0]!.since!), label: "longest run", warn: false, act: () => p.onGo(runs[0]!.id), hint: `Go to ${runs[0]!.title}` });
    facts.push(...warn, ...info);
  }
  // the turn: each fact stays as long as it deserves
  const [turn, setTurn] = useState(0);
  const rotating = facts.length ? facts[turn % facts.length]! : null;
  const dwell = rotating?.warn ? 12000 : 9000;
  useEffect(() => { const t = window.setTimeout(() => setTurn(x => x + 1), dwell); return () => window.clearTimeout(t); }, [turn, dwell]);
  // (no "+1 needs you" moments: the left side already shows what waits and what failed as it changes)
  const fact = rotating;
  // the one going out stays a beat, fading up and away while the next comes in from below
  const [outgoing, setOutgoing] = useState<Fact | null>(null);
  const lastFact = useRef<Fact | null>(null);
  useEffect(() => {
    const was = lastFact.current;
    lastFact.current = fact;
    if (!was || !fact || was.key === fact.key) return;
    setOutgoing(was);
    const t = window.setTimeout(() => setOutgoing(null), 460);
    return () => window.clearTimeout(t);
    // only a change of fact counts, not each tick that refreshes its numbers
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fact?.key]);

  // the island is the fleet's, not one agent's: closed, it always reads the whole fleet (or, for a moment, a note about it)
  const mode: Mode = open ? "open" : event ? "event" : "rest";

  // ── the frame follows what is inside, on a spring
  const inner = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  useLayoutEffect(() => {
    const el = inner.current;
    if (!el) return;
    const fit = () => { const w = Math.ceil(el.offsetWidth), h = Math.ceil(el.offsetHeight); setSize(s => (s && s.w === w && s.h === h ? s : { w, h })); };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const total = p.agents.length;
  let body: ReactNode;
  if (mode === "open") body = (
    <ControlPanel initialSection={section0} use={p.use} agents={p.agents} counts={p.counts} camera={p.camera} now={p.now} unread={p.unread}
      query={p.search.query} setQuery={p.search.setQuery} commands={p.search.commands} findable={p.search.sessions}
      sessionOf={p.sessionOf} detailOf={p.detailOf} actionsOf={p.actionsOf} close={closeAll} onRun={p.search.onRun}
      onGo={p.onGo} onDive={p.onDive} onAllow={p.onAllow} onAlways={p.onAlways} onDeny={p.onDeny} onAnswer={p.onAnswer} onReply={p.onReply}
      onStop={p.onStopMany} onArchive={p.onArchive} onFitProject={p.onFitProject} onNewSession={p.onNewSession} onMessageAll={p.onMessageAll}
      onActivity={p.onActivity} onHelp={p.onHelp} />
  );
  else if (mode === "event" && event) {
    body = (
      <div key={event.key} className={`fr-is-row fr-is-event t-${event.tone}`}>
        {event.tone === "done" ? <Check size={13} /> : event.tone === "failed" ? <TriangleAlert size={13} /> : <LogoMark size={13} ariaLabel="" />}
        <span className="fr-is-main">{event.id ? <button type="button" className="fr-is-who" onClick={() => p.onGo(event.id!)}>{event.text}</button> : <span>{event.text}</span>}</span>
      </div>
    );
  } else {
    const c = p.counts;
    const next = (e: { stopPropagation: () => void }) => { e.stopPropagation(); p.onNextWaiting(); };
    // a state in the line filters the map to it (again to clear): the running count, what needs you, what failed
    const filterTo = (f: NodeState) => (e: { stopPropagation: () => void }) => { e.stopPropagation(); p.onFilter(p.filter === f ? null : f); };
    const on = (f: NodeState) => (p.filter === f ? " is-on" : "");
    // what happened while you were away, on the mark's shoulder; a press shows it
    const unread = p.unread > 0 && (
      <button type="button" className="fr-is-unread" onClick={e => { e.stopPropagation(); p.onActivity(); }} title={`${p.unread} new since you last looked · show the activity`}>{p.unread > 9 ? "9+" : p.unread}</button>
    );
    // the right-hand slot: the passing fact (a press goes where it leads); with the pointer on it, quick actions
    const working = p.agents.filter(a => a.state === "working").map(a => a.id);
    const rightSlot = (factBody: ReactNode) => (
      <span className="fr-is-right" onMouseLeave={() => setArmStop(false)}>
        <span className="fr-is-right-fact">{factBody}</span>
        <span className="fr-is-quick">
          <button type="button" onClick={e => { e.stopPropagation(); p.onNewSession(); }} title="New agent" aria-label="New agent"><Plus size={14} /></button>
          {working.length > 0 && (
            <button type="button" className={armStop ? "is-armed" : ""} aria-label="Stop every running agent"
              title={armStop ? `Press again to stop ${working.length} running agent${working.length === 1 ? "" : "s"}` : `Stop every running agent (${working.length})`}
              onClick={e => { e.stopPropagation(); if (!armStop) { setArmStop(true); return; } setArmStop(false); p.onStopMany(working); }}>
              <Square size={11} fill="currentColor" />{armStop && <span>Stop {working.length}?</span>}
            </button>
          )}
          <button type="button" onClick={e => { e.stopPropagation(); p.onActivity(); }} title="Activity" aria-label="Activity"><ActivityIcon size={14} /></button>
          <button type="button" onClick={e => { e.stopPropagation(); p.onSearch(); }} title="Search and commands (⌘K)" aria-label="Search"><Search size={14} /></button>
        </span>
      </span>
    );
    const factButton = (children: ReactNode, cls: string) => {
      if (!fact) return null;
      const said = `${fact.value} ${fact.label}`;
      return fact.act
        ? <button type="button" key={fact.key} className={`${cls} is-act`} onClick={e => { e.stopPropagation(); fact.act!(); }} title={fact.hint ? `${said} · ${fact.hint}` : said}>{children}</button>
        : <span key={fact.key} className={cls} title={said}>{children}</span>;
    };
    const headline = !total ? "No agents yet" : c.working > 0 ? `${c.working} ${islandStyle === "live" ? `agent${c.working === 1 ? "" : "s"} ` : ""}running` : `${total} agent${total === 1 ? "" : "s"}`;
    const allTitle = `${total} agent${total === 1 ? "" : "s"} in the fleet · ${c.working} running, ${c.needs} need you, ${c.failed} failed, ${c.done} done`;
    const gaugeOf = (f: Fact) => (
      <span className="fr-is-gauge"><span className="fx-txt"><b><Rolling text={f.value} /></b><span>{f.label}</span></span><FactVisual f={f} /></span>
    );
    const gauge = fact && gaugeOf(fact);
    if (islandStyle === "rings") {
      // C · Rings: the whole fleet as one ring (running, waiting on you, failed, the rest), the count and what waits
      // under it; on the right, what the fleet should know now, over its detail
      const seg = (n: number) => (total ? (n / total) * RING_C : 0);
      const runL = seg(c.working), needL = seg(c.needs), failL = seg(c.failed);
      body = (
        <div className="fr-is-row is-tall">
          {/* one mark: Fleetify's, inside the ring of its fleet */}
          <span className={`fr-is-ringed${c.working > 0 ? " is-working" : ""}`} title={allTitle}>
            <svg className="fr-is-ring" width="32" height="32" viewBox="-16 -16 32 32" aria-hidden>
              <g transform="rotate(-90)">
                <circle r={RING_R} className="track" />
                {runL > 0 && <circle r={RING_R} className="run" strokeDasharray={`${runL} ${RING_C}`} />}
                {needL > 0 && <circle r={RING_R} className="need" strokeDasharray={`${needL} ${RING_C}`} strokeDashoffset={-runL} />}
                {failL > 0 && <circle r={RING_R} className="fail" strokeDasharray={`${failL} ${RING_C}`} strokeDashoffset={-(runL + needL)} />}
              </g>
              {/* Fleetify's bars, drawn here so they sit true in the ring: centred on the widest bar, a touch to the
                  right for the eye (the shape is heavy on its left), at full strength */}
              <g className="fr-is-ringed-mark" transform="translate(.7 0)">
                <rect x={-5.3} y={-4.5} width={10.6} height={2.2} rx={1.1} />
                <rect x={-5.3} y={-1.1} width={7.4} height={2.2} rx={1.1} opacity={0.85} />
                <rect x={-5.3} y={2.3} width={4.7} height={2.2} rx={1.1} opacity={0.7} />
              </g>
            </svg>
            {unread}
          </span>
          <span className="fr-is-two" title={allTitle}>
            {c.working > 0 ? <button type="button" className={`fr-is-head${on("working")}`} onClick={filterTo("working")} title={p.filter === "working" ? "Show every agent" : "Show only the running ones"}>{headline}</button> : <b>{headline}</b>}
            <span className="fr-is-sub">
              {c.needs > 0 && <button type="button" className={`fr-is-lk t-needs${on("needs")}`} onClick={filterTo("needs")} title={p.filter === "needs" ? "Show every agent" : "Show only the ones that need you"}>{c.needs} need{c.needs === 1 ? "s" : ""} you</button>}
              {c.needs > 0 && c.failed > 0 && <span className="fr-is-sep">·</span>}
              {c.failed > 0 && <button type="button" className={`fr-is-lk t-failed${on("failed")}`} onClick={filterTo("failed")} title={p.filter === "failed" ? "Show every agent" : "Show only the failed ones"}>{c.failed} failed</button>}
              {!c.needs && !c.failed && <span>{total ? (c.working ? `${total} in the fleet` : c.done === total ? "All done" : "All quiet") : "Start one from the composer"}</span>}
            </span>
          </span>
          {rightSlot(<>
            {outgoing && <span key={`out:${outgoing.key}`} className={`fr-is-fx fr-is-out${outgoing.warn ? " is-warn" : ""}`} aria-hidden>{gaugeOf(outgoing)}</span>}
            {factButton(gauge, `fr-is-fx fr-is-fact${fact?.warn ? " is-warn" : ""}`)}
          </>)}
        </div>
      );
    } else {
      // A · Live activity: an app tile, a strong headline over the passing fact, filled status badges, and the plan's
      // tightest window as a ring on the right
      const tight = p.use.plans.flatMap(pl => pl.windows.filter(w => w.used != null && w.id !== "overage")).sort((a, b) => (b.used ?? 0) - (a.used ?? 0))[0];
      const pct = tight ? Math.round((tight.used ?? 0) * 100) : null;
      body = (
        <div className="fr-is-row is-tall">
          <span className={`fr-is-tile${c.working > 0 ? " is-working" : ""}`}><LogoMark size={14} ariaLabel="Fleetify" />{unread}</span>
          <span className="fr-is-two" title={allTitle}>
            <b>{headline}</b>
            {fact ? <span key={fact.key} className={`fr-is-sub fr-is-fact${fact.warn ? " is-warn" : ""}`}>{fact.value} {fact.label}</span> : <span className="fr-is-sub">{total ? `${total} in the fleet` : "Start one from the composer"}</span>}
          </span>
          <span className="fr-is-badges">
            {c.needs > 0 && <button type="button" className="fr-is-badge2 t-needs" onClick={next} title={`${c.needs} need${c.needs === 1 ? "s" : ""} you · go to the next (N)`}><i><Hand size={10} strokeWidth={2.4} /></i>{c.needs}</button>}
            {c.failed > 0 && <button type="button" className="fr-is-badge2 t-failed" onClick={next} title={`${c.failed} failed · go to the next (N)`}><i>!</i>{c.failed}</button>}
          </span>
          {rightSlot(null)}
          {tight && pct !== null && (
            <span className={`fr-is-plan2 s-${tight.status}`} title={`${windowLabel(tight)} ${pct}%${tight.resetsAt ? ` · resets ${resetsIn(tight.resetsAt, p.now)}` : ""}`}>
              <svg width="22" height="22" viewBox="-11 -11 22 22" aria-hidden><g transform="rotate(-90)"><circle r={PLAN_R} className="track" /><circle r={PLAN_R} className="fill" strokeDasharray={`${(pct / 100) * PLAN_C} ${PLAN_C}`} /></g></svg>
              <span className="fr-is-two"><b>{pct}%</b><span className="fr-is-sub">{windowLabel(tight)}</span></span>
            </span>
          )}
        </div>
      );
    }
  }

  // lined up with the chat input below: on its middle, and open as wide as it is
  const wrap = useRef<HTMLDivElement>(null);
  const [align, setAlign] = useState<{ dx: number; w: number } | null>(null);
  useLayoutEffect(() => {
    const el = wrap.current, slot = el?.parentElement, comp = document.querySelector<HTMLElement>("[data-fleet-composer]");
    if (!el || !slot || !comp) return;
    const fit = () => {
      // the input's box itself (the one with its surface), else the composer less its padding
      const box = comp.querySelector<HTMLElement>('[style*="chat-input-bg"]');
      const c = (box ?? comp).getBoundingClientRect(), s = slot.getBoundingClientRect();
      if (!c.width) return;
      const pad = box ? 0 : parseFloat(getComputedStyle(comp).paddingLeft) || 0;
      const dx = Math.round(c.left + c.width / 2 - (s.left + s.width / 2)), w = Math.round(c.width - pad * 2);
      setAlign(a => (a && a.dx === dx && a.w === w ? a : { dx, w }));
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(comp); ro.observe(document.body);
    return () => ro.disconnect();
  }, []);

  const steering = p.camera.mode === "user";
  // steering, the way back to the camera following sits inside the island, at the end of its line
  const recenter = steering && (mode === "rest" || mode === "event");
  return (
    <div ref={wrap} className="fr-is-wrap no-drag" onPointerDown={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}
      style={align ? { transform: `translateX(${align.dx}px)`, ["--fr-is-open-w" as string]: `${Math.max(420, align.w)}px` } : undefined}>
      <div className={`fr-is m-${mode}`} style={mode !== "open" ? { width: "var(--fr-is-w)", height: "var(--fr-is-h)" } : size ? { width: size.w, height: size.h } : undefined}
        onPointerEnter={enter} onPointerLeave={leave}
        // over the Re-center button the island stays shut, so the button can be pressed; off it, hovering opens it again
        onPointerMove={e => { const onBtn = !!(e.target as HTMLElement).closest(".fr-is-recenter, .fr-is-right, .fr-is-unread, .fr-is-lk, .fr-is-head"); if (onBtn) window.clearTimeout(timer.current); else if (!hoverOpen && !armed.current) enter(); armed.current = !onBtn; }}
        onClick={e => { if (mode === "open" || (e.target as HTMLElement).closest("button")) return; setOpen(true); setHeld(true); }}
        role="status" aria-live="polite">
        <div ref={inner} className="fr-is-in">
          {recenter ? <div className="fr-is-line">{body}<button type="button" className="fr-is-recenter" onClick={() => { quiet.current = true; window.clearTimeout(timer.current); p.camera.onMode(); }} title="Re-center: you are steering the camera; let it follow again" aria-label="Re-center"><Crosshair size={13} /></button></div> : body}
        </div>
      </div>
    </div>
  );
}

