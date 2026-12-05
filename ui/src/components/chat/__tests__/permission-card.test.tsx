import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";

// The composer's inline permission card: what the user approves, and what
// "Always allow" would cover. The backend says when a prompt has nothing
// narrow enough to scope an "Always allow" to (a Codex file change names no
// paths); the card then offers only Allow and Deny.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  enhancePrompt: vi.fn(async () => ({ no_op: true, enhanced: "", rationale: null })),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
}));

import { ChatInput } from "../chat-input";
import { PermissionDialog } from "../permission-dialog";
import { useAppStore } from "@/stores/app-store";
import type { PermissionRequest } from "@/stores/chat-store";

function renderCard(request: PermissionRequest) {
  const answer = { deny: vi.fn(), allow: vi.fn(), allowAlways: vi.fn() };
  render(
    <div data-chat-surface="">
      <ChatInput
        onSend={vi.fn()} sessionId="agent-a" locked permissionRequest={request}
        onPermissionDeny={answer.deny} onPermissionAllow={answer.allow}
        onPermissionAllowAlways={answer.allowAlways}
      />
    </div>,
  );
  return answer;
}

beforeEach(() => {
  vi.clearAllMocks();
  useAppStore.setState({
    splitPaneIds: [], focusedPaneIdx: 0, activeSessionId: "agent-a", staffSessionId: "staff-1",
  });
});

describe("the inline permission card", () => {
  const fileChange: PermissionRequest = {
    id: "req-1",
    tool_name: "File change",
    tool_description: "change files",
    command: '{\n  "reason": "write the fix"\n}',
    input: { reason: "write the fix" },
    can_always_allow: false,
  };

  it("offers no Always allow when the prompt can't be scoped", () => {
    renderCard(fileChange);
    expect(screen.queryByRole("button", { name: /always allow/i })).toBeNull();
    expect(screen.getByRole("button", { name: /^allow/i })).toBeTruthy();
  });

  it("answers Mod+Shift+Enter once when there is no Always allow", () => {
    const answer = renderCard(fileChange);
    fireEvent.keyDown(document.body, { key: "Enter", ctrlKey: true, shiftKey: true });
    expect(answer.allowAlways).not.toHaveBeenCalled();
    expect(answer.allow).toHaveBeenCalledTimes(1);
  });

  it("says Always allow covers this command, when it can", () => {
    renderCard({ id: "req-2", tool_name: "Bash", command: "ls", input: { command: "ls" }, can_always_allow: true });
    const always = screen.getByRole("button", { name: /always allow/i });
    expect(always.getAttribute("title")).toMatch(/this exact/i);
  });
});

describe("the attached permission card", () => {
  it("offers no Always allow when the prompt can't be scoped", () => {
    const answer = { allow: vi.fn(), allowAlways: vi.fn(), deny: vi.fn() };
    render(
      <PermissionDialog
        request={{ id: "req-3", tool_name: "ExitPlanMode", command: "the plan", can_always_allow: false }}
        onAllow={answer.allow} onAllowAlways={answer.allowAlways} onDeny={answer.deny}
      />,
    );
    expect(screen.queryByRole("button", { name: /always allow/i })).toBeNull();
    fireEvent.keyDown(document.body, { key: "Enter", ctrlKey: true, shiftKey: true });
    expect(answer.allowAlways).not.toHaveBeenCalled();
    expect(answer.allow).toHaveBeenCalledTimes(1);
  });
});

describe("what the inline card shows", () => {
  const longCommand = Array.from({ length: 30 }, (_, i) => `echo step ${i}`).join(" && \\\n");

  it("shows the whole command, collapsed behind an expand control when long", () => {
    renderCard({ id: "req-4", tool_name: "Bash", command: longCommand, input: { command: longCommand } });
    const detail = screen.getByTestId("permission-detail");
    // Nothing is cut: the full text is there, the box only caps its height.
    expect(detail.textContent).toBe(longCommand);
    const expand = screen.getByRole("button", { name: /show all/i });
    expect(expand.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(expand);
    const collapse = screen.getByRole("button", { name: /show less/i });
    expect(collapse.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("permission-detail").textContent).toBe(longCommand);
  });

  it("has no expand control for a short command", () => {
    renderCard({ id: "req-5", tool_name: "Bash", command: "ls -la", input: { command: "ls -la" } });
    expect(screen.queryByRole("button", { name: /show all/i })).toBeNull();
  });

  it("shows the tool's whole input on request", () => {
    const input = { command: "npm test", description: "run the tests", timeout: 600000 };
    renderCard({ id: "req-6", tool_name: "Bash", command: "npm test", input });
    expect(screen.queryByTestId("permission-input")).toBeNull();
    const toggle = screen.getByRole("button", { name: /full input/i });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(screen.getByTestId("permission-input").textContent).toBe(JSON.stringify(input, null, 2));
    expect(screen.getByRole("button", { name: /full input/i }).getAttribute("aria-expanded")).toBe("true");
  });

  it("offers no second view when the card already shows the raw input", () => {
    const input = { query: "select 1" };
    renderCard({ id: "req-7", tool_name: "mcp__db__run", command: JSON.stringify(input, null, 2), input });
    expect(screen.queryByRole("button", { name: /full input/i })).toBeNull();
  });
});
