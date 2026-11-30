import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";

// Enhance in the form of a new routine rewrites the instructions through a
// live session. The provider catalogue would otherwise go out over IPC on
// mount; the form only needs it for its pickers.
vi.mock("@/hooks/use-providers-config", () => ({ useProvidersConfig: () => ({ tiles: [] }) }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));

import { WorkflowsPage } from "@/components/workflows/WorkflowsPage";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";

const row = (fields: Partial<Session>): Session => ({
  id: "s1", title: "Fix login", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default", model_name: "claude-opus",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const initialApp = useAppStore.getState();

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe("WorkflowsPage — Enhance in a new routine", () => {
  it("rewrites through a session only Fleetify has when there is no staff session", async () => {
    // The backend refuses Enhance on a terminal-linked session (R52): its
    // conversation is the user's own, which the rewrite would go into.
    useAppStore.setState({
      staffSessionId: null,
      sessions: [
        row({ id: "linked", title: "From a terminal", origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" }),
        row({ id: "plain", title: "Fix login" }),
      ],
    });
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue({} as WebSocket);
    const enhance = vi.spyOn(wsManager, "enhance").mockResolvedValue("Summarize my unread mail.");
    render(<WorkflowsPage />);
    fireEvent.click(screen.getAllByText("New routine")[0]);
    const instructions = screen.getByPlaceholderText(/What should this routine do/);
    fireEvent.change(instructions, { target: { value: "sum up my mail" } });

    fireEvent.keyDown(instructions, { key: "i", ctrlKey: true });

    await waitFor(() => expect(enhance).toHaveBeenCalled());
    expect(enhance).toHaveBeenCalledWith("plain", "sum up my mail");
  });
});
