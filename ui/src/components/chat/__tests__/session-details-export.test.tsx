import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup, waitFor } from "@testing-library/react";

// The share dialog's export: the whole conversation as the backend stores it.
// What the chat has loaded can have gaps (an older page fetched by timestamp
// alone skips messages that share one) and notices only the renderer drew, so
// the export pages through the stored history itself.

const { fetchMessages, fetchClaudeHistory, exportChat } = vi.hoisted(() => ({
  fetchMessages: vi.fn(),
  fetchClaudeHistory: vi.fn(),
  exportChat: vi.fn(),
}));

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  fetchMessages,
  fetchClaudeHistory,
}));
vi.mock("@/lib/export-chat", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/export-chat")>()),
  exportChat,
}));

import { ShareMenu } from "../session-details";
import { useChatStore, pushChatError } from "@/stores/chat-store";
import { parseStoredMessages, type StoredMessageRow } from "@/lib/session-messages";
import type { Session } from "@/types/session";
import type { ChatMessage } from "@/types/chat/messages";

const session = {
  id: "s-export", title: "A long session", tool: "claude-code", status: "idle",
  permission_mode: "default", created_at: "2026-12-01T00:00:00Z",
} as Session;

// 450 stored messages, three to a timestamp, as a CLI transcript import
// leaves them: more than two pages, and pages that end inside a timestamp.
const STORED: StoredMessageRow[] = Array.from({ length: 450 }, (_, i) => ({
  id: `m${String(i).padStart(3, "0")}`,
  session_id: session.id,
  role: i % 2 ? "assistant" : "user",
  content: JSON.stringify([{ type: "text", text: `turn ${i}` }]),
  timestamp: new Date(Date.UTC(2026, 11, 1) + Math.floor(i / 3) * 60_000).toISOString(),
}));

/** GET /sessions/:id/messages over STORED: the newest `limit` messages, or
 *  the newest before `before_id` (by position) or else before `before`. */
function page(_id: string, opts: { limit?: number; before?: string; beforeId?: string } = {}) {
  const limit = opts.limit ?? 50;
  let end = STORED.length;
  const at = opts.beforeId ? STORED.findIndex(r => r.id === opts.beforeId) : -1;
  if (at >= 0) end = at;
  else if (opts.before) {
    const first = STORED.findIndex(r => (r.timestamp as string) >= opts.before!);
    end = first < 0 ? STORED.length : first;
  }
  return Promise.resolve(STORED.slice(Math.max(0, end - limit), end));
}

const initialChat = useChatStore.getState();

beforeEach(() => {
  fetchMessages.mockReset();
  fetchMessages.mockImplementation(page);
  fetchClaudeHistory.mockReset().mockResolvedValue([]);
  exportChat.mockReset();
});

afterEach(() => {
  cleanup();
  useChatStore.setState(initialChat, true);
});

async function exportJson(of: Session = session): Promise<ChatMessage[]> {
  render(<ShareMenu session={of} />);
  fireEvent.click(screen.getByRole("button", { name: "Share session" }));
  fireEvent.click(screen.getByRole("button", { name: "JSON" }));
  await waitFor(() => expect(exportChat).toHaveBeenCalledTimes(1));
  return (exportChat.mock.calls[0]![0] as { messages: ChatMessage[] }).messages;
}

describe("ShareMenu — export", () => {
  it("exports every stored message, whatever the chat has loaded, and none of its notices", async () => {
    // The chat's latest page, with a hole in it and an error bubble.
    const loaded = parseStoredMessages(STORED.slice(400)).filter(m => !["m420", "m421", "m422"].includes(m.id));
    useChatStore.getState().setMessages(session.id, loaded);
    pushChatError(session.id, "the agent stopped");

    const exported = await exportJson();

    expect(exported.map(m => m.id)).toEqual(STORED.map(r => r.id));
    expect(exported[0]!.content).toEqual([{ type: "text", text: "turn 0" }]);
    // The first page is the newest, each next one starts right before the
    // oldest message so far.
    expect(fetchMessages.mock.calls[0]![1]).toEqual({ limit: 200 });
    expect(fetchMessages.mock.calls[1]![1]).toMatchObject({ beforeId: "m250" });
  });

  it("exports a session the backend doesn't have yet from the chat, without its notices", async () => {
    const draftSession = { ...session, local_only: true } as Session;
    const mine = parseStoredMessages(STORED.slice(0, 2));
    useChatStore.getState().setMessages(draftSession.id, mine);
    pushChatError(draftSession.id, "pick a folder first");

    render(<ShareMenu session={draftSession} />);
    fireEvent.click(screen.getByRole("button", { name: "Share session" }));
    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    await waitFor(() => expect(exportChat).toHaveBeenCalledTimes(1));

    const exported = (exportChat.mock.calls[0]![0] as { messages: ChatMessage[] }).messages;
    expect(exported.map(m => m.id)).toEqual(["m000", "m001"]);
    expect(fetchMessages).not.toHaveBeenCalled();
  });

  it("exports a resumed Claude session that has nothing stored from its Claude history", async () => {
    // Its conversation is in the CLI's transcript, which the chat shows
    // (`fetchClaudeHistory`), and none of it is stored yet.
    const resumed = { ...session, claude_session_id: "c-1" } as Session;
    const history = parseStoredMessages(STORED.slice(0, 3));
    fetchMessages.mockReset().mockResolvedValue([]);
    fetchClaudeHistory.mockResolvedValue([...history, { not: "a message" }]);

    const exported = await exportJson(resumed);

    expect(exported.map(m => m.id)).toEqual(["m000", "m001", "m002"]);
    expect(fetchClaudeHistory).toHaveBeenCalledWith(resumed.id);
  });

  it("doesn't ask for the Claude history once the stored one has messages", async () => {
    const resumed = { ...session, claude_session_id: "c-1" } as Session;

    const exported = await exportJson(resumed);

    expect(exported).toHaveLength(STORED.length);
    expect(fetchClaudeHistory).not.toHaveBeenCalled();
  });
});
