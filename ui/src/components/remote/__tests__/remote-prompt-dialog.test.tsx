/**
 * The app-level dialog for ssh's questions while it connects: trusting a
 * new server's host key, a password or key passphrase, or anything else ssh
 * asks. It answers through the remote store.
 */
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { PromptRequest, RemoteConnectionView } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { RemotePromptDialog } from "../remote-prompt-dialog";

const STAGING = {
  id: "c1",
  name: "staging",
  state: { kind: "needs_you", prompt_id: "p1" },
  probe: null,
} as RemoteConnectionView;

const HOST_KEY: PromptRequest = {
  id: "p1",
  connection_id: "c1",
  kind: { kind: "host_key", fingerprint: "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8" },
  text: [
    "The authenticity of host 'staging.test (10.0.0.5)' can't be established.",
    "ED25519 key fingerprint is SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8.",
    "This key is not known by any other names.",
    "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
  ].join("\n"),
  interactive: true,
  direct: false,
};

const PASSWORD: PromptRequest = {
  id: "p2",
  connection_id: "c1",
  kind: { kind: "password" },
  text: "ubuntu@staging.test's password: ",
  interactive: true,
  direct: false,
};

const initial = useRemoteStore.getState();
let answerPrompt: Mock<(id: string, answer: string | null) => void>;

function showing(prompts: PromptRequest[], focusedPromptId: string | null = null) {
  useRemoteStore.setState({ prompts, focusedPromptId });
}

beforeEach(() => {
  answerPrompt = vi.fn();
  useRemoteStore.setState({ ...initial, connections: [STAGING], answerPrompt }, true);
});

describe("RemotePromptDialog", () => {
  it("asks to trust a host key and sends yes", () => {
    showing([HOST_KEY]);
    render(<RemotePromptDialog />);

    expect(screen.getByText("Trust this server?")).toBeInTheDocument();
    expect(screen.getByText("The authenticity of host 'staging.test (10.0.0.5)' can't be established.")).toBeInTheDocument();
    expect(screen.getByText("SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8")).toBeInTheDocument();
    expect(screen.getByText("ED25519 key fingerprint")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Trust and connect" }));
    expect(answerPrompt).toHaveBeenCalledWith("p1", "yes");
  });

  it("trusts a host key only on a click, never on Enter", () => {
    showing([HOST_KEY]);
    render(<RemotePromptDialog />);

    // Cancel has the focus, so a stray Enter can't land on the trust button.
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Enter" });
    fireEvent.keyDown(document.body, { key: "Enter" });

    expect(answerPrompt).not.toHaveBeenCalledWith("p1", "yes");
    expect(screen.getByText("Trust this server?")).toBeInTheDocument();
  });

  it("masks the password and cancel sends null", () => {
    showing([PASSWORD]);
    render(<RemotePromptDialog />);

    expect(screen.getByText("Sign in to staging")).toBeInTheDocument();
    const field = screen.getByLabelText("ubuntu@staging.test's password:");
    expect(field).toHaveAttribute("type", "password");
    expect(field).toHaveFocus();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(answerPrompt).toHaveBeenCalledWith("p2", null);
  });

  it("keeps a typed password through a click outside; only Cancel or Escape cancels", () => {
    showing([PASSWORD]);
    render(<RemotePromptDialog />);
    const field = screen.getByLabelText("ubuntu@staging.test's password:");
    fireEvent.change(field, { target: { value: "hunter2" } });

    fireEvent.click(screen.getByRole("alertdialog").parentElement!);
    expect(answerPrompt).not.toHaveBeenCalled();
    expect(field).toHaveValue("hunter2");

    fireEvent.keyDown(field, { key: "Escape" });
    expect(answerPrompt).toHaveBeenCalledWith("p2", null);
  });

  it("sends what was typed when Enter is pressed", () => {
    showing([PASSWORD]);
    render(<RemotePromptDialog />);
    const field = screen.getByLabelText("ubuntu@staging.test's password:");

    fireEvent.change(field, { target: { value: "hunter2" } });
    fireEvent.keyDown(field, { key: "Enter" });

    expect(answerPrompt).toHaveBeenCalledTimes(1);
    expect(answerPrompt).toHaveBeenCalledWith("p2", "hunter2");
  });

  it("takes anything else ssh asks in a plain field", () => {
    showing([{ ...PASSWORD, kind: { kind: "other" }, text: "Verification code: " }]);
    render(<RemotePromptDialog />);

    expect(screen.getByText("Sign in to staging")).toBeInTheDocument();
    const field = screen.getByLabelText("Verification code:");
    expect(field).toHaveAttribute("type", "text");
    fireEvent.change(field, { target: { value: "123456" } });
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(answerPrompt).toHaveBeenCalledWith("p2", "123456");
  });

  const WINDOWS_NOTICE = "On Windows, Fleetify can't keep a password sign-in open. Add this server's key to ssh-agent to stay connected.";
  const WINDOWS_PASSPHRASE_NOTICE = "On Windows, every command signs in again. Fleetify keeps this passphrase in memory until you disconnect; add the key to ssh-agent to skip this.";

  it.each([
    ["password", PASSWORD, WINDOWS_NOTICE],
    ["passphrase", { ...PASSWORD, kind: { kind: "passphrase" }, text: "Enter passphrase for key '/home/me/.ssh/id_ed25519': " }, WINDOWS_PASSPHRASE_NOTICE],
  ] as const)("says what a %s on a connection without a master is good for", (_, prompt, notice) => {
    showing([{ ...prompt, direct: true }]);
    render(<RemotePromptDialog />);

    expect(screen.getByText(notice)).toBeInTheDocument();
  });

  it("leaves the notice out where the sign-in is kept, or for another question", () => {
    showing([PASSWORD]);
    const { unmount } = render(<RemotePromptDialog />);
    expect(screen.queryByText(WINDOWS_NOTICE)).toBeNull();
    unmount();

    showing([{ ...PASSWORD, direct: true, kind: { kind: "other" }, text: "Verification code: " }]);
    render(<RemotePromptDialog />);
    expect(screen.getByText("Sign in to staging")).toBeInTheDocument();
    expect(screen.queryByText(WINDOWS_NOTICE)).toBeNull();
  });

  it("does not open for a background reconnect prompt", () => {
    showing([{ ...PASSWORD, interactive: false }]);
    render(<RemotePromptDialog />);

    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("opens a background prompt once it is focused, before the others", () => {
    const background = { ...PASSWORD, id: "p3", interactive: false };
    showing([HOST_KEY, background], "p3");
    render(<RemotePromptDialog />);

    expect(screen.getByText("Sign in to staging")).toBeInTheDocument();
    expect(screen.queryByText("Trust this server?")).toBeNull();
  });
});
