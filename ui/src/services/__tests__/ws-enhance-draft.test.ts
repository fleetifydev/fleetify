import { describe, it, expect, vi, afterEach } from "vitest";

// Enhance sends the draft alone, behind its marker: the backend gives the
// session's agent the rewrite instructions in front of it.
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));

import { wsManager } from "@/services/ws-manager";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("wsManager.enhance", () => {
  it("sends the marker and the draft, and no instructions", async () => {
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue({} as WebSocket);
    const command = vi.spyOn(wsManager, "command").mockReturnValue({ command_id: "c1" } as ReturnType<typeof wsManager.command>);

    const rewrite = wsManager.enhance("s1", "fix the login\n  and the test");
    await vi.waitFor(() => expect(command).toHaveBeenCalled());

    const payload = command.mock.calls[0]![0] as { type: string; session_id: string; message: string };
    expect(payload).toEqual({
      type: "send",
      session_id: "s1",
      message: "[fleet:enhance-prompt]\nfix the login\n  and the test",
    });
    expect(payload.message).not.toContain("PROMPT-REWRITE");

    wsManager.finalizeEnhance("s1", "Fix the login page and its test.");
    await expect(rewrite).resolves.toBe("Fix the login page and its test.");
  });
});
