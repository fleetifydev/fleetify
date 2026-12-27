import { create } from "zustand";

import { apiFetch } from "@/lib/api";
import type { Session } from "@/types/session";

/** Is this row tied to a CLI session outside Fleetify?
 *
 *  True when the backend surfaced it from a terminal (`cli`) or from the
 *  background supervisor (`claude-bg`), and for a row Fleetify already had
 *  that was seen open elsewhere at least once.
 *
 *  Mirrors `is_terminal_linked` and `TERMINAL_LINKED_SQL` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`; keep the three
 *  equal. */
export function isTerminalLinked(s: Pick<Session, "origin" | "external_seen_at">): boolean {
  return s.origin === "cli" || s.origin === "claude-bg" || s.external_seen_at != null;
}

/** Did the backend surface this row from another app, with the user not
 *  having sent to it from Fleetify? Such a row is only shown here, and it
 *  leaves the list while "Show sessions from other apps" is off.
 *
 *  Mirrors `is_unadopted` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`; keep the two
 *  equal. */
export function isUnadopted(s: Pick<Session, "origin" | "adopted_at">): boolean {
  return (s.origin === "cli" || s.origin === "claude-bg") && s.adopted_at == null;
}

/** May Fleet pick this row as an agent to give work to?
 *
 *  Not while it is open elsewhere, and not a row the backend surfaced that
 *  the user has not sent to from Fleetify. What the renderer tells Fleet
 *  about the sessions leaves the same rows out as the backend's own roster.
 *  The ones open elsewhere go to Fleet apart, read-only
 *  (`sessionsElsewhere`).
 *
 *  Mirrors `ROSTER_ELIGIBLE_SQL` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`; keep the two
 *  equal. */
export function isRosterEligible(s: Pick<Session, "origin" | "external_where" | "adopted_at">): boolean {
  return !s.external_where && !isUnadopted(s);
}

/** Is this row's session open in another app right now, whatever holds it?
 *  Never true of a row `isRosterEligible` lets Fleet use.
 *
 *  Mirrors `OPEN_ELSEWHERE_SQL` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`; keep the two
 *  equal. */
export function isOpenElsewhere(s: Pick<Session, "external_where">): boolean {
  return Boolean(s.external_where);
}

/** A session open in another app right now, as Fleet is told of it: to know
 *  what the user has open, never to give it work, read it or message it.
 *  Mirrors `SessionElsewhere` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`. */
export interface SessionElsewhere {
  id: string;
  /** The provider, as in `Session.tool`. */
  tool: string;
  /** As it is, like the roster's titles: the backend neutralises it. */
  title: string;
  /** The folder it runs in; empty when it isn't known. */
  project_path: string;
  /** What it is doing there (`externalStateLabel`). */
  state: "working" | "waiting" | "idle";
  /** What holds it (`Session.external_where`): a terminal, the background
   *  supervisor, or whatever another provider reports. */
  where_open: string;
  /** When it was last active: its newest message, else when Fleetify last
   *  ran a turn on it, else when the row was made, as the backend reckons it
   *  (`sessions_open_elsewhere`). */
  last_activity: string | null;
}

const EXTERNAL_STATE_LABEL: Record<NonNullable<Session["external_state"]>, SessionElsewhere["state"]> = {
  working: "working",
  idle: "idle",
  needs_you: "waiting",
};

/** What a session open elsewhere is doing, in the word Fleet is told. A row
 *  that says where but not what counts as idle, as in `externalStatusCell`,
 *  and so does a state no provider reports.
 *
 *  Mirrors `external_state_label` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`. */
export function externalStateLabel(state: Session["external_state"]): SessionElsewhere["state"] {
  return EXTERNAL_STATE_LABEL[state ?? "idle"] ?? "idle";
}

/** Whether Fleet may be told of the sessions open in other apps, as far as
 *  this window knows: "Show sessions from other apps" and "Fleet can see
 *  them" both on. `null` until the backend has said. */
export const useFleetSeesElsewhere = create<{ seen: boolean | null }>(() => ({ seen: null }));

/** Should what goes to Fleet carry the sessions open in other apps? Yes
 *  unless the backend has said one of the two switches is off: it leaves
 *  them out of what Fleet gets on its own while one is, so a window that
 *  doesn't know yet can't put them in front of Fleet. */
export function fleetSeesElsewhere(): boolean {
  return useFleetSeesElsewhere.getState().seen !== false;
}

/** Numbers what this window learns of the two switches, in the order it
 *  starts to learn it: a refresh when it is sent, a note from Settings when
 *  it is made. `heldTicket` is the number of what the window holds now. */
let lastTicket = 0;
let heldTicket = 0;

/** Hold what was learned under `ticket`, unless the window holds something
 *  newer: then this is older than what it knows, and is dropped. */
function hold(ticket: number, shown: boolean, aware: boolean | null): void {
  if (ticket < heldTicket) return;
  heldTicket = ticket;
  useFleetSeesElsewhere.setState({ seen: shown ? aware : false });
}

/** Note what this window learned of the two switches. `aware` is `null`
 *  while it isn't known: then only an off main switch says no. A refresh
 *  sent before it can no longer overwrite it (`refreshFleetSeesElsewhere`). */
export function noteFleetSeesElsewhere(shown: boolean, aware: boolean | null): void {
  hold(++lastTicket, shown, aware);
}

/** Ask the backend for both switches again. When it can't say, what this
 *  window knew stays. So it does when Settings changed a switch, or a
 *  refresh sent later answered, while this one was on its way: its answer
 *  may be what the switches were before. */
export async function refreshFleetSeesElsewhere(): Promise<void> {
  const ticket = ++lastTicket;
  try {
    const [shown, aware] = await Promise.all([fetchCliSessionsEnabled(), fetchFleetAware()]);
    hold(ticket, shown, aware);
  } catch {
    /* unknown: what was known stays */
  }
}

/** The sessions of `sessions` that are open in another app right now, as
 *  Fleet is told of them: apart from the roster of sessions it may use, and
 *  read-only. Their state is what they do there (`external_state`), not the
 *  row's own `status`, which stays idle while another app has them. An
 *  archived row is left out, and all of them are while the user doesn't let
 *  Fleet see them (`fleetSeesElsewhere`). */
export function sessionsElsewhere(sessions: readonly Session[]): SessionElsewhere[] {
  if (!fleetSeesElsewhere()) return [];
  return sessions
    .filter(s => isOpenElsewhere(s) && !s.archived_at)
    .map(s => ({
      id: s.id,
      tool: s.tool,
      title: s.title,
      project_path: s.project_path ?? "",
      state: externalStateLabel(s.external_state),
      where_open: s.external_where ?? "",
      last_activity: s.last_message_at ?? s.last_accessed ?? s.created_at ?? null,
    }));
}

/** Shown in the chat when the backend refuses a send because the session is
 *  open in a terminal. */
export const COMPOSER_REFUSAL = "Open in a terminal. Close it there to continue here.";

/** Shown instead when the background supervisor holds the session. No
 *  terminal has it then, so there is none to close it in. */
export const BACKGROUND_REFUSAL = "Running in the background. Stop it from `claude agents` to continue here.";

/** Shown instead when the backend couldn't tell whether it is open. */
export const UNKNOWN_REFUSAL = "Couldn't check whether this session is open in a terminal. Try again.";

/** Why a terminal-linked session can't move to another provider: it stays on
 *  its CLI conversation. The tooltip of the providers it can't pick. */
export const PROVIDER_LOCKED = "Started in Claude Code. Start a new session to use another provider.";

/** Why a terminal-linked session can't be cleared, moved to another folder or
 *  pointed at another conversation. The backend answers those requests with
 *  the same words (`LINKED_REFUSAL`). */
export const LINKED_REFUSAL = "This session mirrors a CLI conversation. Start a new session instead.";

/** Why a terminal-linked session has no Enhance: the rewrite would be an
 *  exchange in the CLI conversation the session mirrors, which the terminal
 *  shows. The tooltip of its Enhance control, which is off. The backend
 *  refuses an Enhance there with the same words (`ENHANCE_REFUSAL`). */
export const ENHANCE_UNAVAILABLE = "Enhance isn't available for a session from a terminal.";

const EXTERNAL_WHERE_TEXT = {
  terminal: "Open in a terminal",
  background: "Running in the background",
} as const;

const EXTERNAL_STATE_TEXT = {
  working: "Working",
  idle: "Idle",
  needs_you: "Waiting for you",
} as const;

/** The status line for a session that is open outside Fleetify: where it is
 *  open and what it is doing there, as in "Open in a terminal · Working".
 *  `null` when it isn't open elsewhere. A row that says where but not what
 *  gets the first half alone. */
export function externalStatusText(s: Pick<Session, "external_where" | "external_state">): string | null {
  if (!s.external_where) return null;
  const where = EXTERNAL_WHERE_TEXT[s.external_where];
  return s.external_state ? `${where} · ${EXTERNAL_STATE_TEXT[s.external_state]}` : where;
}

/** What a status cell shows for a session that is open outside Fleetify.
 *  `tone` names the look to reuse, one the app already has for its own
 *  sessions: a turn that runs, a session at rest, a session that waits. */
export interface ExternalStatusCell {
  tone: "running" | "idle" | "waiting";
  label: "WORKING" | "IDLE" | "WAITING";
}

const EXTERNAL_STATUS_CELL: Record<NonNullable<Session["external_state"]>, ExternalStatusCell> = {
  working: { tone: "running", label: "WORKING" },
  idle: { tone: "idle", label: "IDLE" },
  needs_you: { tone: "waiting", label: "WAITING" },
};

/** The status cell for a session that is open outside Fleetify, by what it
 *  is doing there, or `null` when it isn't open elsewhere and the row's own
 *  `status` applies. A row that says where but not what counts as idle.
 *
 *  The Fleet row and its detail pane both take it from here, so the two
 *  can't disagree about one session. The label for work is WORKING, not
 *  RUNNING: RUNNING is a turn Fleetify runs and can stop. */
export function externalStatusCell(s: Pick<Session, "external_where" | "external_state">): ExternalStatusCell | null {
  if (!s.external_where) return null;
  return EXTERNAL_STATUS_CELL[s.external_state ?? "idle"];
}

const SETTINGS_URL = "/api/cli-sessions/settings";

/** The switch, from an answer of the settings route. Rejects when the request
 *  failed or the answer doesn't say on or off. */
async function enabledFrom(res: Response): Promise<boolean> {
  if (!res.ok) throw new Error(`Sessions in other apps setting: HTTP ${res.status}`);
  const { enabled } = (await res.json()) as { enabled?: unknown };
  if (typeof enabled !== "boolean") throw new Error("Sessions in other apps setting: unexpected answer");
  return enabled;
}

/** Have the session list read again now, not on its next poll: a switch
 *  changed which of the sessions from other apps it has (app-shell.tsx). */
export const SESSIONS_CHANGED = "fleet:sessions-changed";
export function sessionsChanged(): void {
  window.dispatchEvent(new Event(SESSIONS_CHANGED));
}

/** Is "Show sessions from other apps" on? Rejects when the backend can't say. */
export async function fetchCliSessionsEnabled(): Promise<boolean> {
  return enabledFrom(await apiFetch(SETTINGS_URL));
}

/** Turn "Show sessions from other apps" on or off. Resolves to what the
 *  backend now holds, and rejects when it wasn't saved. */
export async function setCliSessionsEnabled(on: boolean): Promise<boolean> {
  return enabledFrom(await putSwitch(SETTINGS_URL, on));
}

/** A switch's PUT, as the settings routes take it. */
function putSwitch(url: string, on: boolean): Promise<Response> {
  return apiFetch(url, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled: on }),
  });
}

const FLEET_AWARE_URL = "/api/cli-sessions/fleet-aware";

/** Is "Fleet can see them (read-only)" on? Rejects when the backend can't
 *  say. */
export async function fetchFleetAware(): Promise<boolean> {
  return enabledFrom(await apiFetch(FLEET_AWARE_URL));
}

/** Turn "Fleet can see them (read-only)" on or off. Resolves to what the
 *  backend now holds, and rejects when it wasn't saved. */
export async function setFleetAware(on: boolean): Promise<boolean> {
  return enabledFrom(await putSwitch(FLEET_AWARE_URL, on));
}

/** The switch of one provider whose sessions open elsewhere the backend can
 *  list, under "Show sessions from other apps". */
export interface CliSessionProvider {
  /** The provider, as in `Session.tool`. */
  id: string;
  label: string;
  enabled: boolean;
}

const PROVIDERS_URL = "/api/cli-sessions/providers";

/** One provider's switch from an answer of the providers routes. */
function providerFrom(value: unknown): CliSessionProvider {
  const { id, label, enabled } = (value ?? {}) as Partial<Record<keyof CliSessionProvider, unknown>>;
  if (typeof id !== "string" || typeof label !== "string" || typeof enabled !== "boolean") {
    throw new Error("Provider switch: unexpected answer");
  }
  return { id, label, enabled };
}

/** The providers the backend has an adapter for, each with its switch, in
 *  the order Settings lists them. Rejects when the backend can't say. */
export async function fetchCliSessionProviders(): Promise<CliSessionProvider[]> {
  const res = await apiFetch(PROVIDERS_URL);
  if (!res.ok) throw new Error(`Provider switches: HTTP ${res.status}`);
  const { providers } = (await res.json()) as { providers?: unknown };
  if (!Array.isArray(providers)) throw new Error("Provider switches: unexpected answer");
  return providers.map(providerFrom);
}

/** Turn one provider's switch on or off. Resolves to the switch as the
 *  backend now holds it, and rejects when it wasn't saved. */
export async function setCliSessionProviderEnabled(id: string, on: boolean): Promise<CliSessionProvider> {
  const res = await putSwitch(`${PROVIDERS_URL}/${encodeURIComponent(id)}`, on);
  if (!res.ok) throw new Error(`Provider switch: HTTP ${res.status}`);
  return providerFrom(await res.json());
}

/** Whether a new user is still to be asked if Fleet should show the sessions
 *  open in their terminals, and how many are open (`null`: it couldn't be
 *  read). The answer is the switch: `setCliSessionsEnabled`. */
export interface CliSessionsFirstRun { ask: boolean; open: number | null }

/** Rejects when the backend can't say. */
export async function fetchCliSessionsFirstRun(): Promise<CliSessionsFirstRun> {
  const res = await apiFetch("/api/cli-sessions/first-run");
  if (!res.ok) throw new Error(`Sessions in other apps question: HTTP ${res.status}`);
  const { ask, open } = (await res.json()) as { ask?: unknown; open?: unknown };
  if (typeof ask !== "boolean") throw new Error("Sessions in other apps question: unexpected answer");
  return { ask, open: typeof open === "number" ? open : null };
}

/** Tell the backend that the user opened this row in the chat view. Only the
 *  first time is recorded there, so repeating it is harmless. An opened row
 *  no longer counts as untouched, and the 24 h clean-up leaves it alone. */
export async function markViewed(sessionId: string): Promise<void> {
  const res = await apiFetch(`/api/sessions/${encodeURIComponent(sessionId)}/viewed`, { method: "POST" });
  if (!res.ok) throw new Error(`Mark session viewed: HTTP ${res.status}`);
}
