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
import type { PermissionRequest } from "@/stores/chat-store";

// The backend decides from the call whether it can be always-allowed (never
// for the browser's eval, however the agent names it) and says so in
// can_always_allow; the cards follow it rather than the name.
const evalRequest: PermissionRequest = {
  id: "req-eval",
  tool_name: "eval (fleet_browser MCP Server)",
  command: "{\"script\":\"document.cookie\"}",
  can_always_allow: false,
};
const navigateRequest: PermissionRequest = {
  ...evalRequest, id: "req-nav", tool_name: "fleet_browser: navigate", can_always_allow: true,
};

afterEach(() => cleanup());

describe("A permission card the backend says can't be always-allowed", () => {
  it("has no Always allow button, and Mod+Shift+Enter allows it once", () => {
    const onAllow = vi.fn();
    const onAllowAlways = vi.fn();
    render(<PermissionDialog request={evalRequest} onAllow={onAllow} onAllowAlways={onAllowAlways} onDeny={vi.fn()} />);
    expect(screen.queryByText("Always allow")).toBeNull();
    fireEvent.keyDown(window, { key: "Enter", ctrlKey: true, shiftKey: true });
    expect(onAllowAlways).not.toHaveBeenCalled();
    expect(onAllow).toHaveBeenCalledWith("req-eval", "eval (fleet_browser MCP Server)");
  });

  it("keeps Always allow when the backend allows it, or doesn't say", () => {
    render(<PermissionDialog request={navigateRequest} onAllow={vi.fn()} onAllowAlways={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.getByText("Always allow")).toBeInTheDocument();
    cleanup();
    const { can_always_allow: _omitted, ...unsaid } = navigateRequest;
    void _omitted;
    render(<PermissionDialog request={unsaid} onAllow={vi.fn()} onAllowAlways={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.getByText("Always allow")).toBeInTheDocument();
  });

  it("follows the flag, not the name", () => {
    const bash: PermissionRequest = { id: "req-b", tool_name: "Bash", command: "ls", can_always_allow: false };
    render(<PermissionDialog request={bash} onAllow={vi.fn()} onAllowAlways={vi.fn()} onDeny={vi.fn()} />);
    expect(screen.queryByText("Always allow")).toBeNull();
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
    expect(onAllow).toHaveBeenCalledWith("req-eval", "eval (fleet_browser MCP Server)");
  });
});
