/** GitHub repositories for the Git source tab: list the user's repos, clone, list remote branches, check access. */
import { API_BASE, apiFetch } from "./client";

/** A single GitHub repository entry from `gh repo list`. */
export interface GhRepo {
  nameWithOwner: string;
  description: string | null;
  url: string;
  sshUrl: string;
  isPrivate: boolean;
  updatedAt: string;
}

/** Resolver result for the Git source tab: which credential served the
 *  list, or that GitHub isn't connected at all. Backed by the shell IPC
 *  `github.listRepos` (gh-first → OAuth → NOT_CONNECTED). Enumerating a
 *  user's repos needs GitHub auth; cloning by URL does not — so this
 *  gates only the browse list, never the URL input. */
export type ReposResult =
  | { connected: true; source: "gh" | "oauth"; repos: GhRepo[] }
  | { connected: false; error?: string };

export async function listReposResolved(): Promise<ReposResult> {
  const gh = (window as unknown as {
    electronAPI?: { github?: { listRepos?: () => Promise<
      | { ok: true; source: "gh" | "oauth"; repos: GhRepo[] }
      | { ok: false; code: string; error?: string }
    > } };
  }).electronAPI?.github?.listRepos;
  if (!gh) return { connected: false };
  const r = await gh();
  if (r.ok) return { connected: true, source: r.source, repos: r.repos };
  if (r.code === "NOT_CONNECTED") return { connected: false };
  return { connected: false, error: r.error || r.code };
}

/** Clone (or fetch) a git URL under ~/.fleetify/clones/<repo>/.
 *  Used by the toolbar's source picker — once the clone lands, the
 *  caller PATCHes session.project_path to the returned absolute path
 *  and the existing ensure_worktree flow takes over. */
export async function cloneRepository(
  url: string,
  branch?: string,
): Promise<{ path: string; branch: string }> {
  const res = await apiFetch(`${API_BASE}/git/clone`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url, branch }),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail || `Clone failed: ${res.statusText}`);
  }
  return res.json();
}

/** Verify that a git URL is reachable as a remote, without cloning.
 *  Backed by `git ls-remote` with `GIT_TERMINAL_PROMPT=0`. Resolves with
 *  `{ ok: true }` when reachable; throws an `Error` whose message carries
 *  git's stderr when the remote is unreachable / unauthorised / wrong
 *  URL. Auth flows through the system credential helper exactly like
 *  `cloneRepository`. */
/** List a remote's branches + default branch WITHOUT cloning (backend
 *  `git ls-remote`, same GitHub-token auth as the clone). Feeds the
 *  composer's branch chip while the clone is still deferred. */
export async function listRemoteBranches(
  url: string,
): Promise<{ default_branch: string | null; branches: string[] }> {
  const res = await apiFetch(`${API_BASE}/git/branches`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url }),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail || `Branch list failed: ${res.statusText}`);
  }
  return res.json();
}

export async function checkRepoAccessible(url: string): Promise<{ ok: true }> {
  const res = await apiFetch(`${API_BASE}/git/check`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url }),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail || `Check failed: ${res.statusText}`);
  }
  return res.json();
}
