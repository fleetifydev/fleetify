/** What a session has done: its detail card, activity feed and touched files, plus file search in its project. */
import type { SessionMemoryItem } from "./memory";
import { API_BASE, apiFetch } from "./client";

/** One row from the auto-captured activity ledger. Backend writes one
 *  per tool_end event; UI groups + filters by `kind`. */
export interface SessionActivityItem {
  id: string;
  kind: string;  // 'file_edit' | 'file_read' | 'command' | 'web_fetch' | 'todo' | 'plan' | 'error' | 'tool' | 'note'
  summary: string;
  ts: string;
  payload?: { tool?: string; duration_ms?: number; output?: string; error?: boolean; status?: string; activeForm?: string };
}

/** Aggregated file usage — derived from session_activity rows of kind
 *  file_edit / file_read, deduped by path. */
export interface SessionFileEntry {
  path: string;
  edits: number;
  reads: number;
  last_ts: string | null;
}

export interface SessionDetail {
  session_id: string;
  message_count: number;
  total_cost_usd: number;
  model: string | null;
  created_at: string | null;
  permission_mode: string | null;
  project_path: string | null;
  /** Count of assistant replies — what the chat-input popover
   *  shows as "Turns". Distinct from message_count, which counts
   *  every row including user prompts. */
  assistant_turns?: number;
  tokens: { input: number; output: number; cache_read: number; cache_write: number; last_input: number; last_cache_read: number };
  tools: Record<string, number>;
  todos: Array<{ content: string; status: string; activeForm?: string }>;
  /** SessionMemoryItem objects now (was string[] before — both shapes
   *  accepted client-side during migration). */
  memory_items: SessionMemoryItem[] | string[];
  plans: Array<{ name: string; file: string; from_other_session?: boolean }>;
}

export async function fetchSessionDetail(sessionId: string): Promise<SessionDetail> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/detail`);
  if (!res.ok) throw new Error("Failed to fetch session detail");
  return res.json();
}

/** Recent activity ledger entries (newest first). Optional kind filter
 *  matches one of: file_edit / file_read / command / web_fetch / todo /
 *  plan / error / tool / note. */
export async function fetchSessionActivity(
  sessionId: string,
  opts?: { kind?: string; limit?: number },
): Promise<SessionActivityItem[]> {
  const params = new URLSearchParams();
  if (opts?.kind) params.set("kind", opts.kind);
  if (opts?.limit) params.set("limit", String(opts.limit));
  const q = params.toString();
  const res = await apiFetch(
    `${API_BASE}/sessions/${sessionId}/activity${q ? "?" + q : ""}`,
  );
  if (!res.ok) throw new Error("Failed to fetch session activity");
  return res.json();
}

/** Unique files this session has read or written, with counts and
 *  last-touched timestamp. */
export async function fetchSessionFiles(sessionId: string): Promise<SessionFileEntry[]> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/files`);
  if (!res.ok) throw new Error("Failed to fetch session files");
  return res.json();
}

export interface FileSearchEntry {
  name: string;
  path: string;
  relative: string;
  type: "file" | "folder";
}

/** `session` is set only for a session that runs on a server: the backend
 *  then searches `root` on that server. */
export async function searchProjectFiles(
  root: string,
  q: string,
  limit = 50,
  session?: string,
): Promise<FileSearchEntry[]> {
  const qs = new URLSearchParams({ root, q, limit: String(limit) });
  if (session) qs.set("session", session);
  const res = await apiFetch(`${API_BASE}/fs/search?${qs.toString()}`);
  if (!res.ok) return [];
  return res.json();
}
