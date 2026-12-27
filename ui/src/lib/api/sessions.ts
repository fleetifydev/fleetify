/**
 * Sessions: list, create, spawn, update, archive, delete, fork, stop,
 * restart and reset; their stored messages; per-session rules; the
 * worktree "next round".
 */
import { API_BASE, apiFetch, errorDetail } from "./client";

export async function fetchSessions() {
  const res = await apiFetch(`${API_BASE}/sessions`);
  if (!res.ok) throw new Error("Failed to fetch sessions");
  return res.json();
}

export async function createSession(data: {
  title: string;
  project_path?: string;
  tool?: string;
  notes?: string;
  model_name?: string;
  permission_mode?: string;
  session_mode?: string;
  claude_session_id?: string;
  /** Built-in template id (e.g. "reverse_engineering"). When set, the
   *  backend resolves the template's specialised system prompt and MCP
   *  tools for this session. Unknown ids are ignored server-side. */
  agent_template?: string;
  /** Whether the backend should carve a fleet/<slug>-<id> worktree
   *  for this session. Default true (Conductor parity). The toolbar's
   *  Worktree chip toggles this; setting false makes the agent run
   *  directly inside project_path. */
  use_worktree?: boolean;
  /** Which provider/agent account this session uses. Omitted ⇒ the System
   *  account (real HOME for CLI / default labeled key for HTTP). */
  account_id?: string;
  /** Reasoning effort the session starts at (low … max … ultra_code).
   *  Defaulted from the user's last-used session so they don't re-pick. */
  effort?: string;
  /** Git-mode branch pick: with `use_worktree` on, the carved worktree
   *  checks out THIS branch instead of an auto fleet/… one. */
  base_branch?: string;
  /** Where the agent runs. Orthogonal to the source above: `docker-run`
   *  composes with a Git worktree (the container bind-mounts the host
   *  checkout), `docker-attach` does not (the files live inside a
   *  container we did not create). `ssh` runs the agent on the saved
   *  server `remote_connection_id`, in `remote_workdir` there. Omitted ⇒
   *  `host`. */
  exec_mode?: "host" | "docker-attach" | "docker-run" | "ssh";
  remote_connection_id?: string;
  remote_workdir?: string;
  /** Attach target. Required for `docker-attach`; for `docker-run` the
   *  backend fills it in when it provisions. */
  container_id?: string;
  container_workdir?: string;
  /** Image to provision from, for `docker-run`. */
  container_image?: string;
  /** Opt in to mounting this provider's own credential directory into the
   *  container. Off by default — it carries a host login across the
   *  boundary, so it is always the user's explicit choice. */
  container_mount_credentials?: boolean;
  /** Recipe for `docker-run`: `image` (default), `dockerfile` (build
   *  `container_file` with the project as context) or `compose`
   *  (`docker compose up` on `container_file`, agent in
   *  `container_service`). */
  container_source?: "image" | "dockerfile" | "compose";
  container_file?: string;
  container_service?: string;
}) {
  const res = await apiFetch(`${API_BASE}/sessions`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(data),
  });
  if (!res.ok) {
    // Bubble up the backend's real message (e.g. "Project path does not exist
    // or is not a directory") so the UI can show *why* instead of a generic
    // failure that ends up swallowed as "nothing happened".
    const detail = await res.text().catch(() => "");
    throw new Error(detail?.trim() || `Failed to create session (${res.status})`);
  }
  return res.json();
}

/** Create a session from an edited SpawnSpec (the inline Spawn Form card's
 *  "Create"). POSTs the canonical spec to /api/sessions/spawn. */
export async function spawnSession(spec: import("@/types/chat").SpawnSpecDraft) {
  const res = await apiFetch(`${API_BASE}/sessions/spawn`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(spec),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail?.trim() || `Failed to spawn agent (${res.status})`);
  }
  return res.json();
}

export async function deleteSession(id: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}`, { method: "DELETE" });
  if (!res.ok) throw new Error("Failed to delete session");
  return res.json();
}

/** Purge zombie draft session rows ("New chat" or blank title, no
 *  project_path, zero messages) for the current user. Idempotent. */
export async function deleteEmptyDrafts(): Promise<{ deleted: number; ids: string[] }> {
  const res = await apiFetch(`${API_BASE}/sessions/empty-drafts`, { method: "DELETE" });
  if (!res.ok) return { deleted: 0, ids: [] };
  return res.json();
}

export async function archiveSession(id: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/archive`, { method: "POST" });
  if (!res.ok) throw new Error("Failed to archive session");
  return res.json();
}

export async function clearSessionMessages(id: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/messages`, { method: "DELETE" });
  if (!res.ok) throw new Error("Failed to clear messages");
  return res.json();
}

export async function updateSession(
  id: string,
  // Open-ended PATCH body — the backend already accepts every
  // session field that's safe to mutate (project_path,
  // permission_mode, tool, etc.); the type was over-narrow and
  // forced casts at every call site. We keep the well-known
  // fields enumerated for autocomplete and accept additional
  // string/number/null entries for the rest.
  data: {
    title?: string;
    group_path?: string;
    notes?: string;
    model_name?: string;
    project_path?: string;
    permission_mode?: string;
    tool?: string;
    effort?: string;
    account_id?: string | null;
    sandbox?: string | null;
    tool_overrides?: string | null;
    /** Where the agent runs. `ssh` with both remote fields moves the
     *  session onto a server (or to another server or folder there);
     *  another mode moves it off. */
    exec_mode?: "host" | "docker-attach" | "docker-run" | "ssh";
    remote_connection_id?: string | null;
    remote_workdir?: string | null;
  },
) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(data),
  });
  // The backend's reason, such as a title it refuses, reaches the caller.
  if (!res.ok) throw new Error(await errorDetail(res, "Failed to update session"));
  return res.json();
}

/** Advance a worktree session to its next round (server carves the new
 *  worktree, repoints the session, tears down the old one). Returns the
 *  updated session + the branch that was removed (for remote cleanup). */
export async function sessionNextRoundWorktree(id: string, base?: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/worktree/next-round`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(base ? { base } : {}),
  });
  if (!res.ok) throw new Error("Failed to start next round");
  return res.json() as Promise<{ ok: boolean; session?: import("@/types/session").Session; removedBranch?: string }>;
}

/** Fetch the session's per-session rules text (empty string when none). The
 *  rules are materialized into the session's working-dir rule file so the CLI
 *  reads them automatically — this just returns the stored source text. */
export async function getSessionRules(sessionId: string): Promise<string> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/rules`);
  if (!res.ok) throw new Error("Failed to load session rules");
  const data = (await res.json()) as { rules?: string };
  return data.rules ?? "";
}

/** Set (or clear, with an empty string) the session's rules. The backend
 *  persists the text and re-materializes the marked block into the session's
 *  working-dir rule file for its provider. */
export async function setSessionRules(sessionId: string, rules: string): Promise<string> {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/rules`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ rules }),
  });
  if (!res.ok) throw new Error("Failed to save session rules");
  const data = (await res.json()) as { rules?: string };
  return data.rules ?? "";
}

export async function forkSession(sessionId: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${sessionId}/fork`, { method: "POST" });
  if (!res.ok) throw new Error("Failed to fork session");
  return res.json();
}

/** Cursor-paginated message fetch.
 *
 *   • Default: latest 50 messages (no `before`).
 *   • Older pages: pass `before=<oldest-timestamp-currently-in-store>`
 *     to get the previous 50. Returned in chronological order so the
 *     caller can prepend directly.
 *   • `beforeId`, the id of that oldest message, pages back by position
 *     instead: messages that share its timestamp and were stored before
 *     it come too, where `before` alone skips them. A local session's
 *     history reads it; another backend's goes by `before`.
 *
 *  The previous unpaginated endpoint loaded *every* historical message
 *  on session open — for long-running agents that's hundreds of
 *  messages going through markdown parsing on every store update.
 *  Lazy loading slashes the initial render cost. */
export async function fetchMessages(
  sessionId: string,
  opts?: { limit?: number; before?: string; beforeId?: string },
) {
  const params = new URLSearchParams();
  if (opts?.limit) params.set("limit", String(opts.limit));
  if (opts?.before) params.set("before", opts.before);
  if (opts?.beforeId) params.set("before_id", opts.beforeId);
  const qs = params.toString();
  const url = `${API_BASE}/sessions/${sessionId}/messages${qs ? `?${qs}` : ""}`;
  const res = await apiFetch(url);
  if (!res.ok) throw new Error("Failed to fetch messages");
  return res.json();
}

export async function stopSession(id: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/stop`, { method: "POST" });
  if (!res.ok) throw new Error("Failed to stop session");
  return res.json();
}

export async function restartSession(id: string) {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/restart`, { method: "POST" });
  if (!res.ok) throw new Error("Failed to restart session");
  return res.json();
}

/** Harder unstick than restart — clears the Claude resume id so the
 *  next send starts a brand-new Claude conversation. Use when the
 *  bridge is logging "No conversation found with session ID …".
 *  Local DB history is untouched; only the Claude-side cursor is
 *  dropped. */
export async function resetSession(id: string): Promise<{ ok: boolean; status: string; claude_session_id: string | null }> {
  const res = await apiFetch(`${API_BASE}/sessions/${id}/reset`, { method: "POST" });
  if (!res.ok) throw new Error("Failed to reset session");
  return res.json();
}
