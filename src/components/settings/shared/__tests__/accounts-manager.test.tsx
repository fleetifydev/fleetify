import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

const api = vi.hoisted(() => ({
  listAccounts: vi.fn(),
  createAccount: vi.fn(),
  startAgentLogin: vi.fn(),
  agentAuthStatus: vi.fn(),
  addProviderKey: vi.fn(),
  setDefaultAccount: vi.fn(),
  backendFetch: vi.fn(),
}));
vi.mock("@/lib/providers-api", () => ({ providers: api }));
vi.mock("@/lib/api", () => ({ backendFetch: api.backendFetch }));

import { AccountsManager } from "../accounts-manager";
import { loginKey, resetCliLoginStoreForTests, useCliLoginStore } from "@/stores/cli-login-store";

const system = {
  id: "system", provider_id: "claude-code", label: "System", detail: null,
  kind: "cli" as const, is_default: true, authenticated: false, system: true,
};

const ptyBuffer = vi.fn();

beforeEach(() => {
  resetCliLoginStoreForTests();
  api.listAccounts.mockReset().mockResolvedValue([system]);
  api.createAccount.mockReset();
  api.startAgentLogin.mockReset().mockResolvedValue({ ok: true, pty_id: "pty-1" });
  api.agentAuthStatus.mockReset().mockResolvedValue({ id: "claude-code", installed: true, authenticated: false });
  api.addProviderKey.mockReset().mockResolvedValue({ ok: true });
  api.setDefaultAccount.mockReset().mockResolvedValue({ ok: true });
  api.backendFetch.mockReset().mockResolvedValue({ ok: true, json: async () => ({}) });
  ptyBuffer.mockReset().mockResolvedValue({ ok: true, data: "" });
  Object.defineProperty(window, "electronAPI", {
    configurable: true,
    value: { onPtyExit: () => () => {}, ptyBuffer, ptyKill: vi.fn(), openExternal: vi.fn() },
  });
});

afterEach(() => resetCliLoginStoreForTests());

describe("AccountsManager (CLI)", () => {
  it("signs the System account in right in its row", async () => {
    render(
      <AccountsManager providerId="claude-code" kind="cli" providerName="Claude Code" loginKind="browser" />,
    );
    ptyBuffer.mockResolvedValue({ ok: true, data: "To authenticate, visit https://example.com/device and enter code 1234-5678\n" });
    fireEvent.click(await screen.findByRole("button", { name: /Sign in/ }));
    await waitFor(() => expect(api.startAgentLogin).toHaveBeenCalledWith("claude-code", null));
    expect(await screen.findByText("1234-5678")).toBeInTheDocument();
    expect(screen.getByText("Signing in…")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("starts signing a newly added login in, in its row, without unmounting the list", async () => {
    const onChanged = vi.fn();
    api.createAccount.mockResolvedValue({
      ok: true,
      account: { ...system, id: "acc-1", label: "Work", system: false, is_default: false },
    });
    api.listAccounts
      .mockResolvedValueOnce([system])
      .mockResolvedValue([system, { ...system, id: "acc-1", label: "Work", system: false, is_default: false }]);
    render(<AccountsManager providerId="claude-code" kind="cli" loginKind="browser" onChanged={onChanged} />);
    await screen.findByText("System");
    fireEvent.change(screen.getByPlaceholderText(/Add another login/), { target: { value: "Work" } });
    fireEvent.click(screen.getByRole("button", { name: /Add/ }));
    await waitFor(() => expect(api.startAgentLogin).toHaveBeenCalledWith("claude-code", "acc-1"));
    expect(await screen.findByText("Work")).toBeInTheDocument();
    expect(screen.getAllByText(/Signing in…/).length).toBeGreaterThan(0);
    // The parent hears about it once the sign-in lands, not before (a parent
    // refresh used to unmount this list mid sign-in).
    expect(onChanged).not.toHaveBeenCalled();
    useCliLoginStore.getState().markSignedIn("claude-code", "acc-1");
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });

  it("shows why a sign-in couldn't start", async () => {
    api.startAgentLogin.mockResolvedValue({ ok: false, error: "no login command for this agent" });
    render(<AccountsManager providerId="claude-code" kind="cli" loginKind="browser" />);
    fireEvent.click(await screen.findByRole("button", { name: /Sign in/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("no login command");
  });

  it("leaves the System sign-in to the card when the card shows it", async () => {
    ptyBuffer.mockResolvedValue({ ok: true, data: "visit https://example.com/device and enter code 1234-5678\n" });
    render(
      <AccountsManager providerId="claude-code" kind="cli" loginKind="browser" systemSignInShownAbove />,
    );
    await screen.findByText("System");
    expect(screen.queryByRole("button", { name: /Sign in/ })).toBeNull();
    // A sign-in started from the card shows as the row's status only.
    await useCliLoginStore.getState().start("claude-code");
    expect(await screen.findByText("Signing in…")).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 500));
    expect(screen.queryByText("1234-5678")).toBeNull();
  });

  it("offers no second login for an agent that signs in in its own terminal", async () => {
    render(
      <AccountsManager providerId="qwen-code" providerName="Qwen Code" kind="cli" loginKind="command" />,
    );
    await screen.findByText("System");
    // No way to add a login it couldn't sign in, and no hidden-login button.
    expect(screen.queryByPlaceholderText(/Add another login/)).toBeNull();
    expect(screen.queryByRole("button", { name: /Sign in/ })).toBeNull();
    expect(screen.getByText(/Qwen Code signs in inside its own terminal/)).toBeInTheDocument();
  });

  it("offers no Sign in for an agent Fleetify can't sign in", async () => {
    render(<AccountsManager providerId="opencode" kind="cli" loginKind={null} />);
    await screen.findByText("System");
    expect(screen.queryByRole("button", { name: /Sign in/ })).toBeNull();
  });

  it("opens a provider-key form under the row for Hermes", async () => {
    api.listAccounts.mockResolvedValue([{ ...system, provider_id: "hermes-agent" }]);
    api.agentAuthStatus.mockResolvedValue({ id: "hermes-agent", installed: true, authenticated: true });
    render(
      <AccountsManager
        providerId="hermes-agent"
        kind="cli"
        providerName="Hermes Agent"
        loginKind="provider_key"
        keyProviders={[{ id: "openrouter", label: "OpenRouter" }]}
      />,
    );
    fireEvent.click(await screen.findByRole("button", { name: /Sign in/ }));
    fireEvent.change(screen.getByLabelText("Hermes Agent provider API key"), { target: { value: "sk-or-1" } });
    fireEvent.click(screen.getByRole("button", { name: /^Save$/ }));
    await waitFor(() =>
      expect(api.addProviderKey).toHaveBeenCalledWith("hermes-agent", "openrouter", "sk-or-1", undefined),
    );
    await waitFor(() =>
      expect(useCliLoginStore.getState().logins[loginKey("hermes-agent")]?.phase).toBe("success"),
    );
    expect(api.startAgentLogin).not.toHaveBeenCalled();
  });
});
