import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { act } from "react";

// PTY callbacks are driven by hand via act().
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mocks = vi.hoisted(() => ({
  copyText: vi.fn(),
  startLogin: vi.fn(),
  authStatus: vi.fn(),
  submitInput: vi.fn(),
  addProviderKey: vi.fn(),
  setKey: vi.fn(),
  backendFetch: vi.fn(),
}));
vi.mock("@/lib/clipboard", () => ({ copyText: mocks.copyText }));
vi.mock("@/lib/providers-api", () => ({
  providers: {
    startAgentLogin: mocks.startLogin,
    agentAuthStatus: mocks.authStatus,
    submitLoginInput: mocks.submitInput,
    addProviderKey: mocks.addProviderKey,
    setKey: mocks.setKey,
  },
}));
vi.mock("@/lib/api", () => ({ backendFetch: mocks.backendFetch }));

import { CliLoginCard } from "../cli-login-card";
import { useChatStore } from "@/stores/chat-store";
import { resetAgentScanStoreForTests, useAgentScanStore } from "@/stores/agent-scan-store";
import { loginKey, resetCliLoginStoreForTests, useCliLoginStore } from "@/stores/cli-login-store";
import type { CliLoginBlock } from "@/types/chat";

// Real `grok login --device-auth` and `claude auth login` output.
const GROK_OUTPUT =
  "To sign in, open this URL in your browser:\n\n" +
  "  https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG\n\n" +
  "Confirm this code in your browser:\n\n  42EN-YCNG\n\nWaiting for authorization...\n";
const CLAUDE_OUTPUT =
  "Opening browser to sign in…\nIf the browser didn't open, visit:\n" +
  "https://claude.ai/oauth/authorize?abc\nPaste code here if prompted > ";

let exitCb: ((info: { exitCode: number }) => void) | null = null;
const ptyBuffer = vi.fn();
const ptyKill = vi.fn();
let seq = 0;
let signedIn = false;

/** Put a sign-in block in the transcript and render it the way the
 *  transcript does: from the store, so updates to the block flow back. */
function mount(block: Partial<CliLoginBlock> & { provider: string }) {
  const messageId = `msg-${++seq}`;
  const sessionId = `s-${seq}`;
  useChatStore.getState().addMessage(sessionId, {
    id: messageId,
    role: "system",
    content: [{ type: "cli_login", session_id: sessionId, ...block }],
    timestamp: new Date().toISOString(),
  });
  function Harness() {
    const msg = useChatStore((s) => s.sessions[sessionId]?.messages.find((m) => m.id === messageId));
    const b = msg?.content[0] as CliLoginBlock | undefined;
    return b ? <CliLoginCard block={b} messageId={messageId} /> : null;
  }
  return { sessionId, messageId, ...render(<Harness />), Harness };
}

beforeEach(() => {
  exitCb = null;
  signedIn = false;
  useChatStore.setState({ sessions: {} });
  resetAgentScanStoreForTests();
  resetCliLoginStoreForTests();
  mocks.startLogin.mockReset().mockResolvedValue({ ok: true, pty_id: `pty-${++seq}` });
  mocks.authStatus.mockReset().mockImplementation(async (id: string) => ({
    id,
    installed: true,
    authenticated: signedIn,
  }));
  mocks.submitInput.mockReset().mockResolvedValue({ ok: true });
  mocks.addProviderKey.mockReset().mockResolvedValue({ ok: true });
  mocks.setKey.mockReset().mockResolvedValue({ ok: true });
  mocks.copyText.mockReset().mockResolvedValue(true);
  mocks.backendFetch.mockReset().mockResolvedValue({ ok: true, json: async () => ({}) });
  ptyBuffer.mockReset().mockResolvedValue({ ok: true, data: "" });
  ptyKill.mockReset();
  Object.defineProperty(window, "electronAPI", {
    configurable: true,
    value: {
      onPtyExit: (_id: string, cb: (i: { exitCode: number }) => void) => {
        exitCb = cb;
        return () => {};
      },
      ptyBuffer,
      ptyKill,
      openExternal: vi.fn(),
    },
  });
});

afterEach(() => resetCliLoginStoreForTests());

describe("CliLoginCard — the agent's own login, out of sight", () => {
  it("starts the login by itself, once, and shows the sign-in page and device code", async () => {
    ptyBuffer.mockResolvedValue({ ok: true, data: GROK_OUTPUT });
    const { unmount, Harness } = mount({ provider: "grok-build", login_kind: "browser" });
    await waitFor(() => expect(screen.getByText("42EN-YCNG")).toBeInTheDocument());
    expect(mocks.startLogin).toHaveBeenCalledTimes(1);
    expect(mocks.startLogin).toHaveBeenCalledWith("grok-build", null);
    expect(screen.getByRole("link", { name: /Open the sign-in page/ }).getAttribute("href")).toBe(
      "https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG",
    );
    fireEvent.click(screen.getByRole("button", { name: /Copy/i }));
    expect(mocks.copyText).toHaveBeenCalledWith("42EN-YCNG");
    // No terminal anywhere.
    expect(screen.queryByTestId("login-terminal")).toBeNull();
    // A remount joins the running login instead of starting another.
    unmount();
    render(<Harness />);
    await waitFor(() => expect(screen.getByText("42EN-YCNG")).toBeInTheDocument());
    expect(mocks.startLogin).toHaveBeenCalledTimes(1);
  });

  it("asks for a code only once the agent does, and passes it to the login", async () => {
    mount({ provider: "claude-code", login_kind: "browser" });
    await waitFor(() => expect(mocks.startLogin).toHaveBeenCalled());
    expect(screen.queryByLabelText("Sign-in code")).toBeNull();
    ptyBuffer.mockResolvedValue({ ok: true, data: CLAUDE_OUTPUT });
    const input = await screen.findByLabelText("Sign-in code");
    fireEvent.change(input, { target: { value: "abc#123" } });
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() => expect(mocks.submitInput).toHaveBeenCalledWith(expect.stringMatching(/^pty-/), "abc#123"));
    expect(await screen.findByText(/Code sent/)).toBeInTheDocument();
  });

  it("shows the result once the sign-in lands and the block records it", async () => {
    const { sessionId } = mount({ provider: "claude-code", login_kind: "browser" });
    await waitFor(() => expect(exitCb).not.toBeNull());
    signedIn = true;
    await act(async () => exitCb!({ exitCode: 0 }));
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("claude-code")]?.phase).toBe("success"),
    );
    // The WS manager resumes the prompt and marks the block; the card shows it.
    act(() => {
      const msgs = useChatStore.getState().sessions[sessionId]!.messages;
      useChatStore.getState().setMessages(sessionId, [
        { ...msgs[0]!, content: [{ ...(msgs[0]!.content[0] as CliLoginBlock), signed_in: true }] },
      ]);
    });
    expect(screen.getByText(/Signed in to Claude Code — resuming your message/)).toBeInTheDocument();
  });

  it("says to send again when there was nothing to resume", () => {
    mount({ provider: "claude-code", login_kind: "browser", signed_in: true, resumed: false });
    expect(screen.getByText(/Send your message again/)).toBeInTheDocument();
    expect(mocks.startLogin).not.toHaveBeenCalled();
  });

  it("shows why a login failed, with Try again", async () => {
    mount({ provider: "codex-cli", login_kind: "browser" });
    await waitFor(() => expect(exitCb).not.toBeNull());
    ptyBuffer.mockResolvedValue({ ok: false, exited: true, exitCode: 1, data: "Error: the sign-in was denied\n" });
    await act(async () => exitCb!({ exitCode: 1 }));
    expect(await screen.findByText(/The sign-in stopped: Error: the sign-in was denied/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Try again/ }));
    await waitFor(() => expect(mocks.startLogin).toHaveBeenCalledTimes(2));
  });

  it("shows why a login couldn't start", async () => {
    mocks.startLogin.mockResolvedValue({ ok: false, error: "grok not found" });
    mount({ provider: "grok-build", login_kind: "browser" });
    expect(await screen.findByText(/grok not found/)).toBeInTheDocument();
    expect(screen.getByText(/Settings → Providers/)).toBeInTheDocument();
  });

  it("stops the login on Cancel and doesn't restart it on a remount", async () => {
    const { unmount, Harness } = mount({ provider: "claude-code", login_kind: "browser" });
    await waitFor(() => expect(exitCb).not.toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(ptyKill).toHaveBeenCalled();
    expect(await screen.findByText(/Sign-in cancelled/)).toBeInTheDocument();
    unmount();
    render(<Harness />);
    expect(screen.getByText(/Sign-in cancelled/)).toBeInTheDocument();
    expect(mocks.startLogin).toHaveBeenCalledTimes(1);
  });

  it("signs in the session's account, not System", async () => {
    mount({ provider: "claude-code", login_kind: "browser", account_id: "acc-work" });
    await waitFor(() => expect(mocks.startLogin).toHaveBeenCalledWith("claude-code", "acc-work"));
    expect(useCliLoginStore.getState().logins[loginKey("claude-code", "acc-work")]).toBeDefined();
  });
});

describe("CliLoginCard — keys and commands", () => {
  it("asks the Antigravity SDK for a Gemini key and records the sign-in once it's saved", async () => {
    mount({ provider: "antigravity-sdk", login_kind: "api_key" });
    expect(mocks.startLogin).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Gemini API key"), { target: { value: "AIza-test" } });
    fireEvent.click(screen.getByRole("button", { name: /Save and continue/ }));
    await waitFor(() => expect(mocks.setKey).toHaveBeenCalledWith("antigravity-sdk", "AIza-test"));
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("antigravity-sdk")]?.phase).toBe("success"),
    );
  });

  const seedHermesScan = () =>
    useAgentScanStore.setState({
      status: "ready",
      scan: {
        "hermes-agent": {
          id: "hermes-agent",
          display_name: "Hermes Agent",
          installed: true,
          authenticated: false,
          path: "/x",
          install_hint: "",
          login_hint: "hermes model",
          login_kind: "provider_key",
          key_providers: [
            { id: "openrouter", label: "OpenRouter" },
            { id: "anthropic", label: "Anthropic" },
          ],
        },
      },
    });

  it("lets Hermes pick a provider and add its key", async () => {
    seedHermesScan();
    mount({ provider: "hermes-agent", login_kind: "provider_key" });
    expect(screen.getByText("Connect a model provider for Hermes Agent")).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Model provider"), { target: { value: "anthropic" } });
    fireEvent.change(screen.getByLabelText("Hermes Agent provider API key"), { target: { value: "sk-ant-1" } });
    signedIn = true;
    fireEvent.click(screen.getByRole("button", { name: /Save/ }));
    await waitFor(() =>
      expect(mocks.addProviderKey).toHaveBeenCalledWith("hermes-agent", "anthropic", "sk-ant-1", undefined),
    );
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("hermes-agent")]?.phase).toBe("success"),
    );
  });

  it("says when Hermes rejects a key", async () => {
    mocks.addProviderKey.mockResolvedValue({ ok: false, error: "invalid API key" });
    seedHermesScan();
    mount({ provider: "hermes-agent", login_kind: "provider_key" });
    fireEvent.change(screen.getByLabelText("Hermes Agent provider API key"), { target: { value: "bad" } });
    fireEvent.click(screen.getByRole("button", { name: /Save/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("invalid API key");
  });

  it("gives OpenCode's own command when Fleetify can't sign it in", async () => {
    mount({ provider: "opencode" });
    expect(screen.getByText("opencode auth login")).toBeInTheDocument();
    expect(mocks.startLogin).not.toHaveBeenCalled();
    signedIn = true;
    fireEvent.click(screen.getByRole("button", { name: /signed in — send it again/ }));
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("opencode")]?.phase).toBe("success"),
    );
  });

  it("quotes what the agent said without its generic error wrapping", () => {
    // Goose with no provider set (captured 2026-11-30): the JSON-RPC error
    // is a bare "Internal error" with the reason in its data.
    mount({
      provider: "goose",
      login_kind: "command",
      detail:
        "ACP error -32603: Internal error — Failed to resolve provider and model: " +
        "Configuration value not found: GOOSE_PROVIDER",
    });
    expect(
      screen.getByText(
        /Goose said: “Failed to resolve provider and model: Configuration value not found: GOOSE_PROVIDER”/,
      ),
    ).toBeInTheDocument();
  });

  it("shows the terminal command for an agent that signs in in its own UI, and resends only once it is signed in", async () => {
    useAgentScanStore.setState({
      status: "ready",
      scan: {
        "qwen-code": {
          id: "qwen-code",
          display_name: "Qwen Code",
          installed: true,
          authenticated: false,
          path: "/x",
          install_hint: "",
          login_hint: "qwen",
          login_kind: "command",
        },
      },
    });
    mount({ provider: "qwen-code", login_kind: "command" });
    expect(screen.getByText("qwen")).toBeInTheDocument();
    expect(screen.getByText("/auth")).toBeInTheDocument();
    expect(mocks.startLogin).not.toHaveBeenCalled();
    // Still signed out: say so, don't resend.
    fireEvent.click(screen.getByRole("button", { name: /signed in — send it again/ }));
    expect(await screen.findByText(/still isn’t signed in/)).toBeInTheDocument();
    expect(useCliLoginStore.getState().logins[loginKey("qwen-code")]).toBeUndefined();
    // Signed in from the terminal: resend.
    signedIn = true;
    fireEvent.click(screen.getByRole("button", { name: /signed in — send it again/ }));
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("qwen-code")]?.phase).toBe("success"),
    );
  });
});
