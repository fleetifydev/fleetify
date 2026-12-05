/** How the agents perform, as the backend measures it (`services/metrics`): every turn of every session, and what
 *  that says about each session, each agent, each model and the fleet. The figures come whole from
 *  `GET /api/metrics`, fetched while the map is open: every few seconds, and soon after a turn ends. A turn that runs
 *  now is carried forward between fetches from the time it was read (`liveNow`), so it does not jump. */
import { useEffect } from "react";
import { create } from "zustand";
import { apiFetch } from "@/lib/api";

export type Outcome = "ok" | "error" | "stopped" | "timeout";
/** How a measure spreads over turns. A p90 of a handful of turns is not one: `n` says how many it is from. */
export interface Dist { n: number; p50: number; p90: number; max: number; mean: number }
/** k of n, with its 95% Wilson interval */
export interface Rate { k: number; n: number; value: number; low: number; high: number }
export interface Tokens { input: number; output: number; cache_read: number; cache_write: number }
export interface Summary {
  turns: number;
  /** of them, measured while they ran; the rest were rebuilt from messages and know less */
  measured: number;
  outcomes: { ok: number; error: number; stopped: number; timeout: number; unknown: number };
  success: Rate | null;
  /** active time per turn (waiting on the user left out), ms */
  turn_ms: Dist | null;
  ttft_ms: Dist | null;
  active_ms: number;
  wait_ms: number;
  tool_calls: number;
  tool_errors: number;
  tool_failure: Rate | null;
  tools_per_turn: number | null;
  tool_share: number | null;
  tokens: Tokens | null;
  cache_hit: number | null;
  output_tps: number | null;
  cost_usd: number | null;
  cost_per_turn: number | null;
  denied: number;
  retries: number;
  context: { used: number; window: number } | null;
  first_at: string | null;
  last_at: string | null;
}
export interface LiveTurn {
  started_at: string; model: string | null;
  elapsed_ms: number; active_ms: number; wait_ms: number; waiting: boolean;
  ttft_ms: number | null; quiet_ms: number; in_tool: boolean; tool_ms: number;
  tool_calls: number; tool_errors: number; retries: number;
}
export interface Pace { basis: "session" | "model" | "agent"; n: number; usual_ms: number; long_ms: number; ratio: number }
export interface SessionMetrics {
  summary: Summary;
  recent: { active_ms: number | null; outcome: Outcome | null }[];
  live: LiveTurn | null;
  pace: Pace | null;
}
export interface Group { key: string; sessions: number; summary: Summary }
export interface Report {
  since: string | null; at: string;
  fleet: Summary; running: number;
  agents: Group[]; models: Group[];
  sessions: Record<string, SessionMetrics>;
}

/** The windows the fleet's figures can be over. */
export const WINDOWS = [
  { id: "24h", label: "24 hours" },
  { id: "7d", label: "7 days" },
  { id: "30d", label: "30 days" },
  { id: "all", label: "All time" },
] as const;
export type Window = (typeof WINDOWS)[number]["id"];

interface MetricsState {
  report: Report | null;
  /** when it was read (epoch ms): a running turn's times go on from there */
  at: number;
  since: Window;
  setSince: (w: Window) => void;
  load: () => Promise<void>;
}

let inFlight: Promise<void> | null = null;

export const useMetricsStore = create<MetricsState>((set, get) => ({
  report: null,
  at: 0,
  since: "7d",
  setSince: w => { set({ since: w }); void get().load(); },
  load: () => {
    // one read at a time; a call meanwhile shares it
    inFlight ??= (async () => {
      try {
        const res = await apiFetch(`/api/metrics?since=${get().since}`);
        if (res.ok) set({ report: (await res.json()) as Report, at: Date.now() });
      } catch { /* the last figures stay */ } finally { inFlight = null; }
    })();
    return inFlight;
  },
}));

/** How often the figures are read while the map is open, ms. */
const EVERY = 15_000;
/** How long after a turn ends they are read again: the backend saves the turn as it ends. */
const AFTER_END = 1_200;

/** Keep the figures fresh while `on`: read now, every few seconds, and soon after `turns` (anything that changes
 *  when a turn starts or ends, such as the ids of the agents at work) changes. */
export function useMetrics(on: boolean, turns: string) {
  useEffect(() => {
    if (!on) return;
    const load = () => { if (document.visibilityState === "visible") void useMetricsStore.getState().load(); };
    load();
    const every = window.setInterval(load, EVERY);
    return () => window.clearInterval(every);
  }, [on]);
  useEffect(() => {
    if (!on) return;
    const soon = window.setTimeout(() => void useMetricsStore.getState().load(), AFTER_END);
    return () => window.clearTimeout(soon);
  }, [on, turns]);
}

/** A running turn's times now, carried forward from when they were read. Waiting on the user does not count as
 *  work; a turn in a tool or waiting is not quiet. */
export function liveNow(live: LiveTurn, readAt: number, now: number) {
  const gone = Math.max(0, now - readAt);
  return {
    active: live.active_ms + (live.waiting ? 0 : gone),
    quiet: live.in_tool || live.waiting ? 0 : live.quiet_ms + gone,
  };
}
