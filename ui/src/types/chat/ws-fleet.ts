/** WebSocket frames for Fleet's work across sessions: dispatches, agent reports, stops and restarts, the spawn form. */
import type { SpawnGap, SpawnSpecDraft } from "./messages";

/** Server push that delivers a spawn form/result into the staff transcript. */
export interface WSSpawnForm {
  type: "spawn_form";
  session_id: string;
  request_id: string;
  draft: SpawnSpecDraft;
  gaps: SpawnGap[];
  status: "pending" | "creating" | "created" | "cancelled" | "failed";
  created_session_id?: string;
  title?: string;
  error?: string;
  clamp_refused?: boolean;
}

/** Fleet's follow-up turn with the agent histories it asked for
 *  (`[[READ_AGENT:…]]`) starts: the exchange is still streaming. */
export interface WSAgentContextInjected {
  type: "agent_context_injected";
  session_ids: string[];
  continues?: boolean;
}

/** Every agent the session gave work to for one request is done: the
 *  backend starts the session's turn with their reports itself. */
export interface WSAgentResultsInjected {
  type: "agent_results_injected";
  /** How many reports the turn hands over. */
  count: number;
  /** The request they answer, when the backend has it. */
  request?: string | null;
}

/** Another agent sent this session a message with its `send_message` tool,
 *  and the backend starts the session's turn with it. */
export interface WSAgentMessageInjected {
  type: "agent_message_injected";
  /** The id the message is stored under. */
  message_id: string;
  /** The message as stored, marker and sender line included. */
  text: string;
}

export interface WSDispatchAck {
  type: "dispatch_ack";
  target_id: string;
  task: string;
  success: boolean;
  message: string;
  /** True for the MCP `dispatch_to_agent` path: the chat already shows a
   *  "Dispatched: …" tool row, so the renderer creates the Tasks/Agent-pane
   *  sub-agent card WITHOUT adding a duplicate "Dispatching…" chat bubble. */
  tool_card?: boolean;
}

export interface WSDispatchResult {
  type: "dispatch_result";
  target_id: string;
  /** Target agent's title (was looked up via app-store on the live event;
   *  backend now includes it so the card renders correctly even before
   *  the sessions list has hydrated). */
  target_name?: string;
  /** Absolute path of the target agent's working folder. */
  project_path?: string;
  task: string;
  success: boolean;
  summary: string;
  artifacts?: Array<{
    artifact_id: string;
    artifact_type: "code" | "file" | "data" | "report" | "image";
    name: string;
    content: string;
    language?: string;
    size_bytes?: number;
    created_by?: string;
    agent_name?: string;
  }>;
}

export interface WSDispatchIncoming {
  type: "dispatch_incoming";
  text: string;
  timestamp?: string;
}

/** Live mirror of a target agent's stream while a dispatch is in flight.
 *  Backend filters to the high-signal event kinds — text/thinking deltas,
 *  tool starts/ends, errors — so the staff chat can render a glance
 *  preview under the dispatch_pending card without leaving the Fleet view. */
export interface WSDispatchStream {
  type: "dispatch_stream";
  target_id: string;
  kind: "message_delta" | "thinking" | "tool_start" | "tool_end" | "error" | "cost";
  text?: string;
  tool_name?: string;
  tool_id?: string;
  is_error?: boolean;
  error?: string;
  /** Sub-agent tool stdout/result, forwarded on `tool_end` so the parent's
   *  dispatched tool cards show output, not just the command. */
  output?: string;
  /** Sub-agent per-turn token usage, forwarded on `kind:"cost"`; the Tasks
   *  card accumulates these into a live token total. */
  total_tokens?: number;
}

/** Lifecycle status update from the backend dispatch handler. Fires on
 *  three transitions:
 *    "received"  — task accepted, target was already idle/running
 *    "starting"  — target was stopped/error/idle, auto-waking up
 *    "running"   — bridge yielded its first stream event
 *  The pending card reads `phase` to render a status badge so the
 *  user can tell which stage the dispatch is in instead of staring at
 *  a silent spinner during the 2-5s bridge boot window. */
export interface WSDispatchProgress {
  type: "dispatch_progress";
  target_id: string;
  agent_name: string;
  phase: "received" | "starting" | "running";
  /** True when the backend had to auto-wake a stopped/error agent. */
  auto_woken?: boolean;
}

export interface WSDispatchPermissionRequest {
  type: "dispatch_permission_request";
  request_id: string;
  agent_id: string;
  agent_name: string;
  tool_name: string;
  command: string;
}

export interface WSDispatchPermissionResolved {
  type: "dispatch_permission_resolved";
  request_id: string;
  approved: boolean;
}

export interface WSAgentReport {
  type: "agent_report";
  agent_id: string;
  agent_name: string;
  message: string;
  level: "info" | "warn" | "error";
}

export interface WSAgentStopped {
  type: "agent_stopped";
  target_id: string;
  name: string;
}

export interface WSAgentRestarted {
  type: "agent_restarted";
  target_id: string;
  name: string;
}
