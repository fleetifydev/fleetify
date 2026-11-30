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
