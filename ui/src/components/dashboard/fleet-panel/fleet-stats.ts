/**
 * Fleet headline counts.
 *
 * Every session is counted once, here, in one place, so the strip can never
 * show numbers that don't add up: it is active, idle, or waiting for the
 * user in a terminal. Splitting the derivations across call sites is how
 * "Agents 12 / Active 5 / Idle 4" happens.
 *
 * Idle here means "not currently working" — it is deliberately NOT the 24h
 * staleness notion that drives the "Archive idle" action in index.tsx. That
 * one answers "is this session safe to archive"; this one answers "how much of
 * the fleet is doing nothing right now". Conflating them would make the strip
 * report a number that doesn't complement Active, and would quietly change
 * what the archive button sweeps up.
 *
 * A session that is open outside Fleetify (in a terminal, or under the
 * background supervisor) is counted by what it is doing there, the way its
 * own row says it (`externalStatusCell`). Its `status` can't say: that is
 * whether Fleetify runs a turn on it, so it stays idle while the terminal
 * works. One that waits for the user there is neither active nor idle; the
 * strip adds it to Pending.
 */
import { externalStatusCell } from "@/lib/cli-sessions";
import type { Session } from "@/types/session";

/** Statuses that mean the agent is doing work right now. */
const ACTIVE_STATUSES = new Set(["running", "starting"]);

type Counted = Pick<Session, "external_where" | "external_state"> & { status?: string };

/** The one count a session falls in. */
function countedAs(s: Counted): "active" | "idle" | "waiting" {
  const external = externalStatusCell(s);
  if (external) return external.tone === "running" ? "active" : external.tone;
  return !!s.status && ACTIVE_STATUSES.has(s.status) ? "active" : "idle";
}

const count = (sessions: readonly Counted[], as: ReturnType<typeof countedAs>): number =>
  sessions.filter(s => countedAs(s) === as).length;

/** Sessions at work: Fleetify runs a turn on them, or they work in a
 *  terminal. */
export function countActive(sessions: readonly Counted[]): number {
  return count(sessions, "active");
}

/** Sessions that wait for the user in a terminal: for an approval or an
 *  answer that has to be given there. */
export function countWaitingElsewhere(sessions: readonly Counted[]): number {
  return count(sessions, "waiting");
}

/** Every other session: the three counts add up to the fleet. */
export function countIdle(sessions: readonly Counted[]): number {
  return sessions.length - countActive(sessions) - countWaitingElsewhere(sessions);
}
