import { afterEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { StreamingMessage } from "../message-content";
import { selectSession, useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import type { ContentBlock } from "@/types/chat";

// A card on Fleet's map shows one agent's live stream while another session is the app's active one.
// The stream used to read the active session, so a card drew someone else's work (an empty box, as seen).
const live = (texts: string[]) => ({
  ...selectSession(null)(useChatStore.getState()),
  isStreaming: true,
  streamStartTime: Date.now(),
  // the last text block types itself out; the ones before it render in full
  contentSoFar: [...texts.map(text => ({ type: "text", text })), { type: "text", text: "…" }] as ContentBlock[],
});

describe("StreamingMessage", () => {
  const before = { chat: useChatStore.getState().sessions, active: useAppStore.getState().activeSessionId };
  afterEach(() => {
    useChatStore.setState({ sessions: before.chat });
    useAppStore.setState({ activeSessionId: before.active });
  });

  it("shows the session it is given, not the active one", () => {
    useChatStore.setState({ sessions: { card: live(["the card agent's words"]), other: live(["the active agent's words"]) } });
    useAppStore.setState({ activeSessionId: "other" });
    render(<StreamingMessage sessionId="card" text="" thinking="" />);
    expect(screen.getByText("the card agent's words")).toBeInTheDocument();
    expect(screen.queryByText("the active agent's words")).toBeNull();
  });

  it("still follows the active session when none is given (the chat view)", () => {
    useChatStore.setState({ sessions: { other: live(["the active agent's words"]) } });
    useAppStore.setState({ activeSessionId: "other" });
    render(<StreamingMessage text="" thinking="" />);
    expect(screen.getByText("the active agent's words")).toBeInTheDocument();
  });
});
