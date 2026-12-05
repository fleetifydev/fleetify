/** The cockpit: diving into an agent from the map. The camera plunges into its card and the
 *  agent's page comes forward; Esc pulls back out. The page is the conversation, under one line
 *  that sums up the run; who the agent is and its controls go in the app's own header, and
 *  everything else about it is in the app's right panel, where a step clicked in the
 *  conversation opens in full. */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import type { Session } from "@/types/session";
import { UseText } from "@/components/usage/use-text";
import { ContextMeter } from "@/components/usage/context-meter";
import { LiveText } from "@/components/usage/live-text";
import { AgentControls } from "./card-controls";
import { filesTouched, hasPending, logOf, planOf, ringOf } from "./fleet-cards";
import { AgentStatusIcon } from "@/components/layout/sidebar";
import { AgentFacts, AgentLead } from "./fleet-tools";
import { nodeState, type NodeState } from "./roots-layout";
import { LogoMark } from "@/components/brand/logo-mark";

const EASE = "cubic-bezier(.2,.8,.2,1)";

/** The dive, as a camera move: the map zooms toward a node until it fills the view, and the cockpit
 *  arrives out of it; on the way out the camera pulls back and the node settles into its place.
 *  The zoom's origin is the node's middle, its scale what makes the node fill the view. */
function diveInto(nodeId: string, map: HTMLElement): { origin: string; scale: number } | null {
  const el = document.querySelector<HTMLElement>(`.fr-node[data-id="${nodeId}"]`);
  if (!el) return null;
  const r = el.getBoundingClientRect(), m = map.getBoundingClientRect();
  if (!r.width || !r.height || !m.width) return null;
  const head = Math.min(r.height, 180);
  // kept modest: the map is a big layer, and WebKit paints a scaled layer at its largest scale, so a deep zoom costs a long first frame
  const scale = Math.max(1.4, Math.min(2.4, Math.min(m.width / r.width, m.height / head)));
  return { origin: `${r.left - m.left + r.width / 2}px ${r.top - m.top + head / 2}px`, scale };
}
const mapEl = () => document.querySelector<HTMLElement>(".fr-map");
/** the camera accelerating in, and easing out as it pulls back */
const DIVE_IN = "cubic-bezier(.55,0,.85,.25)", DIVE_OUT = "cubic-bezier(.15,.75,.25,1)";
const prefersReduced = () => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

/** Everything a dive needs, shared by an agent's cockpit and Fleet's own conversation: the camera move
 *  in and out of `nodeId`, the room left for Fleet's composer, and the keys (Esc out of a field, then out
 *  of the dive; [ and ] for `onStep`). `ready` turns true once the dive in has played: the heavy things
 *  (the conversation, the right panel) wait for it, so nothing is built or laid out while the camera moves.
 *  `beforeClose` runs as the way out starts, before the camera pulls back. */
function useDive(nodeId: string, onClose: () => void, onStep?: (dir: 1 | -1) => void, roomForComposer = true, beforeClose?: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const closing = useRef(false);
  const reduce = prefersReduced();
  const [ready, setReady] = useState(reduce);
  const readyRef = useRef(ready);
  useLayoutEffect(() => { readyRef.current = ready; });
  const node = useRef(nodeId);
  useLayoutEffect(() => { node.current = nodeId; });

  // Fleet's composer stays where it is, on top: the dive runs the full height behind it and its pages leave that much room
  useLayoutEffect(() => {
    const el = ref.current, comp = document.querySelector<HTMLElement>("[data-fleet-composer]"), parent = el?.offsetParent as HTMLElement | null;
    // an agent's page has its own composer: Fleet's steps aside, and leaves no room to keep
    if (el && !roomForComposer) { el.style.setProperty("--ck-pad", "0px"); return; }
    if (!el || !comp || !parent) return;
    const fit = () => { const pr = parent.getBoundingClientRect(), cr = comp.getBoundingClientRect(); el.style.setProperty("--ck-pad", `${Math.max(0, pr.bottom - cr.top)}px`); };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(comp); ro.observe(parent);
    return () => ro.disconnect();
  }, [roomForComposer]);

  // in: the camera plunges toward the node; as it fills the view the map gives way and the dive comes forward
  const mapMove = useRef<Animation | null>(null);
  useLayoutEffect(() => {
    const el = ref.current, map = mapEl();
    if (!el || reduce) return;
    const d = map ? diveInto(node.current, map) : null;
    if (map && d) {
      map.style.transformOrigin = d.origin;
      mapMove.current = map.animate([
        { transform: "scale(1)", opacity: 1, offset: 0 },
        { transform: `scale(${1 + (d.scale - 1) * 0.45})`, opacity: 1, offset: 0.5 },
        { transform: `scale(${d.scale})`, opacity: 0, offset: 1 },
      ], { duration: 480, easing: DIVE_IN, fill: "forwards" });
    }
    const arrive = el.animate([{ opacity: 0, transform: "scale(.94)" }, { opacity: 1, transform: "none" }], { duration: 340, delay: d ? 260 : 0, easing: EASE, fill: "backwards" });
    // the conversation is built once the dive has landed, on the frame after, so the landing frame itself is painted first.
    // Not as a transition: the app's stores update all the time (other agents streaming), and each update restarts a
    // transition, so a long conversation could keep restarting and never appear
    arrive.onfinish = () => { if (!closing.current) requestAnimationFrame(() => { if (!closing.current) setReady(true); }); };
    // the page must never be left invisible or empty: if the dive has not landed when it should have (an animation the engine
    // held back, a lost finish event), it lands by hand, and says so in the log
    const overdue = window.setTimeout(() => {
      if (closing.current || readyRef.current) return;
      console.error("[fleet] the dive had not landed on time; showing the page", arrive.playState);
      try { if (arrive.playState !== "finished") arrive.finish(); } catch { arrive.cancel(); }
      setReady(true);
    }, (d ? 260 : 0) + 340 + 450);
    // leaving some other way (the view changes): the map is put back as it was
    return () => { window.clearTimeout(overdue); if (!closing.current) { mapMove.current?.cancel(); if (map) map.style.transformOrigin = ""; } };
  // only on the way in
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // another node while inside (Tab, a number): the content changes in place, with a quick fade
  const firstId = useRef(nodeId);
  useEffect(() => {
    if (nodeId === firstId.current || reduce) return;
    inner.current?.animate([{ opacity: 0.25 }, { opacity: 1 }], { duration: 220, easing: "ease-out" });
  }, [nodeId, reduce]);

  // out: the dive falls back and fades while the camera pulls out of the node, which lands where it was
  const close = () => {
    if (closing.current) return;
    closing.current = true;
    const el = ref.current, map = mapEl();
    beforeClose?.();
    map?.classList.remove("is-dived");
    if (!el || reduce) { mapMove.current?.cancel(); onClose(); return; }
    el.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: "scale(.92)" }], { duration: 240, easing: "cubic-bezier(.4,0,1,1)", fill: "forwards" });
    mapMove.current?.cancel();
    const d = map ? diveInto(node.current, map) : null;
    let back: Animation | null = null;
    if (map && d) {
      map.style.transformOrigin = d.origin;
      back = map.animate([
        { transform: `scale(${d.scale})`, opacity: 0, offset: 0 },
        { transform: `scale(${1 + (d.scale - 1) * 0.35})`, opacity: 1, offset: 0.45 },
        { transform: "scale(1)", opacity: 1, offset: 1 },
      ], { duration: 520, delay: 40, easing: DIVE_OUT, fill: "backwards" });
    }
    // the way out always ends, finish event or not: the page ignores Esc and its back button from the moment it starts
    // leaving, so a finish the engine held back (WebKit can) would leave the user shut inside it
    let left = false;
    const done = () => {
      if (left) return;
      left = true;
      window.clearTimeout(late);
      if (back && back.playState !== "finished") { try { back.finish(); } catch { back.cancel(); } }
      if (map) map.style.transformOrigin = "";
      onClose();
    };
    const late = window.setTimeout(() => { if (back) console.error("[fleet] the way out of a dive did not finish on time; leaving anyway", back.playState); done(); }, back ? 40 + 520 + 300 : 260);
    if (back) back.onfinish = done;
  };
  const closeRef = useRef(close);
  const stepRef = useRef(onStep);
  useLayoutEffect(() => { closeRef.current = close; stepRef.current = onStep; });

  // keys: Esc leaves a field first, then the dive (and never stops an agent); [ and ] step. Fleet's own keys work in here too
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (closing.current) return;
      const t = e.target as HTMLElement | null;
      const typing = !!t?.closest("input, textarea, select, [contenteditable='true']");
      if (e.key === "Escape") {
        // a dialog on top has the key; only one actually on screen, so one left hidden in the page cannot shut the user in
        if ([...document.querySelectorAll<HTMLElement>("[aria-modal='true']")].some(m => m.getClientRects().length > 0 && getComputedStyle(m).visibility !== "hidden")) return;
        e.preventDefault(); e.stopPropagation();
        if (typing) { (t as HTMLElement).blur(); return; }
        closeRef.current();
        return;
      }
      if (typing || e.metaKey || e.ctrlKey || e.altKey || !stepRef.current) return;
      if (e.key === "]" || e.key === "[") { e.preventDefault(); e.stopPropagation(); stepRef.current(e.key === "]" ? 1 : -1); }
    };
    const surface = () => closeRef.current();
    window.addEventListener("keydown", key, true);
    window.addEventListener("fleet:surface", surface);
    return () => { window.removeEventListener("keydown", key, true); window.removeEventListener("fleet:surface", surface); };
  }, []);

  // a page that landed but shows nothing is a bug: say what hides it, in the log, so it can be found
  useEffect(() => {
    if (!ready) return;
    const t = window.setTimeout(() => {
      const el = ref.current, chat = el?.querySelector<HTMLElement>(".fr-ck-chat > .fr-ck-status ~ *, .fr-ck-chat > :first-child");
      if (!el || closing.current) return;
      const hid: string[] = [];
      for (let n: HTMLElement | null = chat ?? el; n && n !== document.body; n = n.parentElement) {
        const cs = getComputedStyle(n);
        if (cs.opacity === "0" || cs.visibility === "hidden" || cs.display === "none") hid.push(`${n.className || n.tagName} op=${cs.opacity} vis=${cs.visibility} anim=${n.getAnimations().map(a => a.playState).join(",")}`);
      }
      const r = chat?.getBoundingClientRect();
      if (hid.length || !chat || !r?.height) console.error("[fleet] dived page shows nothing", JSON.stringify({ chat: !!chat, h: r && Math.round(r.height), hid }));
    }, 1500);
    return () => window.clearTimeout(t);
  }, [ready]);

  return { ref, inner, ready, close };
}

/** The run in one line above the conversation: its state and what it amounts to. A click opens the details. */
function StatusLine({ state, cs, session }: { state: NodeState; cs: ReturnType<typeof useChatStore.getState>["sessions"][string] | undefined; session: Session }) {
  const log = logOf(cs);
  const steps = log.filter(e => !/^todowrite$/i.test(e.name));
  const failed = steps.filter(e => e.status === "errored").length;
  const files = filesTouched(log);
  const todos = planOf(log);
  const word = state === "needs" ? "Needs you" : state === "failed" ? "Failed" : state === "working" ? "Working" : "Done";
  const bits = [
    steps.length ? `${steps.length} step${steps.length === 1 ? "" : "s"}` : "",
    failed ? `${failed} failed` : "",
    todos.length ? `plan ${todos.filter(x => x.status === "completed").length}/${todos.length}` : "",
    files.length ? `${files.length} file${files.length === 1 ? "" : "s"} changed` : "",
  ].filter(Boolean);
  const open = () => { const app = useAppStore.getState(); if (!app.rightPanelOpen) app.toggleRightPanel(); };
  return (
    <button type="button" className={`fr-ck-status t-${state}`} onClick={open} title="Its workspace (I)">
      <AgentStatusIcon status={ringOf(state)} size={11} /><b>{word}</b>
      <LiveText sessionId={session.id} />
      {bits.map((b, i) => <span key={i} className={b.endsWith("failed") ? "is-bad" : undefined}>{b}</span>)}
      <UseText session={session} />
      <ContextMeter sessionId={session.id} />
    </button>
  );
}

/** Opens the app's right panel (the agent's workspace) while dived when the user keeps it open there, and puts it back as it
 *  was on the way out. It opens once the dive has landed (`ready`), not while the camera moves: opening it narrows the page,
 *  and a layout of the page mid-flight is what makes a dive stutter. `restore` puts it back as the way out starts. */
function useDetailsPanel(sessionId: string, ready: boolean) {
  // the panel holds the same views a session's own chat shows; a session never opened that way starts with the ones open in the chat
  useEffect(() => {
    const app = useAppStore.getState();
    if (!(app.paneWorkspaceViews[sessionId]?.length)) for (const v of app.openWorkspaceViews.length ? app.openWorkspaceViews : (["files"] as const)) app.paneAddWorkspaceView(sessionId, v);
  }, [sessionId]);
  const before = useRef<boolean | null>(null);
  const restore = useRef(() => {});
  useEffect(() => {
    if (!ready) return;
    const app = useAppStore.getState();
    before.current = app.rightPanelOpen;
    let want = true;
    try { want = localStorage.getItem("fleet:details") !== "0"; } catch { /* default open */ }
    if (want && !app.rightPanelOpen) app.toggleRightPanel();
    // the user's own toggle while dived is remembered for the next dive
    const unsub = useAppStore.subscribe((s, p) => { if (s.rightPanelOpen !== p.rightPanelOpen) { try { localStorage.setItem("fleet:details", s.rightPanelOpen ? "1" : "0"); } catch { /* not remembered */ } } });
    let done = false;
    restore.current = () => {
      if (done) return;
      done = true; unsub();
      const now = useAppStore.getState();
      if (before.current !== null && now.rightPanelOpen !== before.current) now.toggleRightPanel();
    };
    return () => restore.current();
  }, [ready]);
  return () => restore.current();
}

export function FleetCockpit({ session, chat, onClose, head }: { session: Session; chat: ReactNode; onClose: () => void; head?: { left: HTMLElement | null; right: HTMLElement | null } }) {
  // I shows and hides the app's right panel, which shows this agent's details
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (e.metaKey || e.ctrlKey || e.altKey || t?.closest("input, textarea, select, [contenteditable='true']")) return;
      if (e.key === "i" || e.key === "I") { e.preventDefault(); e.stopPropagation(); useAppStore.getState().toggleRightPanel(); }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);
  const restorePanel = useRef(() => {});
  const { ref, inner, ready, close } = useDive(`s:${session.id}`, onClose, undefined, false, () => restorePanel.current());
  const restore = useDetailsPanel(session.id, ready);
  useLayoutEffect(() => { restorePanel.current = restore; });
  const cs = useChatStore(st => st.sessions[session.id]);
  const state: NodeState = nodeState(session.status, hasPending(cs), !!cs?.isStreaming);
  const live = state === "working" || !!(cs?.streamingText || cs?.streamingThinking);

  // who it is goes in the app's own header, once: the way back, its name, its facts; its controls on the right
  const who = (
    <span className="fr-ck-who">
      <button type="button" className="fr-ck-back" onClick={close} title="Back to the map (Esc)"><ArrowLeft size={14} /><span>Fleet</span></button>
      <i className="fr-ck-slash">/</i>
      <AgentLead tool={session.tool} state={state} />
      <span className="fr-ck-title" title={session.title}>{session.title || "Session"}</span>
      <AgentFacts session={session} cs={cs} />
    </span>
  );
  const controls = <AgentControls session={session} live={live} parts={["life"]} compact />;
  return (
    <div ref={ref} className="fr-cockpit" data-fleet-panel role="region" aria-label={`${session.title || "Session"}, in full`}>
      <div className="fr-ck-shell" aria-hidden />
      {head?.left ? createPortal(who, head.left) : null}
      {head?.right ? createPortal(controls, head.right) : null}
      <div ref={inner} className="fr-cockpit-in">
        {!head?.left && <header className="fr-ck-head">{who}<span className="fr-bar-gap" />{controls}</header>}
        <div className="fr-ck-body">
          <div className="fr-ck-main">
            <div className="fr-ck-chat">
              <StatusLine state={state} cs={cs} session={session} />
              {ready ? chat : null}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** Fleet's own conversation, dived into from the hub the same way as a card: the hub zooms up, the
 *  conversation comes forward; Fleet's composer below is the one that talks to it. */
export function FleetConversation({ chat, onClose, busy, head }: { chat: ReactNode; onClose: () => void; busy?: boolean; head?: { left: HTMLElement | null; right: HTMLElement | null } }) {
  const { ref, inner, ready, close } = useDive("fleet", onClose);
  const who = (
    <span className="fr-ck-who">
      <button type="button" className="fr-ck-back" onClick={close} title="Back to the map (Esc)"><ArrowLeft size={14} /><span>Map</span></button>
      <i className="fr-ck-slash">/</i>
      <LogoMark size={16} ariaLabel="" />
      <span className="fr-ck-title">Fleet</span>
      <span className="fr-facts-line"><span>{busy ? "On it…" : "Starts, steers and stops your agents"}</span></span>
    </span>
  );
  return (
    <div ref={ref} className="fr-cockpit" data-fleet-panel role="region" aria-label="Fleet's conversation">
      <div className="fr-ck-shell" aria-hidden />
      <div ref={inner} className="fr-cockpit-in">
        {head?.left ? createPortal(who, head.left) : <header className="fr-ck-head">{who}</header>}
        <div className="fr-ck-body">
          <div className="fr-ck-chat">{ready ? chat : null}</div>
        </div>
      </div>
    </div>
  );
}
