import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, waitFor, cleanup } from "@testing-library/react";

// The composer of a session that also runs in a terminal: it takes back a
// message the backend refused.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
}));

import { ChatInput } from "../chat-input";
import { wsManager } from "@/services/ws-manager";
import { useChatStore, type RestoreDraft } from "@/stores/chat-store";

const renderComposer = (sessionId = "s1") =>
  render(<ChatInput onSend={vi.fn()} sessionId={sessionId} tool="claude-code" model="claude-opus" hideBranchStrip />);
const input = () => screen.getByRole("textbox") as HTMLTextAreaElement;
/** The store gets a refused message for `sessionId`, as the socket leaves it. */
const draft = (sessionId: string, refused: RestoreDraft) =>
  act(async () => { useChatStore.getState().setRestoreDraft(sessionId, refused); });

beforeEach(() => {
  useChatStore.setState({ sessions: {}, restoreDrafts: {} });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("ChatInput — a message the backend refused", () => {
  it("comes back into the input, and the slot is cleared", async () => {
    renderComposer();
    await draft("s1", { text: "draft" });

    expect(input().value).toBe("draft");
    expect(useChatStore.getState().takeRestoreDraft("s1")).toBeUndefined();
  });

  it("is picked up by a composer that mounts after the refusal", async () => {
    useChatStore.getState().setRestoreDraft("s1", { text: "sent from the palette" });
    await act(async () => { renderComposer(); });

    expect(input().value).toBe("sent from the palette");
    expect(useChatStore.getState().takeRestoreDraft("s1")).toBeUndefined();
  });

  it("brings its attachments back", async () => {
    renderComposer();
    await draft("s1", {
      text: "see the log",
      attachments: [{ id: "a-1", name: "build.log", mimeType: "text/plain", data: "boom" }],
    });

    expect(input().value).toBe("see the log");
    expect(screen.getByText("build.log")).toBeInTheDocument();
  });

  it("goes above what the user typed since, which is kept", async () => {
    renderComposer();
    fireEvent.change(input(), { target: { value: "and one more thing" } });
    await draft("s1", { text: "draft" });

    expect(input().value).toBe("draft\nand one more thing");
  });

  it("stays with its own session", async () => {
    renderComposer("s1");
    await draft("s2", { text: "for the other chat" });

    expect(input().value).toBe("");
    expect(useChatStore.getState().takeRestoreDraft("s2")).toEqual({ text: "for the other chat" });
  });

  // The whole way round, with the real socket manager between the composer
  // and the store: only the wire is cut.
  it("is back in the input a moment after Enter, with the reason in the chat", async () => {
    type Wire = { handleSharedEvent: (evt: MessageEvent) => void; _sendOrQueue: (payload: object) => void };
    const wire = wsManager as unknown as Wire;
    const sent: object[] = [];
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
    vi.spyOn(wire, "_sendOrQueue").mockImplementation((payload) => { sent.push(payload); });
    render(
      <ChatInput
        onSend={(text, files) => { void wsManager.send("s1", text, files); }}
        sessionId="s1" tool="claude-code" model="claude-opus" hideBranchStrip
      />,
    );

    fireEvent.change(input(), { target: { value: "hi" } });
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("");
    await waitFor(() => expect(sent).toEqual([{ type: "send", session_id: "s1", message: "hi" }]));

    await act(async () => {
      wire.handleSharedEvent({
        data: JSON.stringify({
          type: "external_open", session_id: "s1", open: true, where: "terminal",
          state: "working", release: "guided", can_copy: false,
        }),
      } as MessageEvent);
    });

    expect(input().value).toBe("hi");
    const chat = useChatStore.getState().sessions["s1"]!;
    expect(chat.isStreaming).toBe(false);
    // The bubble of the message is gone, and the error is all that is left.
    // The store keeps an error behind a "Task failed:" lead-in, which its
    // bubble doesn't show (message-content.tsx).
    expect(chat.messages.map((m) => m.content.find((b) => b.type === "text")?.text)).toEqual([
      "Task failed: Open in a terminal. Close it there to continue here.",
    ]);
  });
});
