/** Sessions recorded by the CLIs themselves (Claude Code and Codex history), for import and the History chip. */
import { API_BASE, apiFetch } from "./client";

export async function fetchClaudeHistory(sessionId: string): Promise<unknown[]> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/claude-history`);
  if (!res.ok) return [];
  return res.json();
}

export interface ClaudeSession {
  session_id: string;
  summary: string;
  updated_at: string;
  /** Friendly label of the Claude account this transcript belongs to —
   *  `"System"` for `~/.claude`, the dir name (e.g. `".claude-2"`) for
   *  siblings. Backend populates it for the multi-account scan; older
   *  builds omit the field. */
  account_label?: string;
  /** Original filesystem path the conversation was held in — shown as a
   *  folder badge under each row so the user knows which project a session
   *  belongs to without having to click into it. */
  project_path?: string;
}

/** Resume-from-Claude history. With no `projectPath`, the backend returns
 *  EVERY conversation across EVERY signed-in Claude account (the global
 *  history the user expects from the toolbar History chip); with a path, it
 *  filters to that project (legacy single-project behaviour). */
export async function fetchClaudeSessions(projectPath?: string): Promise<ClaudeSession[]> {
  const q = projectPath ? `?path=${encodeURIComponent(projectPath)}` : "";
  const res = await apiFetch(`${API_BASE}/claude-sessions${q}`);
  if (!res.ok) return [];
  return res.json();
}

export async function fetchCodexSessions(projectPath: string): Promise<ClaudeSession[]> {
  const res = await apiFetch(`${API_BASE}/codex-sessions?path=${encodeURIComponent(projectPath)}`);
  if (!res.ok) return [];
  return res.json();
}
