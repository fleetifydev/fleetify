import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn() }));

import { wsManager } from "@/services/ws-manager";
import { useChatStore } from "@/stores/chat-store";

type Internals = {
  ensureConnected: (sid: string) => Promise<unknown>;
  handleEvent: (sid: string, evt: { data: string }) => void;
};
const m = wsManager as unknown as Internals;

const event = (sid: string, data: Record<string, unknown>) =>
  m.handleEvent(sid, { data: JSON.stringify({ session_id: sid, ...data }) });

const request = (sid: string) => useChatStore.getState().sessions[sid]?.permissionRequest;

beforeEach(() => {
  useChatStore.setState({ sessions: {} });
  vi.spyOn(m, "ensureConnected").mockResolvedValue(undefined);
});

describe("tool_permission_request", () => {
  it("keeps the backend's say on whether the call can be always-allowed", () => {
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
