/**
 * One saved server in Settings → Remote: where it is, how its connection
 * stands (live, from the store), what its last probe found, and what can be
 * done with it.
 */
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { escapeWasClaimed } from "@/hooks/use-escape-to-stop";
import {
  connectServer,
  deleteConnection,
  disconnectServer,
  probeServer,
  sshConfigHosts,
} from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { ConnectionCard } from "../connection-card";
import { agent, CONNECTED, probe, view } from "./fixtures";

vi.mock("@/lib/remote-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/remote-api")>()),
  connectServer: vi.fn(),
  disconnectServer: vi.fn(),
  probeServer: vi.fn(),
  deleteConnection: vi.fn(),
  sshConfigHosts: vi.fn(),
}));

const initial = useRemoteStore.getState();
let focusPrompt: Mock<(id: string | null) => void>;
let remove: Mock<(id: string) => void>;

beforeEach(() => {
  for (const fn of [connectServer, disconnectServer, probeServer, deleteConnection]) vi.mocked(fn).mockReset();
  vi.mocked(sshConfigHosts).mockReset().mockResolvedValue([]);
  focusPrompt = vi.fn();
  remove = vi.fn();
  useRemoteStore.setState({ ...initial, focusPrompt, remove }, true);
});

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const clickAndSettle = async (name: string) => {
  await act(async () => {
    click(name);
  });
};
const openMenu = () => click("Actions for staging");

describe("ConnectionCard", () => {
  it("shows where the server is and what it runs", () => {
    render(<ConnectionCard view={view({ state: CONNECTED, probe: probe() })} />);

    expect(screen.getByText("staging")).toBeInTheDocument();
    expect(screen.getByText("ubuntu@10.0.0.5 · Ubuntu 24.04 x86_64")).toBeInTheDocument();
    expect(screen.getByText("Connected · 34 ms")).toBeInTheDocument();
  });

  it("names a server from the ssh config by its alias", () => {
    render(<ConnectionCard view={view({ ssh_alias: "prod", host: null, user: null })} />);

    expect(screen.getByText("prod (from ~/.ssh/config)")).toBeInTheDocument();
    expect(screen.getByText("Not connected")).toBeInTheDocument();
  });

  it("shows what the probe found on the server", () => {
    const found = probe({
      agents: [
        agent("claude-code", { signed_in: true }),
        agent("codex-cli", { signed_in: false }),
        agent("opencode", { signed_in: null }),
        agent("kimi-code", { path: null, version: null }),
      ],
    });
    render(<ConnectionCard view={view({ state: CONNECTED, probe: found })} />);

    expect(screen.getByText("On this server:")).toBeInTheDocument();
    expect(screen.getByText("Claude Code ✓ signed in")).toBeInTheDocument();
    expect(screen.getByText("Codex — sign in")).toBeInTheDocument();
    expect(screen.getByText("OpenCode")).toBeInTheDocument();
    // Not installed there.
    expect(screen.queryByText(/Kimi Code/)).not.toBeInTheDocument();
  });

  it("lists the agents on a Windows server like on any other", () => {
    const found = probe({
      platform: "windows",
      os: "",
      arch: "",
      agents: [agent("claude-code", { signed_in: true })],
    });
    render(<ConnectionCard view={view({ state: CONNECTED, probe: found })} />);

    expect(screen.queryByText(/until Windows support lands/)).not.toBeInTheDocument();
    expect(screen.getByText("On this server:")).toBeInTheDocument();
    expect(screen.getByText("Claude Code ✓ signed in")).toBeInTheDocument();
  });

  it("shows what new sessions and commands default to", () => {
    render(<ConnectionCard view={view({ default_mode: "attach", policy: "read_only" })} />);
    expect(screen.getByText("New sessions: Attach · Commands: Read only")).toBeInTheDocument();
  });

  it("follows the live state the store holds", () => {
    useRemoteStore.setState({ states: { c1: CONNECTED } });
    render(<ConnectionCard view={view()} />);

    expect(screen.getByText("Connected · 34 ms")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Disconnect" })).toBeInTheDocument();
  });

  it("connects, disconnects and retries", async () => {
    vi.mocked(connectServer).mockResolvedValue(CONNECTED);
    vi.mocked(disconnectServer).mockResolvedValue({ kind: "disconnected" });

    const { rerender } = render(<ConnectionCard view={view()} />);
    await clickAndSettle("Connect");
    expect(connectServer).toHaveBeenCalledWith("c1");

    rerender(<ConnectionCard view={view({ state: CONNECTED })} />);
    await clickAndSettle("Disconnect");
    expect(disconnectServer).toHaveBeenCalledWith("c1");

    rerender(<ConnectionCard view={view({ state: { kind: "error", error: "unreachable", message: "Can't reach the server.", detail: "", retrying: false } })} />);
    await clickAndSettle("Retry");
    expect(connectServer).toHaveBeenCalledTimes(2);
  });

  it("opens the prompt of a server that needs the user", () => {
    render(<ConnectionCard view={view({ state: { kind: "needs_you", prompt_id: "p1" } })} />);
    expect(screen.getByText("Needs you")).toBeInTheDocument();

    click("Open");
    expect(focusPrompt).toHaveBeenCalledWith("p1");
  });

  it("says when Fleetify will try a dropped connection again", () => {
    const failed = { kind: "error", error: "unreachable", message: "Can't reach staging.", detail: "" } as const;
    const { rerender } = render(<ConnectionCard view={view({ state: { ...failed, retrying: true } })} />);
    expect(screen.getByText("Can't reach staging.")).toBeInTheDocument();
    expect(screen.getByText("Fleetify will try again shortly.")).toBeInTheDocument();

    rerender(<ConnectionCard view={view({ state: { ...failed, retrying: false } })} />);
    expect(screen.queryByText("Fleetify will try again shortly.")).not.toBeInTheDocument();
  });

  it("shows ssh's output under Details when connecting failed", () => {
    const detail = "debug1: Connecting to 10.0.0.5 port 22.\nubuntu@10.0.0.5: Permission denied (publickey).";
    render(<ConnectionCard view={view({ state: { kind: "error", error: "auth_failed", message: "Authentication failed.", detail, retrying: false } })} />);

    expect(screen.getByText("Authentication failed.")).toBeInTheDocument();
    const toggle = screen.getByRole("button", { name: "Details" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/Permission denied/)).not.toBeInTheDocument();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const output = screen.getByText(/Permission denied/);
    expect(output.tagName).toBe("PRE");
    expect(output).toHaveTextContent("debug1: Connecting to 10.0.0.5 port 22.");
    // Long output scrolls inside the card.
    expect(output).toHaveStyle({ overflow: "auto" });
  });

  it("probes again and edits from the menu", async () => {
    vi.mocked(probeServer).mockResolvedValue(probe());
    render(<ConnectionCard view={view()} />);

    openMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Probe again" }));
    });
    expect(probeServer).toHaveBeenCalledWith("c1");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    openMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Edit" }));
    });
    expect(screen.getByRole("dialog", { name: "Edit server" })).toBeInTheDocument();
    expect(screen.getByLabelText("Name")).toHaveValue("staging");
  });

  it("closes the menu on Escape and on a click outside", () => {
    render(<ConnectionCard view={view()} />);

    openMenu();
    const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    fireEvent(document.body, escape);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    // Closing the menu is all that Escape does: Settings stays open.
    expect(escapeWasClaimed(escape)).toBe(true);

    openMenu();
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("leaves an Escape to a dialog over the menu", () => {
    render(<ConnectionCard view={view()} />);
    openMenu();
    const cancelPrompt = vi.fn();
    render(<ConfirmDialog title="Trust this server?" confirmLabel="Trust and connect" onConfirm={vi.fn()} onCancel={cancelPrompt} zIndex={1100} />);

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(cancelPrompt).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("menu")).toBeInTheDocument();
  });

  it("removes a server once the user confirms", async () => {
    vi.mocked(deleteConnection).mockResolvedValue({ ok: true });
    render(<ConnectionCard view={view()} />);

    openMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: "Remove" }));
    const confirm = screen.getByRole("alertdialog", { name: "Remove staging?" });
    await act(async () => {
      fireEvent.click(within(confirm).getByRole("button", { name: "Remove" }));
    });

    expect(deleteConnection).toHaveBeenCalledWith("c1");
    expect(remove).toHaveBeenCalledWith("c1");
  });

  it("refuses to remove a server that sessions use", async () => {
    vi.mocked(deleteConnection).mockResolvedValue({ ok: false, sessions: [{ id: "s1", title: "api fix" }] });
    render(<ConnectionCard view={view()} />);

    openMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: "Remove" }));
    await act(async () => {
      fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Remove" }));
    });

    expect(screen.getByText("These sessions use staging: api fix")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(remove).not.toHaveBeenCalled();
  });
});
