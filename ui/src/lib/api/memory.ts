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

/* ─── The agent's own memory (Claude Code's notes and the instruction files) ─── */
export interface AgentMemoryEntry {
  path: string;
  file: string;
  name: string;
  description: string | null;
  type: string | null;
  body: string;
  /** The note is longer than the pane is sent, so `body` is cut: not to be saved back. */
  truncated?: boolean;
  /** The MEMORY.md of the note's own folder, if it has one. */
  index_path?: string | null;
  modified: number | null;
}
export interface AgentInstructionFile {
  path: string;
  scope: "project" | "user";
  content: string;
  /** The file is longer than the pane is sent, so `content` is cut: not to be saved back. */
  truncated?: boolean;
  modified: number | null;
}
export interface AgentMemory {
  memory_dir: string | null;
  index: { path: string; content: string; truncated?: boolean; modified: number | null } | null;
  entries: AgentMemoryEntry[];
  instructions: AgentInstructionFile[];
}
/** What the agent itself remembers for the session's project, and the CLAUDE.md / AGENTS.md files it reads. */
export async function fetchAgentMemory(sessionId: string): Promise<AgentMemory> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/agent-memory`);
  if (!res.ok) throw new Error("Failed to read the agent's memory");
  return res.json();
}
