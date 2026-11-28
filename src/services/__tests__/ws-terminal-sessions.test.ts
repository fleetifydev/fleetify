import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

// What the socket does for a session that also runs in a terminal: a send
// the backend refused goes back to the composer, and a chat on screen follows
// what the terminal writes.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn() }));
const fetchMessages = vi.hoisted(() => vi.fn<(sessionId: string, opts?: { limit?: number; before?: string }) => Promise<unknown>>());
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  fetchMessages,
}));

import { wsManager } from "@/services/ws-manager";
import { useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import type { ChatMessage } from "@/types/chat";

const COMPOSER_REFUSAL = "Open in a terminal. Close it there to continue here.";
const UNKNOWN_REFUSAL = "Couldn't check whether this session is open in a terminal. Try again.";

type Internals = {
  handleSharedEvent: (evt: MessageEvent) => void;
  _sendOrQueue: (payload: object) => void;
};
const internals = wsManager as unknown as Internals;

/** A frame from the backend, taken the way the shared socket takes it. */
function deliver(sessionId: string, event: Record<string, unknown>) {
  internals.handleSharedEvent({ data: JSON.stringify({ ...event, session_id: sessionId }) } as MessageEvent);
}

/** The refusal the backend sends for a send to a session open elsewhere. */
const refusal = (fields: Record<string, unknown> = {}) => ({
  type: "external_open", open: true, where: "terminal", state: "idle",
  release: "guided", can_copy: false, ...fields,
});

const chat = (sessionId: string) => useChatStore.getState().sessions[sessionId]!;
const texts = (sessionId: string) =>
  chat(sessionId).messages.map((m) => m.content.find((b) => b.type === "text")?.text ?? "");
/** The newest error in the chat, as the transcript shows it: the bubble drops
 *  the "Task failed:" lead-in the store keeps (message-content.tsx). */
const lastError = (sessionId: string) =>
  chat(sessionId).messages.filter((m) => m.id.startsWith("error-")).at(-1)
    ?.content.find((b) => b.type === "text")?.text.replace(/^Task failed:\s*/, "");

/** A message row as GET /sessions/:id/messages returns it. */
const stored = (id: string, text: string, role = "assistant") => ({
  id, session_id: "any", role, content: JSON.stringify([{ type: "text", text }]),
  timestamp: `2026-11-27T10:00:${id.replace(/\D/g, "").padStart(2, "0")}Z`,
});
/** The same row once it is in the chat. */
const shown = (id: string, text: string, role = "assistant"): ChatMessage =>
  ({ ...stored(id, text, role), content: [{ type: "text", text }] }) as unknown as ChatMessage;

/** Lets a refresh that an event started run to its end. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

let wire: Record<string, unknown>[];
const initialApp = useAppStore.getState();

beforeEach(() => {
  useChatStore.setState({ sessions: {}, restoreDrafts: {} });
  fetchMessages.mockReset();
  wire = [];
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
  vi.spyOn(internals, "_sendOrQueue").mockImplementation((payload) => { wire.push(payload as Record<string, unknown>); });
});

afterEach(() => {
  useAppStore.setState(initialApp, true);
  vi.restoreAllMocks();
});

describe("external_open — a send to a session that is open elsewhere", () => {
  it("takes the message back into the composer and says why", async () => {
    const sid = "refused-1";
    await wsManager.send(sid, "hi");
    expect(texts(sid)).toEqual(["hi"]);
    expect(chat(sid).isStreaming).toBe(true);

    deliver(sid, refusal());

    expect(texts(sid).filter((t) => t === "hi")).toEqual([]);
    expect(useChatStore.getState().takeRestoreDraft(sid)?.text).toBe("hi");
    expect(chat(sid).isStreaming).toBe(false);
    expect(lastError(sid)).toBe(COMPOSER_REFUSAL);
  });

  it("leaves nothing of the wait behind", async () => {
    const sid = "refused-8";
    await wsManager.send(sid, "hi");
    expect(chat(sid).streamStartTime).not.toBeNull();

    deliver(sid, refusal());

    // The dashboard counts a session as at work for as long as it has a
    // start time, whatever `isStreaming` says.
    expect(chat(sid)).toMatchObject({ isStreaming: false, streamStartTime: null, contentSoFar: [], streamingText: "" });
  });

  it("says it couldn't check when the backend doesn't know", async () => {
    const sid = "refused-2";
    await wsManager.send(sid, "hi");

    deliver(sid, refusal({ open: null, where: null, state: null, release: "none" }));

    expect(lastError(sid)).toBe(UNKNOWN_REFUSAL);
    expect(useChatStore.getState().takeRestoreDraft(sid)?.text).toBe("hi");
    expect(chat(sid).isStreaming).toBe(false);
  });

  it("gives the attachments back with the text", async () => {
    const sid = "refused-3";
    const image = { id: "a-1", name: "shot.png", mimeType: "image/png", data: "AAAA" };
    await wsManager.send(sid, "look at this", [image]);

    deliver(sid, refusal());

    expect(useChatStore.getState().takeRestoreDraft(sid)).toEqual({ text: "look at this", attachments: [image] });
    expect(chat(sid).messages.filter((m) => m.role === "user")).toEqual([]);
  });

  it("gives /compact back as the user typed it, without the routing marker", async () => {
    const sid = "refused-4";
    await wsManager.send(sid, "[fleet:compaction]/compact");

    deliver(sid, refusal());

    expect(useChatStore.getState().takeRestoreDraft(sid)?.text).toBe("/compact");
    expect(chat(sid).messages.filter((m) => m.role === "user")).toEqual([]);
  });

  it("takes back only the send that was refused, and only once", async () => {
    const sid = "refused-5";
    await wsManager.send(sid, "first");
    deliver(sid, { type: "status", status: "done" });
    await wsManager.send(sid, "second");

    deliver(sid, refusal());
    expect(texts(sid).filter((t) => t === "first" || t === "second")).toEqual(["first"]);
    expect(useChatStore.getState().takeRestoreDraft(sid)?.text).toBe("second");

    // A second refusal with nothing new sent has nothing to give back.
    deliver(sid, refusal());
    expect(texts(sid).filter((t) => t === "first")).toEqual(["first"]);
    expect(useChatStore.getState().takeRestoreDraft(sid)).toBeUndefined();
  });

  it("leaves an earlier message alone when the refused send had no bubble of its own", async () => {
    const sid = "refused-6";
    await wsManager.send(sid, "earlier");
    deliver(sid, { type: "status", status: "done" });
    // A send whose bubble the caller drew itself (Fleet's broadcast, a resume).
    await wsManager.sendInternal(sid, "from Fleet");

    deliver(sid, refusal());

    expect(texts(sid).filter((t) => t === "earlier")).toEqual(["earlier"]);
    expect(useChatStore.getState().takeRestoreDraft(sid)).toBeUndefined();
    expect(chat(sid).isStreaming).toBe(false);
    expect(lastError(sid)).toBe(COMPOSER_REFUSAL);
  });

  it("ends a prompt rewrite at once instead of letting it time out", async () => {
    const sid = "refused-7";
    const rewrite = wsManager.enhance(sid, "make it better");
    const outcome = rewrite.then(() => "resolved", (err: Error) => err.message);
    await settle();

    deliver(sid, refusal());

    expect(await outcome).toBe(COMPOSER_REFUSAL);
    expect(wsManager.isEnhancing(sid)).toBe(false);
  });
});

describe("transcript_imported — the terminal wrote to a session's transcript", () => {
  it("shows the latest page the backend holds", async () => {
    const sid = "mirror-1";
    useChatStore.getState().setMessages(sid, [shown("m1", "old")]);
    fetchMessages.mockResolvedValue([stored("m1", "old"), stored("m2", "from the terminal", "user"), stored("m3", "answer")]);

    deliver(sid, { type: "transcript_imported", count: 2, removed: 0 });
    await settle();

    expect(fetchMessages).toHaveBeenCalledTimes(1);
    expect(fetchMessages).toHaveBeenCalledWith(sid, { limit: 50 });
    expect(chat(sid).messages).toEqual([shown("m1", "old"), shown("m2", "from the terminal", "user"), shown("m3", "answer")]);
  });

  it("refreshes after a rewind that stored nothing new", async () => {
    const sid = "mirror-2";
    useChatStore.getState().setMessages(sid, [shown("m1", "kept"), shown("m2", "rewound away")]);
    fetchMessages.mockResolvedValue([stored("m1", "kept")]);

    deliver(sid, { type: "transcript_imported", count: 0, removed: 1 });
    await settle();

    expect(fetchMessages).toHaveBeenCalledTimes(1);
    expect(chat(sid).messages).toEqual([shown("m1", "kept")]);
  });

  it("fills a chat that is on screen and still empty", async () => {
    const sid = "mirror-3";
    useAppStore.setState({ activeSessionId: sid });
    fetchMessages.mockResolvedValue([stored("m1", "first words", "user")]);

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    await settle();

    expect(chat(sid).messages).toEqual([shown("m1", "first words", "user")]);
  });

  it("fetches nothing for a chat that is neither on screen nor loaded", async () => {
    const sid = "mirror-4";

    deliver(sid, { type: "transcript_imported", count: 3, removed: 0 });
    await settle();

    expect(fetchMessages).not.toHaveBeenCalled();
    expect(chat(sid).messages).toEqual([]);
  });

  it("fetches nothing while a turn streams", async () => {
    const sid = "mirror-5";
    useChatStore.getState().setMessages(sid, [shown("m1", "old")]);
    useChatStore.getState().setIsStreaming(sid, true);

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    await settle();

    expect(fetchMessages).not.toHaveBeenCalled();
  });

  it("leaves the chat alone when a turn starts while the page is on its way", async () => {
    const sid = "mirror-6";
    useChatStore.getState().setMessages(sid, [shown("m1", "old")]);
    let answer!: (rows: unknown) => void;
    fetchMessages.mockReturnValue(new Promise((resolve) => { answer = resolve; }));

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    useChatStore.getState().addMessage(sid, shown("local", "sent meanwhile", "user"));
    useChatStore.getState().setIsStreaming(sid, true);
    answer([stored("m1", "old"), stored("m2", "new")]);
    await settle();

    expect(chat(sid).messages.map((m) => m.id)).toEqual(["m1", "local"]);
  });

  it("shows the newest page when an older one answers late", async () => {
    const sid = "mirror-7";
    useChatStore.getState().setMessages(sid, [shown("m1", "old")]);
    const answers: Array<(rows: unknown) => void> = [];
    fetchMessages.mockImplementation(() => new Promise((resolve) => { answers.push(resolve); }));

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    answers[1]!([stored("m1", "old"), stored("m2", "second"), stored("m3", "third")]);
    await settle();
    answers[0]!([stored("m1", "old"), stored("m2", "second")]);
    await settle();

    expect(chat(sid).messages.map((m) => m.id)).toEqual(["m1", "m2", "m3"]);
  });

  it("keeps the older pages the user had scrolled back to", async () => {
    const sid = "mirror-8";
    // The chat holds two pages: m1..m3 loaded by scrolling up, m4..m5 below.
    useChatStore.getState().setMessages(sid, ["m1", "m2", "m3", "m4", "m5"].map((id) => shown(id, id)));
    // The latest page now starts at m4 and ends with what the terminal added.
    fetchMessages.mockResolvedValue(["m4", "m5", "m6"].map((id) => stored(id, id)));

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    await settle();

    expect(chat(sid).messages.map((m) => m.id)).toEqual(["m1", "m2", "m3", "m4", "m5", "m6"]);
  });

  it("drops what a rewind removed from the page it shows", async () => {
    const sid = "mirror-9";
    useChatStore.getState().setMessages(sid, ["m1", "m2", "m3", "m4", "m5"].map((id) => shown(id, id)));
    // The terminal rewound to m4 and went on from there.
    fetchMessages.mockResolvedValue(["m3", "m4", "m7"].map((id) => stored(id, id)));

    deliver(sid, { type: "transcript_imported", count: 1, removed: 1 });
    await settle();

    expect(chat(sid).messages.map((m) => m.id)).toEqual(["m1", "m2", "m3", "m4", "m7"]);
  });

  it("keeps what the chat shows when the page can't be fetched", async () => {
    const sid = "mirror-10";
    useChatStore.getState().setMessages(sid, [shown("m1", "old")]);
    fetchMessages.mockRejectedValue(new Error("Failed to fetch messages"));

    deliver(sid, { type: "transcript_imported", count: 1, removed: 0 });
    await settle();

    expect(chat(sid).messages).toEqual([shown("m1", "old")]);
  });
});
