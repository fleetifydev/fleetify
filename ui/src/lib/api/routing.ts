/** Routing: the model each routing role uses, and the routing summary shown in the Fleet panel. */
import { API_BASE, apiFetch } from "./client";

/** The routing model the user set per routing service: Requesty's routing
 *  policy (`policy/<name>`), a LiteLLM proxy's auto router, OpenRouter's
 *  router. Kept by the backend (`routing_models`). */
export async function getRoutingModels(): Promise<Record<string, string>> {
  const res = await apiFetch(`${API_BASE}/routing/models`);
  if (!res.ok) throw new Error("Failed to load routing models");
  const data = (await res.json()) as { models?: Record<string, string> };
  return data.models ?? {};
}

/** Set (or, empty, clear) one routing service's routing model. */
export async function setRoutingModel(router: string, model: string): Promise<void> {
  const res = await apiFetch(`${API_BASE}/routing/models`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ router, model }),
  });
  if (!res.ok) throw new Error((await res.text().catch(() => "")) || "Failed to save the routing model");
}

// ── Routing summary (Fleet right sidebar Router section) ──────

export interface RoutingDecisionInfo {
  ts: number; // epoch seconds
  agent: string;
  model: string;
  source: string; // "builtin" | "notdiamond" | "weave"
  fallback_used: boolean;
  task_flow: "chat" | "dispatch";
}

export interface RoutingSummary {
  enabled: boolean;
  active_decision_router: { id: string; display_name: string };
  active_proxy_gateway: { id: string; display_name: string };
  totals_24h: {
    decisions: number;
    fallbacks: number;
    avg_latency_ms: number;
    last_decision_ts: number | null;
  };
  last_decision: RoutingDecisionInfo | null;
  recent: RoutingDecisionInfo[];
  routed_session_ids: string[];
}

/** Null on any failure — the Router section hides rather than erroring. */
export async function fetchRoutingSummary(): Promise<RoutingSummary | null> {
  try {
    const res = await apiFetch(`${API_BASE}/routing/summary`);
    if (!res.ok) return null;
    return (await res.json()) as RoutingSummary;
  } catch {
    return null;
  }
}
