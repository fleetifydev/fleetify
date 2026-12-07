/**
 * How the renderer reaches the backend: `apiFetch` for routes that check who
 * is signed in (bearer token, one refresh-and-retry, sign-out on a second
 * 401) and `backendFetch` for routes that only need the per-run API token.
 * Also `clearToken` (sign-out cleanup of fleet:* storage) and the shared
 * error-message reader.
 */
import { withApiToken } from "@/lib/api-token";

export const API_BASE = "/api";

// ── Auth helpers ──────────────────────────────────────────────
/** Keys that survive clearToken — they belong to the *machine*, not the
 *  current sign-in. Wiping them on sign-out forces the next user to redo
 *  onboarding even though they already completed it once on this device. */
const PERSISTENT_KEYS = new Set<string>([
  "fleet:setup-done", // chat-style onboarding completion (one-time per device)
  // The GitHub plugin was added once: removing it stays effective (lib/github-connection).
  "fleet:github-plugin-added",
]);

export function clearToken(): void {
  // Wipes fleet:* localStorage EXCEPT keys in PERSISTENT_KEYS. Does NOT
  // call signOut — callers that want a full sign-out should `await
  // window.fleetify.signOut()` first.
  try {
    const keys: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k && k.startsWith("fleet:") && !PERSISTENT_KEYS.has(k)) keys.push(k);
    }
    keys.forEach(k => localStorage.removeItem(k));
  } catch { /* fall through */ }
  localStorage.removeItem("fleet:onboarded");
  localStorage.removeItem("fleet:user");
}

async function authHeaders(): Promise<Record<string, string>> {
  const t = await window.fleetify?.getAccessToken();
  return t?.token ? { Authorization: `Bearer ${t.token}` } : {};
}

/** Bearer-attached fetch wrapper. Pulls a fresh access_token via
 *  window.fleetify.getAccessToken(); on a 401 it forces a refresh and
 *  retries once. A second 401 ends the session: we sign out via the
 *  main process and dispatch fleet:logout so App.tsx can route back to
 *  the sign-in screen. Exported so other modules (plugin-api, mcp-api,
 *  WorkflowsPage, etc.) share the same retry + sign-out semantics.
 *  Every request also carries the backend's per-run API token. */
export async function apiFetch(input: RequestInfo, init?: RequestInit): Promise<Response> {
  const send = async () => {
    const withToken = await withApiToken(init);
    const headers = new Headers(withToken.headers);
    for (const [name, value] of Object.entries(await authHeaders())) headers.set(name, value);
    return fetch(input, { ...withToken, headers });
  };
  let res = await send();
  if (res.status === 401) {
    const fresh = await window.fleetify?.getAccessToken({ force: true });
    res = await send();
    if (res.status === 401) {
      // No token after a forced refresh can mean the sign-in server is
      // out of reach (offline, asleep): the saved sign-in is still good
      // then and must survive. Ask the shell, which keeps it when the
      // server was unreachable and drops it when the server refused it.
      if (!fresh?.token) {
        const state = await window.fleetify?.getState?.();
        if (state?.transient) throw new Error("Can't reach the sign-in server");
      }
      await window.fleetify?.signOut();
      window.dispatchEvent(new Event("fleet:logout"));
      throw new Error("Session expired");
    }
  }
  return res;
}

/** A backend request that needs only the per-run API token: routes that
 *  take no access token (the workspace file API, the folder picker, the
 *  agent scan, …). No JWT, so no refresh-and-retry and no sign-out on a
 *  401; use `apiFetch` for the routes that check who is signed in. */
export async function backendFetch(input: string, init?: RequestInit): Promise<Response> {
  return fetch(input, await withApiToken(init));
}

/** Read a backend error body.
 *
 *  `ApiError::BadRequest` renders a **plain-text** body, not a
 *  `{detail}` envelope, so `res.json()` throws and the reason gets swallowed
 *  into a generic "(400)". Try JSON first (some handlers do return an
 *  envelope), then fall back to the raw text. */
export async function errorDetail(res: Response, fallback: string): Promise<string> {
  const raw = await res.text().catch(() => "");
  if (raw) {
    try {
      const parsed = JSON.parse(raw) as { detail?: string };
      if (parsed?.detail) return parsed.detail;
    } catch {
      // Not JSON — the plain-text body IS the message.
    }
    const trimmed = raw.trim();
    if (trimmed) return trimmed;
  }
  return fallback;
}

// ── Auth API ─────────────────────────────────────────────────
export interface AuthUser { id: string; name: string; email: string }
