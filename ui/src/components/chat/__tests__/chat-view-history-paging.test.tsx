import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, act, cleanup, fireEvent } from "@testing-library/react";

// Scrolling near the top of a chat asks for the page of history before the
// oldest stored message shown. A message only the renderer drew (an error
// bubble) stays on screen across a history load, and can be older than all
// of the latest page: it must not be where the next page is asked from, or
// the stored messages between it and the page are never shown.
vi.mock("../chat-input", () => ({ ChatInput: () => <div data-testid="composer" /> }));
vi.mock("../session-toolbar", () => ({ SessionToolbar: () => null }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("{}", { status: 200 })),
  fetchMessages: vi.fn(async () => []),
  fetchClaudeHistory: vi.fn(async () => []),
}));

import { ChatView } from "../chat-view";
import * as api from "@/lib/api";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { __resetSessionEstablishedCache } from "@/lib/session-established";
import type { Session } from "@/types/session";

const SESSION = {
  id: "s1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default",
  created_at: "2026-11-01T00:00:00Z", viewed_at: null,
} as Session;

/** A stored row as `GET /sessions/:id/messages` returns it. */
const row = (id: string, timestamp: string) => ({
  id, session_id: "s1", role: "user", timestamp,
  content: JSON.stringify([{ type: "text", text: `message ${id}` }]),
});

/** The latest page: 50 messages, a minute apart, from 10:00 on the 27th. */
const LATEST = Array.from({ length: 50 }, (_, i) =>
  row(`m${i + 100}`, new Date(Date.UTC(2026, 10, 27, 10, i)).toISOString()));
/** The page before it, from the 20th. */
const OLDER = [row("m1", "2026-11-20T10:00:00.000Z"), row("m2", "2026-11-20T10:01:00.000Z")];
/** A failure shown on the 25th: older than the latest page, newer than the one before. */
const ERROR_AT = "2026-11-25T10:00:00.000Z";

const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

const initial = useAppStore.getState();

beforeEach(() => {
  vi.mocked(api.fetchMessages).mockReset()
    .mockResolvedValueOnce(LATEST)
    .mockResolvedValueOnce(OLDER)
    .mockResolvedValue([]);
  useChatStore.setState({ sessions: {} });
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initial, true);
  localStorage.clear();
  __resetSessionEstablishedCache();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ChatView — the page of history above an old error", () => {
  it("is asked for before the oldest stored message, and the error keeps its place in time", async () => {
    useChatStore.getState().addMessage("s1", {
      id: "error-1", role: "system", timestamp: ERROR_AT,
      content: [{ type: "text", text: "Task failed: it wasn't archived" }],
    });
    useAppStore.setState({ sessions: [SESSION], activeSessionId: "s1" });
    const { container } = render(<ChatView />);
    await settle();
    // The history load kept the error, above the latest page.
    expect(useChatStore.getState().sessions["s1"]!.messages[0]!.id).toBe("error-1");

    fireEvent.scroll(container.querySelector("[data-chat-scroll]")!);
    await settle();

    expect(api.fetchMessages).toHaveBeenLastCalledWith("s1", {
      limit: 50, before: LATEST[0]!.timestamp, beforeId: LATEST[0]!.id,
    });
    expect(useChatStore.getState().sessions["s1"]!.messages.map((m) => m.id).slice(0, 4))
      .toEqual(["m1", "m2", "error-1", "m100"]);
  });
});
