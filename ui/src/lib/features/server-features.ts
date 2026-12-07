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
 *
 * The answer may also name the plan Fleet is offered under (`fleet_plan`),
 * which `useFleetPlan` reads: `"early_access"` shows that Fleet is free for
 * now. Any other value, or none, shows nothing.
 *
 * It says `session_backends: true` when the backend has other places whose
 * sessions it shows read-only (`lib/session-backends.ts`), which
 * `useSessionBackendsFeature` reads. That one works the other way round:
 * off until the answer says `true`, so a build without them looks as it
 * always has.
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

/** The plans the renderer knows how to show beside Fleet. */
export type FleetPlan = "early_access";

/** The plan the backend's answer names for Fleet, if it is one the renderer
 *  knows; null otherwise. */
export function parseFleetPlan(raw: unknown): FleetPlan | null {
  if (raw && typeof raw === "object" && (raw as Record<string, unknown>).fleet_plan === "early_access") {
    return "early_access";
  }
  return null;
}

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

/** Whether the backend's answer turns the session backends on: only an
 *  explicit `true` does. */
export function parseSessionBackendsFeature(raw: unknown): boolean {
  return !!raw && typeof raw === "object" && (raw as Record<string, unknown>).session_backends === true;
}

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
  fleetPlan: FleetPlan | null;
  /** Whether the backend shows other backends' sessions; off until it says. */
  sessionBackends?: boolean;
  loaded: boolean;
}

export const useServerFeaturesStore = create<ServerFeaturesState>(() => ({
  features: ALL_SERVER_FEATURES,
  fleetPlan: null,
  sessionBackends: false,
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
      const raw: unknown = await res.json();
      useServerFeaturesStore.setState({
        features: parseServerFeatures(raw),
        fleetPlan: parseFleetPlan(raw),
        sessionBackends: parseSessionBackendsFeature(raw),
        loaded: true,
      });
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

/** The plan the backend names for Fleet, while Fleet is present; null
 *  otherwise. */
export function useFleetPlan(): FleetPlan | null {
  return useServerFeaturesStore(s => (s.features.fleet ? s.fleetPlan : null));
}

/** Whether the backend shows other backends' sessions, read-only. */
export function useSessionBackendsFeature(): boolean {
  return useServerFeaturesStore(s => s.sessionBackends === true);
}

/** The same, outside React. */
export function serverFeature(name: ServerFeatureName): boolean {
  return useServerFeaturesStore.getState().features[name];
}
