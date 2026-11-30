import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api")>();
  return {
    ...actual,
    enhancePrompt: vi.fn(async () => ({ no_op: true, enhanced: "", rationale: null })),
    apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  };
});

import { ChatInput } from "../chat-input";
import { PermissionDialog } from "../permission-dialog";
import { canAlwaysAllow } from "@/lib/always-allow";
import type { PermissionRequest } from "@/stores/chat-store";

// The browser's eval runs any script in whatever page it is on, so the
// backend asks about it every time; the cards don't offer "Always allow".
const evalRequest: PermissionRequest = {
  id: "req-eval",
  tool_name: "mcp__fleet_browser__eval",
  command: "{\"script\":\"document.cookie\"}",
};
const navigateRequest: PermissionRequest = { ...evalRequest, id: "req-nav", tool_name: "mcp__fleet_browser__navigate" };

afterEach(() => cleanup());

describe("canAlwaysAllow", () => {
  it("is false for the browser's eval only, however the agent names it", () => {
    for (const name of ["mcp__fleet_browser__eval", "MCP__FLEET_BROWSER__EVAL", "fleet_browser.eval", "fleet_browser_eval"]) {
      expect(canAlwaysAllow(name), name).toBe(false);
    }
    for (const name of ["mcp__fleet_browser__navigate", "mcp__fleet_browser__evaluate_later", "mcp__other__eval", "Bash", "eval", ""]) {
      expect(canAlwaysAllow(name), name).toBe(true);
    }
  });
});

describe("The permission card for the browser's eval", () => {
  it("has no Always allow button, and Mod+Shift+Enter allows it once", () => {
    const onAllow = vi.fn();
    const onAllowAlways = vi.fn();
    render(<PermissionDialog request={evalRequest} onAllow={onAllow} onAllowAlways={onAllowAlways} onDeny={vi.fn()} />);
    expect(screen.queryByText("Always allow")).toBeNull();
    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true, shiftKey: true });
    expect(onAllowAlways).not.toHaveBeenCalled();
    expect(onAllow).toHaveBeenCalledWith("req-eval", "mcp__fleet_browser__eval");
  });

  it("keeps Always allow for the other browser tools", () => {
    render(<PermissionDialog request={navigateRequest} onAllow={vi.fn()} onAllowAlways={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.getByText("Always allow")).toBeInTheDocument();
  });

  it("has no Always allow button inline in the composer either", () => {
    const onAllow = vi.fn();
    const onAllowAlways = vi.fn();
    render(
      <ChatInput
        onSend={vi.fn()} sessionId="agent-a" locked
        permissionRequest={evalRequest}
        onPermissionAllow={onAllow} onPermissionAllowAlways={onAllowAlways} onPermissionDeny={vi.fn()}
      />,
    );
    expect(screen.queryByText("Always allow")).toBeNull();
    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true, shiftKey: true });
    expect(onAllowAlways).not.toHaveBeenCalled();
    expect(onAllow).toHaveBeenCalledWith("req-eval", "mcp__fleet_browser__eval");
  });
});
