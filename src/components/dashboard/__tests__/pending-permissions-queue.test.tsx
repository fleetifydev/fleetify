import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { PendingPermissionsQueue } from "../pending-permissions-queue";
import type { PermissionRequest } from "@/stores/chat-store";
import type { Session } from "@/types/session";

// The hub's queue approves requests without opening the agent's chat, so it
// shows what each one approves as the chat's card does: the command, path or
// raw input in full, not a one-line preview.

const worker = { id: "s1", title: "Worker", tool: "claude-code" } as unknown as Session;

function renderQueue(request: PermissionRequest) {
  render(
    <PendingPermissionsQueue
      sessions={[worker]}
      chatSessions={{ s1: { permissionRequest: request } }}
    />,
  );
}

describe("PendingPermissionsQueue", () => {
  it("shows the whole command it approves", () => {
    const command = Array.from({ length: 12 }, (_, i) => `step ${i}`).join(" && \\\n");
    renderQueue({ id: "r1", tool_name: "Bash", command, input: { command }, can_always_allow: true });
    expect(screen.getByTestId("permission-detail").textContent).toBe(command);
    expect(screen.getByRole("button", { name: /show all/i })).toBeTruthy();
  });

  it("offers Always only when the prompt can be scoped", () => {
    renderQueue({ id: "r2", tool_name: "File change", command: "(no details)", can_always_allow: false });
    expect(screen.queryByRole("button", { name: /^always$/i })).toBeNull();
    expect(screen.getByRole("button", { name: /allow/i })).toBeTruthy();
  });

  it("offers Always for a scoped prompt", () => {
    renderQueue({ id: "r3", tool_name: "Bash", command: "ls", input: { command: "ls" }, can_always_allow: true });
    expect(screen.getByRole("button", { name: /^always$/i })).toBeTruthy();
  });
});
