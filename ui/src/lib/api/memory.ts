/** Per-session memory notes (the Memories view): list, add, edit, delete. */
import { API_BASE, apiFetch } from "./client";

/** Curated knowledge item — persisted in `session_memory`. The
 *  `from_other_session` flag means this item was saved during a prior
 *  session on the same project (cross-session per-project recall). */
export interface SessionMemoryItem {
  id: string;
  title: string;
  content: string;
  kind: string;
  created_at: string;
  created_by: string;
  from_other_session?: boolean;
}

/** Memory items for this session AND its project (cross-session recall). */
export async function fetchSessionMemory(sessionId: string): Promise<SessionMemoryItem[]> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/memory`);
  if (!res.ok) throw new Error("Failed to fetch session memory");
  return res.json();
}

/** Save a curated memory item for this session (and project). */
export async function createSessionMemory(
  sessionId: string,
  body: { title: string; content: string; kind?: string },
): Promise<SessionMemoryItem> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/memory`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(`Save memory failed: ${detail || res.statusText}`);
  }
  return res.json();
}

/** Update a memory item — patches only provided fields. */
export async function updateSessionMemory(
  sessionId: string,
  itemId: string,
  patch: { title?: string; content?: string; kind?: string },
): Promise<SessionMemoryItem> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/memory/${itemId}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(patch),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(`Update memory failed: ${detail || res.statusText}`);
  }
  return res.json();
}

/** Remove a memory item by id. */
export async function deleteSessionMemory(sessionId: string, itemId: string): Promise<void> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/memory/${itemId}`, {
    method: "DELETE",
  });
  if (!res.ok) throw new Error("Failed to delete memory item");
}
