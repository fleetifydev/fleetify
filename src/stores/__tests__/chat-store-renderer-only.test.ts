import { describe, it, expect, beforeEach } from "vitest";
import { useChatStore, isRendererOnlyMessage, pushChatError, pushChatAuthRequired, pushCliLogin } from "../chat-store";

// Some messages exist only in the renderer: the backend never stores them,
// so no page of stored messages can hold them. Their ids say so.

beforeEach(() => {
  useChatStore.setState({ sessions: {} });
});

const only = (sessionId: string) => useChatStore.getState().sessions[sessionId]!.messages[0]!;

describe("isRendererOnlyMessage", () => {
  it("is true for what the store's own helpers push", () => {
    pushChatError("s-error", "boom");
    pushChatAuthRequired("s-auth", { provider: "agy", url: "https://example.test", openedInBrowser: false });
    pushCliLogin("s-login", { provider: "grok-build" });

    expect(isRendererOnlyMessage(only("s-error"))).toBe(true);
    expect(isRendererOnlyMessage(only("s-auth"))).toBe(true);
    expect(isRendererOnlyMessage(only("s-login"))).toBe(true);
  });

  it("is true for a welcome, a folder warning and the attempt it answers", () => {
    for (const id of ["welcome-row-1", "welcome-ctx-row-1", "warn-folder-1795903748419", "attempt-folder-1795903748419"]) {
      expect(isRendererOnlyMessage({ id })).toBe(true);
    }
  });

  it("is false for a stored message", () => {
    expect(isRendererOnlyMessage({ id: "0b0e7c9e-6a2f-4a53-9f0e-2d1c7a2f4b11" })).toBe(false);
  });

  it("is false for a bubble drawn for a live turn, which a stored message replaces", () => {
    expect(isRendererOnlyMessage({ id: crypto.randomUUID() })).toBe(false);
    expect(isRendererOnlyMessage({ id: "optimistic-compact-row-1" })).toBe(false);
  });

  it("is false for a dispatch card, which the store carries over by its own rule", () => {
    expect(isRendererOnlyMessage({ id: "pending-row-2" })).toBe(false);
  });
});
