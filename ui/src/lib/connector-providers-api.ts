import { apiFetch } from "./api";

/** The built-in connector providers: one sign-in each, through Fleetify's
 *  own OAuth client for the vendor (backend `/api/mcp/providers/{id}`). */
export type ProviderId = "google" | "asana" | "slack";

export interface ProviderStatus {
  connected: boolean;
  /** The ids of the provider's services that are connected. */
  services: string[];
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

export async function getProviderStatus(id: ProviderId): Promise<ProviderStatus> {
  return json<ProviderStatus>(await apiFetch(`/api/mcp/providers/${id}`));
}

/** Start `id`'s sign-in for `services`: the URL to open in the browser. */
export async function connectProvider(id: ProviderId, services: string[]): Promise<string> {
  const r = await json<{ ok: boolean; authorize_url?: string; error?: string }>(
    await apiFetch(`/api/mcp/providers/${id}/connect`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ services }),
    }),
  );
  if (!r.ok || !r.authorize_url) throw new Error(r.error ?? "Couldn't start the sign-in.");
  return r.authorize_url;
}

export async function disconnectProvider(id: ProviderId): Promise<void> {
  await json<{ ok: boolean }>(await apiFetch(`/api/mcp/providers/${id}`, { method: "DELETE" }));
}
