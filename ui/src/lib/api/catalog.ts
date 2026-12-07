/**
 * The model catalog: providers and their models (`/api/models`), the
 * revalidation handshake against the remote catalog, and the models one
 * agent or provider reports it can run.
 */
import type { EffortCapability } from "@/lib/providers-api";
import { API_BASE, apiFetch } from "./client";

// ── Model catalog ──────────────────────────────────────────────
export interface CatalogModel { id: string; label: string; ctx?: string; note?: string }
export interface CatalogProvider { id: string; label: string; models: CatalogModel[] }

/** A model entry from the backend's discovery endpoints
 *  (`/agents/{id}/models`, `/providers/{id}/models`). `id`/`label` are always
 *  present; the richer fields are filled in when the backend resolved the
 *  lineup from the remote catalog (live ACP/CLI probes and the OpenRouter/
 *  Cloudflare proxies only know id+label+ctx, so the rest stay undefined and
 *  the renderer defaults them). */
export interface DiscoveredModel {
  id: string;
  label: string;
  ctx?: string;
  supports_effort?: boolean;
  effort?: EffortCapability;
  group?: string;
  note?: string;
  endpoint?: string;
  /** Backend marks exactly one model per agent/provider lineup as the catalog
   *  default (Task B1). Drives default-model resolution in the renderer. */
  default?: boolean;
  /** Catalog availability. `false` ⇒ retired: hidden from the picker and
   *  rejected at send. Absent/`true` ⇒ selectable. */
  active?: boolean;
  /** Picker sort weight from the catalog. Higher floats the model toward the
   *  top of its provider's list; ties keep catalog order. Absent ⇒ 0. */
  priority?: number;
}
export async function listModels(): Promise<{ providers: CatalogProvider[] }> {
  const res = await apiFetch(`${API_BASE}/models`);
  if (!res.ok) {
    // Non-fatal — caller falls back to its hardcoded list so the
    // picker still works while the API is unreachable.
    return { providers: [] };
  }
  return res.json();
}

/** Result of a catalog staleness probe. `changed` is the only bit callers act
 *  on: the served catalog identity moved, the backend cleared its cache, and
 *  any lineup the renderer is holding is stale. */
export type CatalogRevalidation = {
  changed: boolean;
  /** False when the backend's debounce collapsed the call. */
  probed: boolean;
  commit: string | null;
  tag: string | null;
};

const CATALOG_UNCHANGED: CatalogRevalidation = {
  changed: false,
  probed: false,
  commit: null,
  tag: null,
};

/** Ask the backend whether the published model catalog moved.
 *
 *  This is the cheap half of the remote-config split: the catalog PAYLOAD is
 *  immutable and long-cached, while a small POINTER says which payload is
 *  current. Probing the pointer costs a few hundred bytes, so it can run on
 *  natural triggers (window focus, picker open) instead of waiting out the
 *  backend's TTL — which is what actually decides how long a retired model
 *  keeps showing up in the picker.
 *
 *  Never throws: a failed probe reports "unchanged", so an unreachable catalog
 *  leaves the lineup the user already has exactly as it is. */
export async function revalidateCatalog(): Promise<CatalogRevalidation> {
  try {
    const res = await apiFetch(`${API_BASE}/providers/catalog/revalidate`, { method: "POST" });
    if (!res.ok) return CATALOG_UNCHANGED;
    const d = (await res.json()) as Partial<CatalogRevalidation>;
    return {
      changed: d.changed === true,
      probed: d.probed === true,
      commit: typeof d.commit === "string" ? d.commit : null,
      tag: typeof d.tag === "string" ? d.tag : null,
    };
  } catch {
    return CATALOG_UNCHANGED;
  }
}

/** Options for the discovery fetches. `cached`: answer at once with any list
 *  the backend already knows (one an earlier start kept on disk included) and
 *  let it refresh that list behind the answer, instead of waiting for a live
 *  probe. The startup preload asks this way (`lib/startup-models.ts`).
 *  `refresh`: probe the agent now, even when the list the backend cached is
 *  still fresh. Onboarding's sign-in check asks this way. */
export interface DiscoveryOptions { cached?: boolean; refresh?: boolean }

/** Discovered model catalog for a live-model CLI agent (`opencode` / `grok-build` /
 *  `github-copilot` / `hermes`), sourced at runtime by the backend (OpenCode via
 *  `opencode models`, Grok via a short ACP `session/new` probe, Hermes via its
 *  inventory). Returns the full real list with ids that match what the bridge
 *  applies, plus `current` — the agent's configured/active model id (Hermes
 *  only; `null` otherwise), used to resolve & self-heal the `"default"`
 *  placeholder. An empty `models` array is the documented "discovery
 *  unavailable" signal (agent not installed / not logged in) — the caller then
 *  keeps its static CLI_MODELS fallback, so this is intentionally non-fatal and
 *  never throws. */
export async function fetchAgentModels(
  agentId: string,
  cwd?: string,
  opts: DiscoveryOptions = {},
): Promise<{ models: DiscoveredModel[]; current: string | null }> {
  const params = new URLSearchParams();
  if (cwd) params.set("cwd", cwd);
  if (opts.cached) params.set("cached", "1");
  if (opts.refresh) params.set("refresh", "1");
  const query = params.toString();
  const qs = query ? `?${query}` : "";
  try {
    const res = await apiFetch(`${API_BASE}/agents/${encodeURIComponent(agentId)}/models${qs}`);
    if (!res.ok) return { models: [], current: null };
    const data = (await res.json()) as {
      models?: DiscoveredModel[];
      current?: string | null;
    };
    return {
      models: Array.isArray(data.models) ? data.models : [],
      current: typeof data.current === "string" ? data.current : null,
    };
  } catch {
    // Backend unreachable / transient — fall back to the static list.
    return { models: [], current: null };
  }
}

/** Discovered model catalog for an HTTP provider that exposes a live
 *  `/models` endpoint (currently `openrouter`, whose hundreds of models can't
 *  be curated statically). The backend fetches the provider's public catalog
 *  and normalizes it to `{id, label, ctx?}`. An empty array is the documented
 *  "discovery unavailable" signal (offline / upstream error) — the caller then
 *  keeps the provider's curated fallback, so this is non-fatal and never
 *  throws. */
export async function fetchProviderModels(
  providerId: string,
  opts: DiscoveryOptions = {},
): Promise<DiscoveredModel[]> {
  try {
    const res = await apiFetch(
      `${API_BASE}/providers/${encodeURIComponent(providerId)}/models${opts.cached ? "?cached=1" : ""}`,
    );
    if (!res.ok) return [];
    const data = (await res.json()) as { models?: DiscoveredModel[] };
    return Array.isArray(data.models) ? data.models : [];
  } catch {
    return [];
  }
}
