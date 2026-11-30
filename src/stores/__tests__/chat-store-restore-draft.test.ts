import { describe, it, expect, beforeEach } from "vitest";
import { useChatStore } from "../chat-store";

// A send the backend refused goes back to the composer. The store holds it
// between the refusal and the moment the session's composer picks it up.

const image = { id: "a-1", name: "shot.png", mimeType: "image/png", data: "AAAA" };

beforeEach(() => {
  useChatStore.setState({ sessions: {}, restoreDrafts: {} });
});

describe("restore drafts", () => {
  it("hands a draft back once, then the slot is empty", () => {
    useChatStore.getState().setRestoreDraft("sess-1", { text: "hi" });

    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toEqual({ text: "hi" });
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toBeUndefined();
    expect(useChatStore.getState().restoreDrafts).toEqual({});
  });

  it("has nothing for a session no draft was set for", () => {
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toBeUndefined();
  });

  it("keeps the attachments with the text", () => {
    useChatStore.getState().setRestoreDraft("sess-1", { text: "look", attachments: [image] });
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toEqual({ text: "look", attachments: [image] });
  });

  it("keeps each session's draft apart", () => {
    useChatStore.getState().setRestoreDraft("sess-1", { text: "one" });
    useChatStore.getState().setRestoreDraft("sess-2", { text: "two" });

    expect(useChatStore.getState().takeRestoreDraft("sess-2")).toEqual({ text: "two" });
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toEqual({ text: "one" });
  });

  it("holds the latest draft when a second one arrives before the first was taken", () => {
    useChatStore.getState().setRestoreDraft("sess-1", { text: "first" });
    useChatStore.getState().setRestoreDraft("sess-1", { text: "second" });
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toEqual({ text: "second" });
  });

  it("drops a session's draft when the session is removed", () => {
    useChatStore.getState().setRestoreDraft("sess-1", { text: "hi" });
    useChatStore.getState().clearSession("sess-1");
    expect(useChatStore.getState().takeRestoreDraft("sess-1")).toBeUndefined();
  });
});
