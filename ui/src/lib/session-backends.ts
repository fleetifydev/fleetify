/**
 * Session backends: other places whose sessions this app lists and shows
 * (`GET /api/session-backends`; the backend's side is
 * crates/fleetify-backend/src/session_backends.rs), and, where a session's
 * capabilities allow it, writes to, answers, interrupts, stops and switches to
 * another model, and where a backend offers it, starts.
 *
 * A backend's session has one opaque ID, `<backend id>~<session id>`, in the
 * routes and here; a local session's ID is a UUID and never holds a `~`.
 * Its content may be shown and never kept or sent anywhere, and what the
 * person writes for it (a message, a title, a reason for a denial) goes to
 * its backend and nowhere else. `isDisplayOnlySession` is the one place that
 * decides which sessions that covers, and every renderer sink asks it: web
 * storage, product analytics, Fleet.
 *
 * The listing is fetched while the backend has session backends
 * (`useSessionBackendsFeature`) and the window is visible, every 15 seconds,
 * and kept in memory only.
 */
import { useEffect } from "react";
import { create } from "zustand";

import { apiFetch } from "@/lib/api/client";

/** What joins a backend's ID and its session's ID. */
export const BACKEND_SESSION_SEPARATOR = "~";

/** Whether `id` names a session of another backend, whose content may be
 *  shown and never kept or sent anywhere. True for any ID that holds the
 *  separator, listed or not; never for a local session's. */
export function isDisplayOnlySession(id: string | null | undefined): boolean {
  return typeof id === "string" && id.includes(BACKEND_SESSION_SEPARATOR);
}

/** `bySession` without the entries of display-only sessions: what a map
 *  keyed by session ID may keep in storage. */
export function withoutDisplayOnly<T>(bySession: Record<string, T>): Record<string, T> {
  const ids = Object.keys(bySession);
  if (!ids.some(isDisplayOnlySession)) return bySession;
  const kept: Record<string, T> = {};
  for (const id of ids) {
    if (!isDisplayOnlySession(id)) kept[id] = bySession[id] as T;
  }
  return kept;
}

/** The backend's ID in a backend session's ID; null for a local one. */
export function backendIdOf(id: string | null | undefined): string | null {
  if (!isDisplayOnlySession(id)) return null;
  return (id as string).slice(0, (id as string).indexOf(BACKEND_SESSION_SEPARATOR));
}

/** What the app may do with a session; the renderer hides the rest. */
export interface SessionCapabilities {
  /** Sending it messages: the composer. */
  compose: boolean;
  /** Answering its prompts: their buttons. */
  answer: boolean;
  /** Switching the model its next turns run on: the composer's picker. */
  model: boolean;
  /** Its git, diff, pull request and file panels. */
  files: boolean;
  /** Fleet seeing or steering it. */
  fleet: boolean;
  /** Its memory. */
  memory: boolean;
}

/** A local session's: everything. */
export const LOCAL_CAPABILITIES: SessionCapabilities = Object.freeze({
  compose: true, answer: true, model: true, files: true, fleet: true, memory: true,
});

/** Nothing: the session is only shown. */
export const NO_CAPABILITIES: SessionCapabilities = Object.freeze({
  compose: false, answer: false, model: false, files: false, fleet: false, memory: false,
});

export type BackendState = "connected" | "connecting" | "unreachable";

export interface BackendStatus {
  state: BackendState;
  /** Why it can't be reached, when the backend says. */
  reason: string | null;
}

export interface BackendSession {
  /** The full ID: `<backend id>~<session id>`. */
  id: string;
  title: string;
  /** The agent it runs, by the tool name a local session's `tool` holds. */
  agent: string;
  /** The ID of the model its next turn runs on; null when its backend doesn't
   *  say. */
  model: string | null;
  /** The runtime's state: `idle`, `running`, `waiting_approval`, … */
  state: string;
  updatedAt: string;
  capabilities: SessionCapabilities;
}

export interface SessionBackend {
  id: string;
  label: string;
  status: BackendStatus;
  sessions: BackendSession[];
}

const STATES: readonly BackendState[] = ["connected", "connecting", "unreachable"];

function str(v: unknown): string {
  return typeof v === "string" ? v : "";
}

function parseCapabilities(raw: unknown): SessionCapabilities {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  return {
    compose: r.compose === true,
    answer: r.answer === true,
    model: r.model === true,
    files: r.files === true,
    fleet: r.fleet === true,
    memory: r.memory === true,
  };
}

function parseStatus(raw: unknown): BackendStatus {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const state = STATES.find((s) => s === r.state) ?? "unreachable";
  return { state, reason: typeof r.reason === "string" && r.reason ? r.reason : null };
}

function parseSession(raw: unknown): BackendSession | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  const id = str(r.id);
  // Only an ID the helper counts as display-only is listed, so nothing
  // listed here can slip past a sink.
  if (!isDisplayOnlySession(id)) return null;
  return {
    id,
    title: str(r.title),
    agent: str(r.agent),
    model: str(r.model) || null,
    state: str(r.state) || "idle",
    updatedAt: str(r.updated_at),
    capabilities: parseCapabilities(r.capabilities),
  };
}

/** The backend's listing, read leniently: what doesn't fit is left out. */
export function parseSessionBackends(raw: unknown): SessionBackend[] {
  if (!Array.isArray(raw)) return [];
  return raw.flatMap((entry): SessionBackend[] => {
    if (!entry || typeof entry !== "object") return [];
    const r = entry as Record<string, unknown>;
    const id = str(r.id);
    if (!id) return [];
    const sessions = Array.isArray(r.sessions)
      ? r.sessions.flatMap((s) => {
        const session = parseSession(s);
        return session && backendIdOf(session.id) === id ? [session] : [];
      })
      : [];
    return [{ id, label: str(r.label) || id, status: parseStatus(r.status), sessions }];
  });
}

interface SessionBackendsState {
  backends: SessionBackend[];
}

/** The last listing. In memory only: nothing of it is ever stored. */
export const useSessionBackendsStore = create<SessionBackendsState>(() => ({ backends: [] }));

let latest = 0;

/** Asks for the listing. Only the newest request may write, so a late
 *  answer can't bring back sessions a newer one dropped; a failed one keeps
 *  the last listing until the next answer. */
export async function loadSessionBackends(): Promise<void> {
  const request = ++latest;
  try {
    const res = await apiFetch("/api/session-backends");
    if (!res.ok || request !== latest) return;
    const backends = parseSessionBackends(await res.json());
    if (request === latest) useSessionBackendsStore.setState({ backends });
  } catch {
    /* the last listing stays until the next answer */
  }
}

const REFRESH_MS = 15_000;

/** Keeps the listing fresh while `enabled`: now, every 15 seconds while the
 *  window is visible, and when it comes back into view. Disabled, the
 *  listing is dropped. */
export function useSessionBackendsPolling(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) {
      latest++;
      useSessionBackendsStore.setState({ backends: [] });
      return;
    }
    const load = () => {
      if (document.visibilityState !== "hidden") void loadSessionBackends();
    };
    load();
    const timer = window.setInterval(load, REFRESH_MS);
    const onVisible = () => {
      if (document.visibilityState === "visible") load();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [enabled]);
}

/** A runtime state in which a session waits on the person's answer. */
export function isAwaitingAnswer(state: string): boolean {
  return state === "waiting_approval" || state === "parked";
}

/** A runtime state in which a session works, or waits on an answer. */
export function isLiveState(state: string): boolean {
  return state === "running" || state === "preparing" || state === "queued" || isAwaitingAnswer(state);
}

/** A runtime state a Stop still ends: every one but stopped and archived. A
 *  session that sits idle between turns still holds what its backend runs for
 *  it, so it can be stopped too. */
export function isStoppableState(state: string): boolean {
  return state !== "stopped" && state !== "archived";
}

/** A session that has stopped: it takes no more messages. A session whose
 *  last turn failed (`failed`) still takes the next one. */
export function isStoppedState(state: string): boolean {
  return state === "stopped";
}

/** What the backend session `id`'s stream just told of it, in the listing at
 *  once, ahead of the next poll. A listing asked for before the change can't
 *  undo it; the next one asked for after replaces it as usual. A session the
 *  listing doesn't hold yet is left to the poll. */
function noteListed<K extends "state" | "model">(id: string, key: K, value: BackendSession[K]): void {
  const backend = backendIdOf(id);
  if (!backend) return;
  const listed = backendSessionOf(useSessionBackendsStore.getState().backends, id);
  if (!listed || listed[key] === value) return;
  // A listing asked for before this frame may still hold the old value:
  // only one asked for after it may write.
  latest++;
  useSessionBackendsStore.setState((s) => ({
    backends: s.backends.map((b) => b.id !== backend ? b : {
      ...b,
      sessions: b.sessions.map((x) => x.id === id ? { ...x, [key]: value } : x),
    }),
  }));
}

/** The state of the backend session `id`, as its stream just told it. */
export function noteBackendState(id: string, state: string): void {
  noteListed(id, "state", state);
}

/** The model the backend session `id`'s next turn runs on, as its stream
 *  just told it. */
export function noteBackendModel(id: string, model: string): void {
  noteListed(id, "model", model);
}

/** Puts `session`, which its backend just answered, in the listing at once,
 *  ahead of the next poll; that poll's answer replaces it as usual. */
function putListed(session: BackendSession): void {
  const backend = backendIdOf(session.id);
  useSessionBackendsStore.setState((s) => ({
    backends: s.backends.map((b) => b.id !== backend ? b : {
      ...b,
      sessions: [session, ...b.sessions.filter((x) => x.id !== session.id)],
    }),
  }));
}

/* ── Starting a session ── */

/** One choice of a new session: the ID a start names, the name shown. */
export interface Choice {
  id: string;
  label: string;
}

export interface AgentChoice extends Choice {
  /** Its tool name, as `BackendSession.agent` gives it. */
  tool: string;
  /** The first one is the default. */
  modes: Choice[];
  /** The first one is the default; none when the backend offers no choice. */
  models: Choice[];
}

/** What a new session on a backend can be started with. */
export interface BackendChoices {
  repositories: Choice[];
  agents: AgentChoice[];
  /** How many sessions the backend runs at once, runs, and holds waiting. */
  capacity: { slots: number; running: number; queued: number } | null;
}

function parseChoice(raw: unknown): Choice | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  const id = str(r.id);
  return id ? { id, label: str(r.label) || id } : null;
}

function parseChoices(raw: unknown): Choice[] {
  return Array.isArray(raw) ? raw.flatMap((c) => parseChoice(c) ?? []) : [];
}

function count(v: unknown): number {
  return typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : 0;
}

/** A backend's choices, read leniently: what doesn't fit is left out. */
export function parseBackendChoices(raw: unknown): BackendChoices {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const agents = Array.isArray(r.agents)
    ? r.agents.flatMap((a): AgentChoice[] => {
      const choice = parseChoice(a);
      if (!choice) return [];
      const offered = a as Record<string, unknown>;
      return [{
        ...choice,
        tool: str(offered.tool),
        modes: parseChoices(offered.modes),
        models: parseChoices(offered.models),
      }];
    })
    : [];
  const c = r.capacity && typeof r.capacity === "object" ? r.capacity as Record<string, unknown> : null;
  return {
    repositories: parseChoices(r.repositories),
    agents,
    capacity: c ? { slots: count(c.slots), running: count(c.running), queued: count(c.queued) } : null,
  };
}

/** The choices a new session on `backendId` offers. */
export async function fetchBackendChoices(backendId: string): Promise<BackendChoices> {
  const res = await apiFetch(`/api/session-backends/${encodeURIComponent(backendId)}/choices`);
  if (!res.ok) throw new Error("Couldn't load the choices");
  return parseBackendChoices(await res.json());
}

/** The longest title a new session takes, in characters, as the backend's
 *  start route allows (`MAX_TITLE_CHARS`). */
export const MAX_TITLE_LENGTH = 200;

/** A new session to start, as the person picked it. */
export interface StartChoices {
  repository: string;
  agent: string;
  mode: string;
  /** Left out, the session runs on the agent's default. */
  model?: string;
  title?: string;
}

/** How many times a write that got no answer is sent, in all. */
const WRITE_TRIES = 3;

/** `send` until the backend answers, at most `WRITE_TRIES` times, a second
 *  apart and then two: a network failure gets no answer, and neither does a
 *  gateway's 502, 503 or 504, after which the write may or may not have
 *  landed. The caller sends the same ID each time, so the backend carries
 *  the write out once. */
async function untilAnswered(send: () => Promise<Response>): Promise<Response> {
  for (let tries = 1; ; tries++) {
    try {
      const res = await send();
      if (![502, 503, 504].includes(res.status) || tries >= WRITE_TRIES) return res;
    } catch (err) {
      if (tries >= WRITE_TRIES) throw err;
    }
    await new Promise((resolve) => setTimeout(resolve, 1000 * tries));
  }
}

/** The plain text a failed write answered with, when the backend gave a
 *  reason the person may read (422), else `fallback`. */
async function reasonOf(res: Response, fallback: string): Promise<string> {
  if (res.status !== 422) return fallback;
  const text = (await res.text().catch(() => "")).trim();
  return text && text.length <= 200 ? text : fallback;
}

const START_FAILED = "Couldn't start the session. Try again.";

/** A start whose outcome isn't known: it got no answer, or one that doesn't
 *  say it started nothing, so the session may have started. Sent again with
 *  the same session ID and choices, it starts one session at most. */
export class StartUncertain extends Error {}

/** Starts a session on `backendId` with the picked choices, under
 *  `sessionId`, and answers it as the listing carries it, already in the
 *  listing. The ID is made once per start: the retries here send the same,
 *  and so must a "Try again" after a `StartUncertain`, with the same
 *  choices, so the session starts once however often it is sent. Only a
 *  refusal (4xx) says nothing started; any other failure is a
 *  `StartUncertain`. The title goes to the backend and nowhere else. */
export async function startBackendSession(
  backendId: string,
  picked: StartChoices,
  sessionId: string = crypto.randomUUID(),
): Promise<BackendSession> {
  const body = JSON.stringify({
    session_id: sessionId,
    repository: picked.repository,
    agent: picked.agent,
    mode: picked.mode,
    ...(picked.model ? { model: picked.model } : {}),
    ...(picked.title?.trim() ? { title: picked.title.trim() } : {}),
  });
  let res: Response;
  try {
    res = await untilAnswered(() => apiFetch(
      `/api/session-backends/${encodeURIComponent(backendId)}/sessions`,
      { method: "POST", headers: { "Content-Type": "application/json" }, body },
    ));
  } catch {
    throw new StartUncertain(START_FAILED);
  }
  if (!res.ok) {
    const reason = await reasonOf(res, START_FAILED);
    throw res.status >= 400 && res.status < 500 ? new Error(reason) : new StartUncertain(reason);
  }
  const session = parseSession(await res.json().catch(() => null));
  if (!session || backendIdOf(session.id) !== backendId) throw new StartUncertain(START_FAILED);
  putListed(session);
  void loadSessionBackends();
  return session;
}

/** Stops the backend session `id` through its backend. The stop's ID is made
 *  here, once, and a retry sends the same. */
export async function stopBackendSession(id: string): Promise<void> {
  const commandId = crypto.randomUUID();
  const res = await untilAnswered(() => apiFetch(
    `/api/sessions/${id}/stop?command_id=${commandId}`,
    { method: "POST" },
  ));
  if (!res.ok) throw new Error(await reasonOf(res, "Couldn't stop the session. Try again."));
  void loadSessionBackends();
}

/* ── A session's stream ── */

interface BackendLinkState {
  /** The backend sessions whose stream ended or dropped, and whose log
   *  hasn't flowed again since. Noted whether or not the session runs; its
   *  view says so only while it does, so one that starts running while its
   *  stream is still down says so too. */
  lost: Record<string, true>;
}

/** Which backend sessions lost their stream. In memory only. */
export const useBackendLinkStore = create<BackendLinkState>(() => ({ lost: {} }));

/** The stream of the backend session `id` ended or dropped. */
export function noteLinkLost(id: string): void {
  if (!isDisplayOnlySession(id) || useBackendLinkStore.getState().lost[id]) return;
  useBackendLinkStore.setState((s) => ({ lost: { ...s.lost, [id]: true } }));
}

/** The log of the backend session `id` flows again: a frame of it came in,
 *  or the `init` or `resync` a subscription starts with. */
export function noteLinkLive(id: string): void {
  if (!useBackendLinkStore.getState().lost[id]) return;
  useBackendLinkStore.setState((s) => {
    const { [id]: _back, ...lost } = s.lost;
    void _back;
    return { lost };
  });
}

/** The listed session with this ID, if a backend lists it. */
export function backendSessionOf(
  backends: SessionBackend[],
  id: string | null | undefined,
): BackendSession | undefined {
  const backend = backendIdOf(id);
  if (!backend) return undefined;
  return backends.find((b) => b.id === backend)?.sessions.find((s) => s.id === id);
}

/** What the app may do with the session `id`: everything for a local one,
 *  what its backend lists for one of another backend's, and nothing for one
 *  no backend lists (any more). */
export function sessionCapabilities(id: string | null | undefined): SessionCapabilities {
  if (!isDisplayOnlySession(id)) return LOCAL_CAPABILITIES;
  return backendSessionOf(useSessionBackendsStore.getState().backends, id)?.capabilities
    ?? NO_CAPABILITIES;
}

/** `sessionCapabilities`, kept current. */
export function useSessionCapabilities(id: string | null | undefined): SessionCapabilities {
  return useSessionBackendsStore((s) => (
    isDisplayOnlySession(id)
      ? backendSessionOf(s.backends, id)?.capabilities ?? NO_CAPABILITIES
      : LOCAL_CAPABILITIES
  ));
}

/** The listed session `id` and its backend, kept current. */
export function useBackendSession(
  id: string | null | undefined,
): { session: BackendSession | undefined; backend: SessionBackend | undefined } {
  const backend = useSessionBackendsStore((s) => s.backends.find((b) => b.id === backendIdOf(id)));
  return { session: backend?.sessions.find((s) => s.id === id), backend };
}
