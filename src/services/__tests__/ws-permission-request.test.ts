import { describe, it, expect, beforeEach, vi } from "vitest";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn() }));
import { wsManager } from "@/services/ws-manager";
import { useChatStore } from "@/stores/chat-store";

// The backend reads what a permission prompt approves (the command, path or
// raw input), sends the tool's whole input along, and says whether one
// "Always allow" can be scoped to it. An "Always allow" reply echoes the key
// its prompt's frame carried, with the prompt's digest, and the backend
// records it only when it is that prompt's own key, so the reply names no
// tool of its own.

type Internals = {
  handleEvent: (s: string, e: MessageEvent) => void;
  _sendOrQueue: (payload: object) => void;
};
const internals = wsManager as unknown as Internals;

describe("tool_permission_request", () => {
  beforeEach(() => useChatStore.setState({ sessions: {} } as never));

  it("stores the whole input and whether the prompt can be always-allowed", () => {
    const sid = "sess-1";
    const input = { command: "cargo test --workspace", description: "run the tests" };
    internals.handleEvent(sid, {
      data: JSON.stringify({
        type: "tool_permission_request",
        session_id: sid,
        id: "req-1",
        tool_name: "Command",
        tool_description: "run a command",
        command: "cargo test --workspace",
        input,
        can_always_allow: false,
      }),
    } as MessageEvent);

    const req = useChatStore.getState().sessions[sid]?.permissionRequest;
    expect(req).toMatchObject({
      id: "req-1",
      tool_name: "Command",
      tool_description: "run a command",
      command: "cargo test --workspace",
      input,
      can_always_allow: false,
    });
  });

  it("leaves the verb to the renderer when the backend sends none", () => {
    const sid = "sess-2";
    internals.handleEvent(sid, {
      data: JSON.stringify({
        type: "tool_permission_request",
        session_id: sid,
        id: "req-2",
        tool_name: "Bash",
        tool_description: null,
        command: "ls",
        input: { command: "ls" },
        can_always_allow: true,
      }),
    } as MessageEvent);

    const req = useChatStore.getState().sessions[sid]?.permissionRequest;
    expect(req?.tool_description).toBeUndefined();
    expect(req?.can_always_allow).toBe(true);
  });
});

describe("permission_request (the agentic runner)", () => {
  beforeEach(() => useChatStore.setState({ sessions: {} } as never));

  it("keeps the whole input and offers no Always allow, which the runner can't record", () => {
    const sid = "sess-4";
    const input = { command: "npm test", cwd: "/p" };
    internals.handleEvent(sid, {
      data: JSON.stringify({
        type: "permission_request",
        session_id: sid,
        id: "call-1",
        tool_name: "run_command",
        input,
      }),
    } as MessageEvent);

    const req = useChatStore.getState().sessions[sid]?.permissionRequest;
    expect(req).toMatchObject({ command: "npm test", input, can_always_allow: false });
  });
});

describe("sendPermissionResponse", () => {
  it("sends the decision for the request id and names no tool", async () => {
    const sent: object[] = [];
    const spy = vi.spyOn(internals, "_sendOrQueue").mockImplementation((p) => {
      sent.push(p);
    });
    // The prompt as its frame showed it: the answer echoes its digest and,
    // for "Always allow", its key.
    internals.handleEvent("sess-3", {
      data: JSON.stringify({
        type: "tool_permission_request",
        session_id: "sess-3",
        id: "req-3",
        digest: "digest-3",
        tool_name: "Bash",
        command: "ls",
        can_always_allow: true,
        always_key: '["Bash","ls"]',
      }),
    } as MessageEvent);
    await wsManager.sendPermissionResponse("sess-3", "req-3", true, true);
    expect(sent).toEqual([
      {
        type: "permission_response",
        session_id: "sess-3",
        id: "req-3",
        approved: true,
        always: true,
        digest: "digest-3",
        always_key: '["Bash","ls"]',
        command_id: expect.any(String),
        expires_at: expect.any(Number),
      },
    ]);
    spy.mockRestore();
  });
});

describe("tool_permission_request from the browser branch", () => {
  beforeEach(() => useChatStore.setState({ sessions: {} } as never));

  it("keeps the backend's say on whether the call can be always-allowed", () => {
    const event = (sid: string, data: Record<string, unknown>) =>
      internals.handleEvent(sid, { data: JSON.stringify({ session_id: sid, ...data }) } as MessageEvent);
    const request = (sid: string) => useChatStore.getState().sessions[sid]?.permissionRequest;
    event("s-a", {
      type: "tool_permission_request",
      id: "req-1",
      tool_name: "fleet_browser: eval",
      command: "{}",
      can_always_allow: false,
    });
    expect(request("s-a")).toMatchObject({ id: "req-1", tool_name: "fleet_browser: eval", can_always_allow: false });

    event("s-b", { type: "tool_permission_request", id: "req-2", tool_name: "Bash", command: "ls", can_always_allow: true });
    expect(request("s-b")).toMatchObject({ id: "req-2", can_always_allow: true });
  });
});
