/**
 * The renderer's calls into Fleet: FLEET.md rules, Fleet's agent mode,
 * follow-ups on a dispatch, Ask Fleet, planning and delegating a goal
 * across agents, the analysis of an agent's reply, and what Fleet
 * remembers about the user.
 */
import type { SessionElsewhere } from "@/lib/cli-sessions";
import { API_BASE, apiFetch } from "./client";

/** Fetch the Fleet rule file (`~/.fleetify/FLEET.md`) — general, app-level
 *  rules for Fleet itself. Empty string when the file doesn't exist yet. */
export async function getFleetRules(): Promise<string> {
  const res = await apiFetch(`${API_BASE}/fleet/rules`);
  if (!res.ok) throw new Error("Failed to load Fleet rules");
  const data = (await res.json()) as { content?: string };
  return data.content ?? "";
}

/** Persist the Fleet rule file (`~/.fleetify/FLEET.md`). */
export async function setFleetRules(content: string): Promise<string> {
  const res = await apiFetch(`${API_BASE}/fleet/rules`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ content }),
  });
  if (!res.ok) throw new Error("Failed to save Fleet rules");
  const data = (await res.json()) as { content?: string };
  return data.content ?? "";
}

/** How the agents Fleet starts run: "ask" (each asks before it edits or
 *  runs a command) or "full" (each runs without asking, and Fleet may hand
 *  work to agents with full access). Kept beside FLEET.md. */
export type FleetAgentMode = "ask" | "full";

export async function getFleetAgentMode(): Promise<FleetAgentMode> {
  const res = await apiFetch(`${API_BASE}/fleet/agent-mode`);
  if (!res.ok) throw new Error("Failed to load Fleet's agent mode");
  const data = (await res.json()) as { mode?: FleetAgentMode };
  return data.mode === "full" ? "full" : "ask";
}

export async function setFleetAgentMode(mode: FleetAgentMode): Promise<FleetAgentMode> {
  const res = await apiFetch(`${API_BASE}/fleet/agent-mode`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ mode }),
  });
  if (!res.ok) throw new Error("Failed to save Fleet's agent mode");
  const data = (await res.json()) as { mode?: FleetAgentMode };
  return data.mode === "full" ? "full" : "ask";
}

/** Send a follow-up task to a target agent from the staff/Fleet chat
 *  (powers the inline "Reply" button on a dispatch_result card). Mirrors
 *  back to the staff WS as dispatch_ack so the pending card appears
 *  immediately. */
export async function dispatchFollowUp(
  targetId: string,
  task: string,
  staffId?: string,
): Promise<{ success: boolean; target_id: string }> {
  const res = await apiFetch(`${API_BASE}/dispatch/followup`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ target_id: targetId, task, staff_id: staffId ?? null }),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(`Dispatch follow-up failed: ${detail || res.statusText}`);
  }
  return res.json();
}

/** Result of /api/fleet/analyze.
 *
 *  Fleet brain classifies the agent's last response and tells the
 *  caller what should happen next. Three branches:
 *   - continue → next_prompt is set (Fleet's proposed follow-up)
 *   - ask      → question is set (Fleet wants the user to decide)
 *   - done     → summary is set (Fleet thinks the task is complete)
 *  reasoning is always present — one-sentence "why this call". */
export interface FleetAnalyzeResult {
  decision: "continue" | "ask" | "done";
  reasoning: string;
  next_prompt?: string | null;
  question?: string | null;
  summary?: string | null;
  /** Structured report sections — only populated on `done` when the
   *  brain extracted them. Frontend renders as compact bullet groups. */
  sections?: {
    what_done?: string[] | null;
    decisions?: string[] | null;
    uncertain?: string[] | null;
    options?: string[] | null;
  } | null;
  /** Degraded path — backend couldn't actually analyze (Haiku
   *  timeout, breaker open, parse error). Frontend should NOT push
   *  a decision card; leave the user in plain chat. The other
   *  fields hold placeholder values for log forensics. */
  degraded?: boolean;
}

export interface FleetChatResult {
  text: string;
  cost_estimate_usd?: number;
}

/** The fleet as the Fleet panel shows it, for a question to Fleet: what it
 *  lists, already picked and formatted as the panel formats it. The backend
 *  writes the snapshot Fleet's model is given from it. */
export interface FleetAskContext {
  /** How many sessions Fleet may work with. */
  agents: number;
  /** How many of them are at work. */
  active: number;
  /** How many decisions wait on the user. */
  pending: number;
  /** What they have spent so far, formatted; null when nothing. */
  spend: string | null;
  sessions: Array<{
    /** Empty for a session without one. */
    title: string;
    state: string;
    /** What Fleet is doing with it. */
    fleet: string;
    project: string;
    spend: string;
    /** What it did last, and how long ago. */
    last: { what: string; ago: string } | null;
    /** Fleet's last take on it. */
    fleet_last_action: string | null;
  }>;
  decisions: Array<{
    kind: string;
    /** The title of its session; null when the panel doesn't list it. */
    title: string | null;
    text: string;
  }>;
  /** The sessions open in another app right now, for Fleet to know about,
   *  read-only: never among `sessions` or in the counts. Left out when there
   *  is none. */
  elsewhere?: SessionElsewhere[];
}

/** Fleet meta-chat — ask Fleet brain a question with the fleet as context.
 *  Stateless; the caller gathers the context client-side (session titles +
 *  statuses + recent activity). */
export async function askFleet(
  opts: { question: string; fleetContext: FleetAskContext; sessionId?: string | null },
): Promise<FleetChatResult> {
  const res = await apiFetch(`${API_BASE}/fleet/chat`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      session_id: opts.sessionId ?? "",
      question: opts.question,
      fleet_context: opts.fleetContext,
    }),
  });
  if (!res.ok) {
    throw new Error(`Fleet chat failed: ${res.status}`);
  }
  return res.json();
}

/* ── Fleet orchestration bridge ──────────────────────────────────
   Plan a goal across existing agents, fire an approved batch, poll it. */

/** One planned (or approved) routing: a task for a specific existing agent. */
export interface PlanDispatch {
  target_id: string;
  task: string;
}

/** A dispatch inside a running delegation batch. */
export interface BatchDispatch {
  target_id: string;
  target_title: string;
  status: "queued" | "running" | "done" | "failed";
  summary: string;
  error: string;
}

export interface FleetBatch {
  batch_id: string;
  done: boolean;
  dispatches: BatchDispatch[];
}

/** Ask Fleet brain to route a goal across the user's existing agents.
 *  Side-effect-free — nothing is dispatched until the user approves. */
export async function planFleet(goal: string): Promise<{ dispatches: PlanDispatch[]; summary: string }> {
  const res = await apiFetch(`${API_BASE}/fleet/plan`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ goal }),
  });
  if (!res.ok) throw new Error(`Fleet plan failed: ${res.status}`);
  return res.json();
}

/** Fire a planned set of dispatches as one batch; returns its initial state.
 *  `approved` marks the user's own "Dispatch all" click. Without it (the
 *  hub's auto mode, which fires the plan unseen) the backend runs the batch
 *  as the Staff Agent's and clamps it against the Staff Agent's mode: the
 *  plan is built from titles and folders agents chose. */
export async function delegateFleet(
  dispatches: PlanDispatch[],
  opts: { approved?: boolean; goal?: string } = {},
): Promise<{ batch_id: string; dispatches: BatchDispatch[] }> {
  const res = await apiFetch(`${API_BASE}/fleet/delegate`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    // `goal`: the user's request the batch serves, which its agents are told
    // and Fleet answers once they all report back.
    body: JSON.stringify({ dispatches, approved: !!opts.approved, ...(opts.goal ? { goal: opts.goal } : {}) }),
  });
  if (!res.ok) throw new Error(`Fleet delegate failed: ${res.status}`);
  return res.json();
}

/** Poll a delegation batch's per-dispatch progress. */
export async function getFleetBatch(batchId: string): Promise<FleetBatch> {
  const res = await apiFetch(`${API_BASE}/fleet/delegate/${batchId}`);
  if (!res.ok) throw new Error(`Fleet batch fetch failed: ${res.status}`);
  return res.json();
}

/** A row of Fleet's personal memory about the user. */
export interface UserMemory {
  id: string;
  user_id: string;
  kind: string;
  title: string;
  content: string;
  importance: number;
  source: "explicit" | "auto";
  created_at: string;
  updated_at: string | null;
}

export async function listUserMemory(limit = 200): Promise<UserMemory[]> {
  const res = await apiFetch(`${API_BASE}/user/memory?limit=${limit}`);
  if (!res.ok) throw new Error(`List memory failed: ${res.status}`);
  return res.json();
}

export async function createUserMemory(
  m: { title: string; content: string; kind?: string; importance?: number },
): Promise<UserMemory> {
  const res = await apiFetch(`${API_BASE}/user/memory`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(m),
  });
  if (!res.ok) throw new Error((await res.text()) || `Create memory failed: ${res.status}`);
  return res.json();
}

export async function updateUserMemory(
  id: string,
  patch: { title?: string; content?: string; kind?: string; importance?: number },
): Promise<UserMemory> {
  const res = await apiFetch(`${API_BASE}/user/memory/${id}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch),
  });
  if (!res.ok) throw new Error(`Update memory failed: ${res.status}`);
  return res.json();
}

export async function deleteUserMemory(id: string): Promise<void> {
  const res = await apiFetch(`${API_BASE}/user/memory/${id}`, { method: "DELETE" });
  if (!res.ok) throw new Error(`Delete memory failed: ${res.status}`);
}

export async function analyzeFleetResponse(
  opts: {
    priorPrompt: string;
    agentText: string;
    projectPath?: string | null;
    /** Owning session — attributes the analyze meta-cost to its budget. */
    sessionId?: string | null;
  },
): Promise<FleetAnalyzeResult> {
  const res = await apiFetch(`${API_BASE}/fleet/analyze`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      session_id: opts.sessionId ?? "",
      prior_prompt: opts.priorPrompt,
      agent_text: opts.agentText,
      project_path: opts.projectPath ?? null,
    }),
  });
  if (!res.ok) {
    throw new Error(`Fleet analyze failed: ${res.status}`);
  }
  return res.json();
}
