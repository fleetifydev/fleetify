import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn() }));
// A saved key's success refreshes the agent scan.
vi.mock("@/stores/agent-scan-store", () => ({
  useAgentScanStore: { getState: () => ({ refresh: vi.fn().mockResolvedValue({}) }) },
}));

import { wsManager } from "@/services/ws-manager";
import { useChatStore } from "@/stores/chat-store";
import { resetCliLoginStoreForTests, useCliLoginStore } from "@/stores/cli-login-store";
import type { CliLoginBlock } from "@/types/chat";

type Internals = {
  ensureConnected: (sid: string) => Promise<unknown>;
  _sendOrQueue: (payload: Record<string, unknown>) => void;
  handleEvent: (sid: string, evt: { data: string }) => void;
};
const m = wsManager as unknown as Internals;

const event = (sid: string, data: Record<string, unknown>) =>
  m.handleEvent(sid, { data: JSON.stringify({ session_id: sid, ...data }) });

const cards = (sid: string) =>
  (useChatStore.getState().sessions[sid]?.messages ?? [])
    .flatMap((x) => x.content)
    .filter((c): c is CliLoginBlock => c.type === "cli_login");

let sent: Record<string, unknown>[] = [];

beforeEach(() => {
  useChatStore.setState({ sessions: {} });
  resetCliLoginStoreForTests();
  sent = [];
  vi.spyOn(m, "ensureConnected").mockResolvedValue(undefined);
  vi.spyOn(m, "_sendOrQueue").mockImplementation((p) => {
    sent.push(p);
  });
});

describe("login_required", () => {
  it("shows a sign-in card for whichever CLI agent asked", () => {
    event("s-a", {
      type: "login_required",
      provider: "claude-code",
      detail: "Not logged in · Please run /login",
      login_kind: "browser",
      account_id: "acc-9",
    });
    expect(cards("s-a")).toEqual([
      expect.objectContaining({
        provider: "claude-code",
        login_kind: "browser",
        account_id: "acc-9",
        detail: "Not logged in · Please run /login",
      }),
    ]);
    expect(useChatStore.getState().sessions["s-a"]!.isStreaming).toBeFalsy();
  });

  it("re-sends the stopped prompt once, marked so the backend doesn't save it twice", async () => {
    await wsManager.send("s-b", "fix the bug");
    event("s-b", { type: "login_required", provider: "codex-cli" });
    event("s-b", { type: "status", status: "done" });

    expect(await wsManager.resumeAfterLogin("s-b")).toBe(true);
    expect(sent.at(-1)).toMatchObject({ type: "send", session_id: "s-b", message: "[fleet:resume]\nfix the bug" });
    // Nothing left to resume: a second card success doesn't resend.
    expect(await wsManager.resumeAfterLogin("s-b")).toBe(false);
  });

  it("gives up with an error when the resumed turn asks to sign in again", async () => {
    await wsManager.send("s-c", "hello");
    event("s-c", { type: "login_required", provider: "grok-build" });
    event("s-c", { type: "status", status: "done" });
    await wsManager.resumeAfterLogin("s-c");
    event("s-c", { type: "login_required", provider: "grok-build" });
    expect(cards("s-c")).toHaveLength(1);
    const texts = useChatStore
      .getState()
      .sessions["s-c"]!.messages.flatMap((x) => x.content)
      .filter((c) => c.type === "text")
      .map((c) => (c as { text: string }).text);
    expect(texts.some((t) => t.includes("Signing in didn't fix it"))).toBe(true);
  });

  it("remembers a Fleet message sent through sendInternal for the resume", async () => {
    await wsManager.sendInternal("s-d", "dispatch this");
    event("s-d", { type: "login_required", provider: "claude-code" });
    event("s-d", { type: "status", status: "done" });
    expect(await wsManager.resumeAfterLogin("s-d")).toBe(true);
    expect(sent.at(-1)).toMatchObject({ message: "[fleet:resume]\ndispatch this" });
  });

  it("re-sends what a Fleet message carries beside its text, marked as a resume", async () => {
    const fleetTurn = {
      auto_mode: true,
      roster: [{ title: "Fix login", id: "native", project: "native", status: "idle" }],
    };
    await wsManager.sendInternal("s-f", "who is free?", undefined, { fleetTurn });
    expect(sent.at(-1)).toMatchObject({ type: "send", message: "who is free?", fleet_turn: fleetTurn });
    expect(sent.at(-1)).not.toHaveProperty("resumed");
    event("s-f", { type: "login_required", provider: "claude-code" });
    event("s-f", { type: "status", status: "done" });

    expect(await wsManager.resumeAfterLogin("s-f")).toBe(true);
    expect(sent.at(-1)).toMatchObject({
      type: "send",
      message: "[fleet:resume]\nwho is free?",
      fleet_turn: fleetTurn,
      resumed: true,
    });
  });

  it("sends no Fleet data with a message that carries none", async () => {
    await wsManager.sendInternal("s-g", "dispatch this");
    expect(sent.at(-1)).not.toHaveProperty("fleet_turn");
    event("s-g", { type: "login_required", provider: "claude-code" });
    event("s-g", { type: "status", status: "done" });
    await wsManager.resumeAfterLogin("s-g");
    expect(sent.at(-1)).not.toHaveProperty("fleet_turn");
    expect(sent.at(-1)).not.toHaveProperty("resumed");
  });

  it("carries how the agent signs in, and none for an agent Fleetify can't sign in", () => {
    event("s-k", { type: "login_required", provider: "hermes-agent", login_kind: "provider_key" });
    event("s-o", { type: "login_required", provider: "opencode" });
    expect(cards("s-k")[0]!.login_kind).toBe("provider_key");
    expect(cards("s-o")[0]!.login_kind).toBeUndefined();
  });
});

describe("a sign-in anywhere resumes the waiting sessions", () => {
  it("resumes every session waiting on that agent and account, card on screen or not", async () => {
    await wsManager.send("s-1", "first");
    event("s-1", { type: "login_required", provider: "claude-code" });
    await wsManager.send("s-2", "second");
    event("s-2", { type: "login_required", provider: "claude-code" });
    // A session on another account keeps waiting.
    await wsManager.send("s-3", "third");
    event("s-3", { type: "login_required", provider: "claude-code", account_id: "acc-work" });

    // Signed in from Settings, say: no card did anything.
    useCliLoginStore.getState().markSignedIn("claude-code");
    await vi.waitFor(() => expect(sent.filter((p) => p.type === "send" && String(p.message).startsWith("[fleet:resume]"))).toHaveLength(2));
    expect(cards("s-1")[0]!.signed_in).toBe(true);
    expect(cards("s-2")[0]!.signed_in).toBe(true);
    expect(cards("s-3")[0]!.signed_in).toBeFalsy();
  });

  it("marks the card when there was no prompt left to resume", async () => {
    event("s-4", { type: "login_required", provider: "codex-cli" });
    useCliLoginStore.getState().markSignedIn("codex-cli");
    await vi.waitFor(() => expect(cards("s-4")[0]!.resumed).toBe(false));
    expect(cards("s-4")[0]!.signed_in).toBe(true);
  });
});
