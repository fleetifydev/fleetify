import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";

// The new-routine form with and without the backend's prompt enhancer and
// ready-made roles (`/api/features`, `/api/personas`).
vi.mock("@/hooks/use-providers-config", () => ({ useProvidersConfig: () => ({ tiles: [] }) }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));

import { WorkflowsPage } from "@/components/workflows/WorkflowsPage";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { usePersonasStore, type PersonaCard } from "@/lib/features/personas";
import { ALL_SERVER_FEATURES, useServerFeaturesStore, type ServerFeatureName } from "@/lib/features/server-features";
import type { Session } from "@/types/session";

const QA: PersonaCard = {
  id: "qa", icon: "✅", name: "QA Engineer",
  description: "Writes and runs tests, finds bugs", brief: "Tests, edge cases",
  provider: "claude-code", model: "claude-sonnet-4-6",
};

const initialApp = useAppStore.getState();
const without = (name: ServerFeatureName) =>
  useServerFeaturesStore.setState({ features: { ...ALL_SERVER_FEATURES, [name]: false }, loaded: true });

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  useAppStore.setState({
    staffSessionId: null,
    sessions: [{
      id: "plain", title: "Fix login", tool: "claude-code", status: "idle",
      project_path: "/work/app", permission_mode: "default", model_name: "claude-opus",
      created_at: "2026-11-27T00:00:00Z",
    } as Session],
  });
  usePersonasStore.setState({ personas: [QA], loaded: true });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  usePersonasStore.setState({ personas: [], loaded: false });
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});

function openNewRoutine() {
  render(<WorkflowsPage />);
  fireEvent.click(screen.getAllByText("New routine")[0]!);
  const instructions = screen.getByPlaceholderText(/What should this routine do/);
  fireEvent.change(instructions, { target: { value: "sum up my mail" } });
  return instructions;
}

describe("WorkflowsPage — closed features in a new routine", () => {
  it("has Enhance and the backend's roles when the backend carries them", () => {
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue({} as WebSocket);
    const enhance = vi.spyOn(wsManager, "enhance").mockResolvedValue("Summarize my unread mail.");
    const instructions = openNewRoutine();

    expect(screen.getByTitle(/^Enhance prompt/)).toBeInTheDocument();
    expect(screen.getByText(/Quick agent template/)).toBeInTheDocument();
    expect(screen.getByText("Tests, edge cases")).toBeInTheDocument();
    fireEvent.keyDown(instructions, { key: "i", ctrlKey: true });
    return waitFor(() => expect(enhance).toHaveBeenCalled());
  });

  it("has no Enhance, shortcut included, without the prompt enhancer", async () => {
    without("prompt_enhancer");
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue({} as WebSocket);
    const enhance = vi.spyOn(wsManager, "enhance").mockResolvedValue("Summarize my unread mail.");
    const instructions = openNewRoutine();

    expect(screen.queryByTitle(/Enhance prompt/)).toBeNull();
    fireEvent.keyDown(instructions, { key: "i", ctrlKey: true });
    // A rewrite would start after the socket check: give it the time.
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(enhance).not.toHaveBeenCalled();
  });

  it("has no quick agent templates without personas", () => {
    without("personas");
    openNewRoutine();

    expect(screen.queryByText(/Quick agent template/)).toBeNull();
    expect(screen.queryByText("QA Engineer")).toBeNull();
  });
});
