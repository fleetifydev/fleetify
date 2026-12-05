/**
 * The new-agent dialog's "Quick templates" are the backend's ready-made roles
 * (`/api/personas`, held in the personas store). Picking one presets name,
 * model and permission mode, and a role with a backend template sends its id
 * as `agent_template`, for the backend to apply the prompt. A backend without
 * personas leaves only "Custom".
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";

const { createSessionMock } = vi.hoisted(() => ({
  createSessionMock: vi.fn().mockResolvedValue({ id: "s1" }),
}));

vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return {
    ...actual,
    createSession: createSessionMock,
    fetchClaudeSessions: async () => [],
    fetchCodexSessions: async () => [],
    apiFetch: async () => ({ ok: true, json: async () => ({}) }),
  };
});

Object.defineProperty(window, "electronAPI", {
  configurable: true,
  value: {
    getGitContext: async () => ({ branch: "main", baseBranch: "main" }),
    openFolderDialog: async () => null,
    hasGit: async () => ({ ok: true }),
  },
});

import { NewAgentDialog } from "../new-agent-dialog";
import { usePersonasStore, type PersonaCard } from "@/lib/features/personas";
import { ALL_SERVER_FEATURES, useServerFeaturesStore } from "@/lib/features/server-features";

const RE: PersonaCard = {
  id: "reverse-engineer", icon: "🔬", name: "Reverse Engineer",
  description: "Login endpoint discovery, JS bundle analysis, proxy support",
  brief: "Endpoint discovery, JS bundle analysis",
  provider: "claude-code", model: "claude-opus-5-5",
  permission_mode: "acceptEdits", agent_template: "reverse_engineering",
};
const QA: PersonaCard = {
  id: "qa", icon: "✅", name: "QA Engineer",
  description: "Writes and runs tests, finds bugs", brief: "Tests, edge cases",
  provider: "claude-code", model: "claude-sonnet-4-6",
};

beforeEach(() => {
  createSessionMock.mockReset();
  createSessionMock.mockResolvedValue({ id: "s1" });
  usePersonasStore.setState({ personas: [RE, QA], loaded: true });
});

afterEach(() => {
  cleanup();
  usePersonasStore.setState({ personas: [], loaded: false });
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
});

async function launchWith(personaName: string) {
  const { findByPlaceholderText } = render(<NewAgentDialog onClose={() => {}} />);
  fireEvent.click(screen.getByText(personaName).closest("button")!);
  const folderInput = await findByPlaceholderText(/\/Users\/you\/projects/);
  fireEvent.change(folderInput, { target: { value: "/work/repo" } });
  const launch = screen.getByRole("button", { name: /Launch Agent/i });
  await waitFor(() => expect(launch).not.toBeDisabled());
  fireEvent.click(launch);
  await waitFor(() => expect(createSessionMock).toHaveBeenCalled());
  return createSessionMock.mock.calls[0]![0] as Record<string, unknown>;
}

describe("NewAgentDialog — quick templates from the backend", () => {
  it("shows the backend's roles, then Custom", () => {
    render(<NewAgentDialog onClose={() => {}} />);
    expect(screen.getByText("Quick templates")).toBeInTheDocument();
    expect(screen.getByText("Reverse Engineer")).toBeInTheDocument();
    expect(screen.getByText("QA Engineer")).toBeInTheDocument();
    expect(screen.getByText("Custom")).toBeInTheDocument();
  });

  it("sends a role's backend template, name and model", async () => {
    const payload = await launchWith("Reverse Engineer");
    expect(payload).toEqual(expect.objectContaining({
      title: "Reverse Engineer",
      tool: "claude-code",
      model_name: "claude-opus-5-5",
      agent_template: "reverse_engineering",
    }));
  });

  it("sends no template for a role that only presets name and model", async () => {
    const payload = await launchWith("QA Engineer");
    expect(payload).toEqual(expect.objectContaining({ title: "QA Engineer", model_name: "claude-sonnet-4-6" }));
    expect(payload.agent_template).toBeUndefined();
  });

  it("offers only Custom when the backend has no personas", () => {
    useServerFeaturesStore.setState({ features: { ...ALL_SERVER_FEATURES, personas: false }, loaded: true });
    render(<NewAgentDialog onClose={() => {}} />);
    expect(screen.queryByText("Reverse Engineer")).toBeNull();
    expect(screen.queryByText("QA Engineer")).toBeNull();
    expect(screen.getByText("Custom")).toBeInTheDocument();
  });
});
