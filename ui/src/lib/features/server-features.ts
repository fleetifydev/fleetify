/**
 * Which optional features the backend this renderer talks to carries
 * (`GET /api/features`). Fetched once after sign-in (`loadServerFeatures`,
 * called from App) and kept in a store; components read it with
 * `useServerFeature`. Until the answer comes, and for any field it leaves
 * out, a feature counts as present, so a build with every feature looks and
 * behaves as it always has.
 *
 * Build-time flags (`STUDIO_ENABLED` in `lib/feature-flags.ts`) still apply
 * on top: a feature shows only when both allow it.
 */
import { create } from "zustand";
import { apiFetch } from "@/lib/api/client";

export type ServerFeatureName =
  | "fleet"
  | "missions"
  | "auto_routing"
  | "prompt_enhancer"
  | "personas"
  | "studio";

export type ServerFeatures = Record<ServerFeatureName, boolean>;

export const ALL_SERVER_FEATURES: ServerFeatures = {
  fleet: true,
  missions: true,
  auto_routing: true,
  prompt_enhancer: true,
  personas: true,
  studio: true,
};

/** Where the official Fleetify app is downloaded: what a build without
 *  Fleet points the user to. */
export const OFFICIAL_APP_DOWNLOAD_URL = "https://github.com/fleetifydev/fleetify/releases/latest";

/** The backend's answer, read leniently: only an explicit `false` turns a
 *  feature off. */
export function parseServerFeatures(raw: unknown): ServerFeatures {
  const out = { ...ALL_SERVER_FEATURES };
  if (raw && typeof raw === "object") {
    for (const key of Object.keys(out) as ServerFeatureName[]) {
      if ((raw as Record<string, unknown>)[key] === false) out[key] = false;
    }
  }
  return out;
}

interface ServerFeaturesState {
  features: ServerFeatures;
  loaded: boolean;
}

export const useServerFeaturesStore = create<ServerFeaturesState>(() => ({
  features: ALL_SERVER_FEATURES,
  loaded: false,
}));

let inFlight: Promise<void> | null = null;

/** Ask the backend once. A failed request leaves the defaults and lets the
 *  next call try again. */
export function loadServerFeatures(): Promise<void> {
  if (useServerFeaturesStore.getState().loaded) return Promise.resolve();
  if (inFlight) return inFlight;
  inFlight = (async () => {
    try {
      const res = await apiFetch("/api/features");
      if (!res.ok) return;
      const features = parseServerFeatures(await res.json());
      useServerFeaturesStore.setState({ features, loaded: true });
    } catch {
      /* the defaults stay; the next call retries */
    } finally {
      inFlight = null;
    }
  })();
  return inFlight;
}

/** Whether the backend carries `name`. */
export function useServerFeature(name: ServerFeatureName): boolean {
  return useServerFeaturesStore(s => s.features[name]);
}

/** The same, outside React. */
export function serverFeature(name: ServerFeatureName): boolean {
  return useServerFeaturesStore.getState().features[name];
}
