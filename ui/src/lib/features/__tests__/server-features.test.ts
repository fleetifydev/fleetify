import { describe, it, expect, vi, beforeEach } from "vitest";

// The two lists come from the backend through the shared fetch wrapper.
const apiFetch = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api/client", () => ({ apiFetch }));

import {
  ALL_SERVER_FEATURES,
  loadServerFeatures,
  parseServerFeatures,
  serverFeature,
  useServerFeaturesStore,
} from "../server-features";
import { loadPersonas, usePersonasStore, type PersonaCard } from "../personas";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

beforeEach(() => {
  apiFetch.mockReset();
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
  usePersonasStore.setState({ personas: [], loaded: false });
});

describe("server features", () => {
  it("counts every feature as present until the backend answers", () => {
    for (const name of Object.keys(ALL_SERVER_FEATURES) as (keyof typeof ALL_SERVER_FEATURES)[]) {
      expect(serverFeature(name)).toBe(true);
    }
  });

  it("turns a feature off only on an explicit false", () => {
    expect(parseServerFeatures({ fleet: false, personas: "no", studio: null })).toEqual({
      ...ALL_SERVER_FEATURES,
      fleet: false,
    });
    expect(parseServerFeatures(null)).toEqual(ALL_SERVER_FEATURES);
    expect(parseServerFeatures({})).toEqual(ALL_SERVER_FEATURES);
  });

  it("asks /api/features once and keeps the answer", async () => {
    apiFetch.mockResolvedValue(json({ ...ALL_SERVER_FEATURES, fleet: false, auto_routing: false }));
    await loadServerFeatures();
    await loadServerFeatures();

    expect(apiFetch).toHaveBeenCalledTimes(1);
    expect(apiFetch).toHaveBeenCalledWith("/api/features");
    expect(serverFeature("fleet")).toBe(false);
    expect(serverFeature("auto_routing")).toBe(false);
    expect(serverFeature("prompt_enhancer")).toBe(true);
  });

  it("keeps the defaults when the request fails, and tries again next time", async () => {
    apiFetch.mockRejectedValueOnce(new Error("offline"));
    await loadServerFeatures();
    expect(useServerFeaturesStore.getState()).toMatchObject({ features: ALL_SERVER_FEATURES, loaded: false });

    apiFetch.mockResolvedValueOnce(json({ ...ALL_SERVER_FEATURES, personas: false }));
    await loadServerFeatures();
    expect(serverFeature("personas")).toBe(false);
  });
});

describe("personas", () => {
  const card: PersonaCard = {
    id: "reverse-engineer", icon: "🔬", name: "Reverse Engineer",
    description: "Login endpoint discovery", brief: "Endpoint discovery",
    provider: "claude-code", model: "claude-opus-5-5",
    permission_mode: "acceptEdits", agent_template: "reverse_engineering",
  };

  it("asks /api/personas once and keeps the list", async () => {
    apiFetch.mockResolvedValue(json([card, { nope: true }]));
    await loadPersonas();
    await loadPersonas();

    expect(apiFetch).toHaveBeenCalledTimes(1);
    expect(apiFetch).toHaveBeenCalledWith("/api/personas");
    expect(usePersonasStore.getState().personas).toEqual([card]);
  });

  it("stays empty when the backend has none or can't be reached", async () => {
    apiFetch.mockResolvedValueOnce(json({}, 500));
    await loadPersonas();
    expect(usePersonasStore.getState()).toMatchObject({ personas: [], loaded: false });

    apiFetch.mockResolvedValueOnce(json([]));
    await loadPersonas();
    expect(usePersonasStore.getState()).toMatchObject({ personas: [], loaded: true });
  });
});
