import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";

// A backend without the prompt enhancer or Auto routing (`/api/features`):
// the composer offers no Enhance and the model picker no "Auto". With every
// feature present both are there, as they always were.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  updateSession: vi.fn(async () => ({})),
}));

import { ChatInput } from "../chat-input";
import { UnifiedModelPicker } from "../unified-model-picker";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { ALL_SERVER_FEATURES, useServerFeaturesStore, type ServerFeatureName } from "@/lib/features/server-features";
import type { PickerGroup } from "@/lib/picker-groups";
import type { Session } from "@/types/session";

const without = (name: ServerFeatureName) =>
  useServerFeaturesStore.setState({ features: { ...ALL_SERVER_FEATURES, [name]: false }, loaded: true });

const initialApp = useAppStore.getState();
vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
  vi.restoreAllMocks();
});

describe("ChatInput — Enhance follows the backend's features", () => {
  const DRAFT = "make the flaky test pass";
  const composerWithDraft = () => {
    useAppStore.setState({ sessions: [{
      id: "s1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
      project_path: "/work/app", permission_mode: "default", model_name: "claude-opus",
      created_at: "2026-11-27T00:00:00Z",
    } as Session] });
    render(<ChatInput onSend={vi.fn()} sessionId="s1" tool="claude-code" model="claude-opus" hideBranchStrip />);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: DRAFT } });
    fireEvent.click(screen.getByTitle("More actions"));
  };
  const pressShortcut = () => fireEvent.keyDown(screen.getByRole("textbox"), { key: "i", ctrlKey: true });

  it("is in the menu, and its shortcut rewrites, when the backend has it", () => {
    const rewrite = vi.spyOn(wsManager, "enhance").mockResolvedValue("rewritten");
    composerWithDraft();

    expect(screen.getByText("Enhance prompt")).toBeInTheDocument();
    pressShortcut();
    expect(rewrite).toHaveBeenCalledWith("s1", DRAFT);
  });

  it("is gone, shortcut included, when the backend has none", () => {
    without("prompt_enhancer");
    const rewrite = vi.spyOn(wsManager, "enhance").mockResolvedValue("rewritten");
    composerWithDraft();

    expect(screen.queryByText("Enhance prompt")).toBeNull();
    // The rest of the menu stays.
    expect(screen.getByText("Transcript view")).toBeInTheDocument();
    pressShortcut();
    expect(rewrite).not.toHaveBeenCalled();
  });
});

describe("UnifiedModelPicker — Auto follows the backend's features", () => {
  const groups: PickerGroup[] = [
    { id: "auto", label: "Auto", models: [] },
    { id: "claude-code", label: "Claude Code", models: [
      { id: "claude-opus", label: "Opus", effort: { kind: "none" }, supports_effort: false },
    ] },
  ];
  const picker = (tool = "claude-code", model = "claude-opus") => render(
    <UnifiedModelPicker tool={tool} model={model} effort="high" groups={groups}
      onPickModel={vi.fn()} onPickEffort={vi.fn()} onClose={vi.fn()} anchor="bottom" />,
  );

  it("lists Auto when the backend routes", () => {
    picker();
    expect(screen.getByText("Auto")).toBeInTheDocument();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
  });

  it("leaves Auto out when the backend has no Auto routing", () => {
    without("auto_routing");
    picker("auto", "auto");
    expect(screen.queryByText("Auto")).toBeNull();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
  });
});
