/** Account-level reads and settings: per-provider auth rows, bulk session stats, the budget limit, and the native folder picker. */
import { API_BASE, apiFetch, backendFetch } from "./client";

/** Each agent account's sign-in, read from its own CLI before any session runs (`routers/usage.rs`). */
export interface AccountAuthRow {
  provider: string; provider_id: string; account: string; label: string; is_default: boolean; known: boolean;
  auth: { logged_in: boolean; billing: "subscription" | "api" | null; plan: string | null; method: string | null; org: string | null } | null;
}
export async function fetchAccountAuth(): Promise<AccountAuthRow[]> {
  const res = await apiFetch(`${API_BASE}/usage/accounts`);
  if (!res.ok) return [];
  const body = await res.json().catch(() => ({}));
  return Array.isArray(body?.accounts) ? body.accounts : [];
}

export async function fetchBulkStats(): Promise<Record<string, { message_count: number; total_cost_usd: number; input_tokens: number; output_tokens: number; cache_tokens: number }>> {
  const res = await apiFetch(`${API_BASE}/sessions/stats/bulk`);
  if (!res.ok) return {};
  return res.json();
}

export async function pickFolder(initial?: string): Promise<string> {
  const qs = initial ? `?initial=${encodeURIComponent(initial)}` : "";
  const res = await backendFetch(`${API_BASE}/fs/pick${qs}`);
  if (!res.ok) throw new Error("Failed to open folder picker");
  const data = (await res.json()) as { path: string };
  return data.path;
}

export async function setBudgetLimit(sessionId: string, limit: number | null): Promise<void> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/budget`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ budget_limit: limit }),
  });
  if (!res.ok) throw new Error("Failed to set budget limit");
}
