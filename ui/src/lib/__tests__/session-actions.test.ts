import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

// An archive the backend refuses puts the session back. It takes the user
// back to it only if they haven't moved since, and a split pane that kept it
// on screen gets its history and its stream back.

const api = vi.hoisted(() => ({ archiveSession: vi.fn(), fetchMessages: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  archiveSession: api.archiveSession,
  fetchMessages: api.fetchMessages,
}));

import { archiveSessionNow } from "../session-actions";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import type { Session } from "@/types/session";

const session = (id: string): Session => ({ id, title: `Agent ${id}`, tool: "claude-code", status: "idle" } as Session);
const [A, B, C] = [session("a"), session("b"), session("c")];

/** A's history as `GET /sessions/a/messages` returns it. */
const STORED = [{
  id: "m1", session_id: "a", role: "user", timestamp: "2026-11-27T09:59:00.000Z",
  content: JSON.stringify([{ type: "text", text: "run the tests" }]),
}];

/** Archives A; the backend's refusal comes with the call returned. */
function archiveAThatWillFail(): () => Promise<void> {
  let fail!: (e: Error) => void;
  api.archiveSession.mockReturnValueOnce(new Promise((_, reject) => { fail = reject; }));
  archiveSessionNow(A);
  return async () => {
    fail(new Error("database is locked"));
    await new Promise((resolve) => setTimeout(resolve, 0));
  };
}

const initial = useAppStore.getState();

beforeEach(() => {
  api.archiveSession.mockReset();
  api.fetchMessages.mockReset().mockResolvedValue(STORED);
  useChatStore.setState({ sessions: {} });
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
  vi.spyOn(wsManager, "disconnect").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  useAppStore.setState(initial, true);
  vi.restoreAllMocks();
});

describe("archiveSessionNow, when the backend refuses", () => {
  it("leaves split panes made meanwhile as they are", async () => {
    useAppStore.setState({ sessions: [A, B, C], activeSessionId: "a" });
    const fail = archiveAThatWillFail();
    // The user drags B and C onto the chat's edges while it is pending.
    useAppStore.getState().addPane("b");
    useAppStore.getState().addPane("c");

    await fail();

    expect(useAppStore.getState().splitPaneIds).toEqual(["b", "c"]);
    expect(useAppStore.getState().activeSessionId).toBeNull();
    expect(useAppStore.getState().sessions.map((s) => s.id)).toContain("a");
  });

  it("gives a split pane that kept it on screen its history and stream back", async () => {
    useAppStore.setState({ sessions: [A, B], activeSessionId: "b", splitPaneIds: ["a", "b"], focusedPaneIdx: 1 });
    useChatStore.getState().setMessages("a", [{
      id: "m1", role: "user", timestamp: STORED[0]!.timestamp, content: [{ type: "text", text: "run the tests" }],
    }]);
    const fail = archiveAThatWillFail();
    expect(useChatStore.getState().sessions["a"]).toBeUndefined();

    await fail();

    expect(wsManager.ensureConnected).toHaveBeenCalledWith("a");
    const shown = useChatStore.getState().sessions["a"]!.messages;
    expect(shown.map((m) => m.id)[0]).toBe("m1");
    expect(shown.flatMap((m) => m.content).map((b) => (b as { text?: string }).text))
      .toContainEqual(expect.stringContaining("wasn't archived (database is locked)"));
    // Where the user was stays: B in focus, both panes where they were.
    expect(useAppStore.getState().splitPaneIds).toEqual(["a", "b"]);
    expect(useAppStore.getState().activeSessionId).toBe("b");
  });

  it("makes it active again without putting it in the focused pane as well", async () => {
    // An edge drop moved focus to C's pane and left A the active session.
    useAppStore.setState({ sessions: [A, C], activeSessionId: "a", splitPaneIds: ["a", "c"], focusedPaneIdx: 1 });
    const fail = archiveAThatWillFail();

    await fail();

    expect(useAppStore.getState().splitPaneIds).toEqual(["a", "c"]);
    expect(useAppStore.getState().focusedPaneIdx).toBe(1);
    expect(useAppStore.getState().activeSessionId).toBe("a");
  });

  it("keeps the older pages a split pane had read", async () => {
    // A pane that read A back to its first message asks for no older page,
    // so the reload must not leave it with only the latest one.
    const at = (i: number) => new Date(Date.UTC(2026, 10, 27, 9, 0, i)).toISOString();
    const all = Array.from({ length: 60 }, (_, i) => ({
      id: `m${i + 1}`, session_id: "a", role: "user", timestamp: at(i),
      content: JSON.stringify([{ type: "text", text: `message ${i + 1}` }]),
    }));
    api.fetchMessages.mockReset().mockResolvedValue(all.slice(-50));
    useAppStore.setState({ sessions: [A, B], activeSessionId: "b", splitPaneIds: ["a", "b"], focusedPaneIdx: 1 });
    useChatStore.getState().setMessages("a", all.map((m) => ({
      id: m.id, role: "user" as const, timestamp: m.timestamp, content: [{ type: "text" as const, text: m.id }],
    })));
    const fail = archiveAThatWillFail();

    await fail();

    const ids = useChatStore.getState().sessions["a"]!.messages.map((m) => m.id);
    expect(ids.slice(0, 60)).toEqual(all.map((m) => m.id));
  });
});
