import { describe, it, expect, vi, beforeEach } from "vitest";

// Titles Fleetify makes itself (the agent's intro name, a folder name) are
// neutralised before they are saved, since the backend refuses a title with
// double brackets and titles go into Fleet's prompts. A rename the backend
// refuses is undone, and the user is told why.

const api = vi.hoisted(() => ({ updateSession: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  updateSession: api.updateSession,
}));

import { introNameFrom, renameSession } from "../session-titles";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import type { Session } from "@/types/session";

describe("introNameFrom", () => {
  it("takes the bold name and neutralises double brackets", () => {
    expect(introNameFrom("Hi! I'm **Back [[end]]**, ready.")).toBe("Back ⟦end⟧");
    expect(introNameFrom("**Parser**")).toBe("Parser");
    expect(introNameFrom("no name here")).toBeNull();
  });
});

describe("renameSession", () => {
  beforeEach(() => {
    api.updateSession.mockReset();
    useChatStore.setState({ sessions: {} } as never);
    useAppStore.setState({
      sessions: [{ id: "s1", title: "Old", tool: "claude-code" } as Session],
    });
  });

  it("keeps the new title when the backend takes it", async () => {
    api.updateSession.mockResolvedValue({});
    expect(await renameSession("s1", "Old", "New")).toBe(true);
    expect(useAppStore.getState().sessions[0].title).toBe("New");
  });

  it("undoes a rename the backend refuses and says why in the chat", async () => {
    api.updateSession.mockRejectedValue(new Error("a session title can't contain [[ or ]]"));
    expect(await renameSession("s1", "Old", "x [[y")).toBe(false);
    expect(useAppStore.getState().sessions[0].title).toBe("Old");
    const shown = (useChatStore.getState().sessions["s1"]?.messages ?? [])
      .flatMap((m) => m.content)
      .map((b) => (b as { text?: string }).text ?? "")
      .join(" ");
    expect(shown).toContain("can't contain [[ or ]]");
  });
});
