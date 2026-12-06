import { apiFetch } from "./api";

/** The Google services one Google sign-in connects. */
export type GoogleServiceId = "gmail" | "calendar" | "drive";

export interface GoogleStatus {
  connected: boolean;
  services: GoogleServiceId[];
}

async function json<T>(res: Response): Promise<T> {
  const text = await res.text();
  const data = text ? JSON.parse(text) : null;
  if (!res.ok) {
    const message = (data && (data.detail || data.message || data.error)) || `HTTP ${res.status}`;
    throw new Error(message);
  }
  return data as T;
}

export async function getGoogleStatus(): Promise<GoogleStatus> {
  return json<GoogleStatus>(await apiFetch("/api/mcp/providers/google"));
}

/** Start the Google sign-in for `services`: the URL to open in the browser. */
export async function connectGoogle(services: GoogleServiceId[]): Promise<string> {
  const r = await json<{ ok: boolean; authorize_url?: string; error?: string }>(
    await apiFetch("/api/mcp/providers/google/connect", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ services }),
    }),
  );
  if (!r.ok || !r.authorize_url) throw new Error(r.error ?? "Couldn't start the Google sign-in.");
  return r.authorize_url;
}

export async function disconnectGoogle(): Promise<void> {
  await json<{ ok: boolean }>(await apiFetch("/api/mcp/providers/google", { method: "DELETE" }));
}
