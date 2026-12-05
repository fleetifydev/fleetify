import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

const api = vi.hoisted(() => ({
  startAgentLogin: vi.fn(),
  agentAuthStatus: vi.fn(),
  submitLoginInput: vi.fn(),
  backendFetch: vi.fn(),
}));
vi.mock("@/lib/providers-api", () => ({
  providers: {
    startAgentLogin: api.startAgentLogin,
    agentAuthStatus: api.agentAuthStatus,
    submitLoginInput: api.submitLoginInput,
  },
}));
vi.mock("@/lib/api", () => ({ backendFetch: api.backendFetch }));

import { loginKey, resetCliLoginStoreForTests, useCliLoginStore } from "../cli-login-store";

const GROK_OUTPUT =
  "To sign in, open this URL in your browser:\n\n" +
  "  https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG\n\n" +
  "Confirm this code in your browser:\n\n  42EN-YCNG\n\nWaiting for authorization...\n";

let exitCb: ((info: { exitCode: number }) => void) | null = null;
const ptyBuffer = vi.fn();
const ptyKill = vi.fn();
const openExternal = vi.fn();
let signedIn = false;

const login = (provider = "claude-code", account?: string) =>
  useCliLoginStore.getState().logins[loginKey(provider, account)];

beforeEach(() => {
  vi.useFakeTimers();
  resetCliLoginStoreForTests();
  exitCb = null;
  signedIn = false;
  api.startAgentLogin.mockReset().mockResolvedValue({ ok: true, pty_id: "pty-1" });
  api.agentAuthStatus.mockReset().mockImplementation(async (id: string) => ({
    id,
    installed: true,
    authenticated: signedIn,
  }));
  api.submitLoginInput.mockReset().mockResolvedValue({ ok: true });
  api.backendFetch.mockReset().mockResolvedValue({ ok: true, json: async () => ({}) });
  ptyBuffer.mockReset().mockResolvedValue({ ok: true, data: "" });
  ptyKill.mockReset().mockResolvedValue(undefined);
  openExternal.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(window, "electronAPI", {
    configurable: true,
    value: {
      onPtyExit: (_id: string, cb: (i: { exitCode: number }) => void) => {
        exitCb = cb;
        return () => {};
      },
      ptyBuffer,
      ptyKill,
      openExternal,
    },
  });
});

afterEach(() => {
  resetCliLoginStoreForTests();
  vi.useRealTimers();
});

describe("cli-login-store", () => {
  it("runs one login however many places ask for it", async () => {
    const { start } = useCliLoginStore.getState();
    await Promise.all([start("claude-code"), start("claude-code", "system")]);
    expect(api.startAgentLogin).toHaveBeenCalledTimes(1);
    expect(api.startAgentLogin).toHaveBeenCalledWith("claude-code", null);
    expect(login()?.phase).toBe("waiting");
  });

  it("reads the sign-in page and the device code from the login's output", async () => {
    ptyBuffer.mockResolvedValue({ ok: true, data: GROK_OUTPUT });
    await useCliLoginStore.getState().start("grok-build");
    await vi.advanceTimersByTimeAsync(500);
    expect(login("grok-build")).toMatchObject({
      url: "https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG",
      code: "42EN-YCNG",
      asksForCode: false,
    });
    // The CLIs open the page themselves; Fleetify doesn't open a second one.
    expect(openExternal).not.toHaveBeenCalled();
  });

  it("succeeds as soon as the agent is signed in, then stops the login", async () => {
    await useCliLoginStore.getState().start("antigravity-cli");
    await vi.advanceTimersByTimeAsync(2600);
    expect(login("antigravity-cli")?.phase).toBe("waiting");
    signedIn = true;
    await vi.advanceTimersByTimeAsync(2600);
    expect(login("antigravity-cli")?.phase).toBe("success");
    expect(api.backendFetch).toHaveBeenCalledWith("/api/agents/scan?refresh=1", expect.anything());
    // The login gets a moment to finish on its own, then is stopped.
    expect(ptyKill).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(3100);
    expect(ptyKill).toHaveBeenCalledWith("pty-1");
  });

  it("doesn't take a stale login that already looked signed in for a new one", async () => {
    signedIn = true;
    await useCliLoginStore.getState().start("claude-code");
    await vi.advanceTimersByTimeAsync(8000);
    expect(login()?.phase).toBe("waiting");
    // The login itself says it worked: now it counts.
    await vi.advanceTimersByTimeAsync(0);
    exitCb!({ exitCode: 0 });
    await vi.advanceTimersByTimeAsync(0);
    expect(login()?.phase).toBe("success");
  });

  it("calls a clean exit that left the agent signed out a failure", async () => {
    await useCliLoginStore.getState().start("claude-code");
    exitCb!({ exitCode: 0 });
    await vi.advanceTimersByTimeAsync(0);
    expect(login()).toMatchObject({
      phase: "error",
      error: "The sign-in finished, but the agent still isn't signed in.",
    });
  });

  it("says why a login failed, in the CLI's own last words", async () => {
    await useCliLoginStore.getState().start("codex-cli");
    // The process is gone; its last lines stay readable for a while.
    ptyBuffer.mockResolvedValue({
      ok: false,
      exited: true,
      exitCode: 1,
      data: "Starting local login server…\nError: the sign-in was denied\n",
    });
    exitCb!({ exitCode: 1 });
    await vi.advanceTimersByTimeAsync(0);
    expect(login("codex-cli")).toMatchObject({
      phase: "error",
      error: "The sign-in stopped: Error: the sign-in was denied",
    });
  });

  it("notices a login that ended when its exit event never came", async () => {
    await useCliLoginStore.getState().start("claude-code");
    exitCb = null;
    signedIn = true;
    ptyBuffer.mockResolvedValue({ ok: false, exited: true, exitCode: 0, data: "Login successful.\n" });
    await vi.advanceTimersByTimeAsync(500);
    expect(login()?.phase).toBe("success");
  });

  it("shows why a login couldn't start", async () => {
    api.startAgentLogin.mockResolvedValue({ ok: false, error: "grok not found" });
    await useCliLoginStore.getState().start("grok-build");
    expect(login("grok-build")).toMatchObject({ phase: "error", error: "grok not found" });
  });

  it("sends a code pasted from the browser to the waiting login", async () => {
    await useCliLoginStore.getState().start("claude-code");
    await useCliLoginStore.getState().submitCode(loginKey("claude-code"), "  abc#123  ");
    expect(api.submitLoginInput).toHaveBeenCalledWith("pty-1", "abc#123");
    expect(login()?.codeSent).toBe(true);
  });

  it("stops the login on Cancel, and its exit then changes nothing", async () => {
    await useCliLoginStore.getState().start("claude-code");
    const onExit = exitCb!;
    useCliLoginStore.getState().cancel(loginKey("claude-code"));
    expect(ptyKill).toHaveBeenCalledWith("pty-1");
    onExit({ exitCode: 143 });
    await vi.advanceTimersByTimeAsync(0);
    expect(login()?.phase).toBe("cancelled");
  });

  it("gives up on a login left waiting for 15 minutes", async () => {
    await useCliLoginStore.getState().start("claude-code");
    await vi.advanceTimersByTimeAsync(15 * 60 * 1000);
    expect(login()?.phase).toBe("error");
    expect(login()?.error).toMatch(/timed out/);
    expect(ptyKill).toHaveBeenCalledWith("pty-1");
  });

  it("keeps each account's login apart", async () => {
    api.startAgentLogin
      .mockResolvedValueOnce({ ok: true, pty_id: "pty-sys" })
      .mockResolvedValueOnce({ ok: true, pty_id: "pty-work" });
    await useCliLoginStore.getState().start("claude-code");
    await useCliLoginStore.getState().start("claude-code", "acc-work");
    expect(api.startAgentLogin).toHaveBeenLastCalledWith("claude-code", "acc-work");
    expect(api.agentAuthStatus).toHaveBeenCalledWith("claude-code", "acc-work");
    expect(login("claude-code")?.phase).toBe("waiting");
    expect(login("claude-code", "acc-work")?.phase).toBe("waiting");
  });

  it("records a sign-in that needed no login (a saved key)", () => {
    useCliLoginStore.getState().markSignedIn("hermes-agent", "acc-1");
    expect(login("hermes-agent", "acc-1")?.phase).toBe("success");
  });
});
