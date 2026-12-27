import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";

// The details panel's "Compact now". The chat holds only the latest page of a
// session, so what it has loaded says nothing about whether the session is
// long enough to compact: the click goes to the backend's compactor, which
// reads every message and answers with the reason when there is too little.

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  getSessionRules: vi.fn(async () => ""),
  setSessionRules: vi.fn(async (_id: string, rules: string) => rules),
  fetchMessages: vi.fn(async () => []),
}));
vi.mock("@/lib/mcp-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/mcp-api")>()),
  listServers: vi.fn(async () => []),
}));

import { SessionDetailsPanel } from "../session-details";
import { useChatStore } from "@/stores/chat-store";
import { useChatInfo } from "@/lib/chat-info";
import { COMPACTION_MARKER } from "@/services/ws/support";
import type { Session } from "@/types/session";
import type { ChatMessage } from "@/types/chat/messages";

const session = {
  id: "s-compact", title: "A long session", tool: "claude-code", status: "idle",
  permission_mode: "default", created_at: "2026-12-01T00:00:00Z",
} as Session;

const message = (n: number): ChatMessage => ({
  id: `m${n}`, role: n % 2 ? "assistant" : "user",
  content: [{ type: "text", text: `turn ${n}` }],
  timestamp: new Date(Date.UTC(2026, 11, 1, 0, n)).toISOString(),
});

const sent: Array<{ sessionId?: string; text?: string }> = [];
const onSend = (e: Event) => { sent.push((e as CustomEvent<{ sessionId?: string; text?: string }>).detail); };
const initialChat = useChatStore.getState();
const initialInfo = useChatInfo.getState();

beforeEach(() => {
  sent.length = 0;
  window.addEventListener("fleet:send", onSend);
  // The page the chat has loaded: three short messages, fewer than the
  // compactor's floor of six, while the session itself holds many more.
  for (const n of [1, 2, 3]) useChatStore.getState().addMessage(session.id, message(n));
  // A context reading, so the Context section shows its Compact now.
  useChatInfo.getState().setContext(session.id, { percent: 0.4, used: 80_000, max: 200_000 });
});

afterEach(() => {
  cleanup();
  window.removeEventListener("fleet:send", onSend);
  useChatStore.setState(initialChat, true);
  useChatInfo.setState(initialInfo, true);
});

describe("SessionDetailsPanel — Compact now", () => {
  it("sends /compact even when the loaded page alone looks too short, and reports nothing itself", async () => {
    render(<SessionDetailsPanel session={session} />);
    fireEvent.click(screen.getByRole("button", { name: "Context" }));
    fireEvent.click(await screen.findByRole("button", { name: "Compact now" }));

    expect(sent).toEqual([{ sessionId: session.id, text: `${COMPACTION_MARKER}/compact` }]);
    const loaded = useChatStore.getState().sessions[session.id]?.messages ?? [];
    expect(loaded.filter(m => m.role === "system")).toEqual([]);
  });
});
