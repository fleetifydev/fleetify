/**
 * The dialog that adds a server or changes one: from the user's ssh config
 * or by hand, tested before it is saved, with the backend's own messages
 * under the form.
 */
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import {
  createConnection,
  sshConfigHosts,
  testConnection,
  updateConnection,
  type ConfigHost,
  type RemoteConnectionView,
} from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { ConnectionDialog } from "../connection-dialog";
import { agent, probe, view } from "./fixtures";

vi.mock("@/lib/remote-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/remote-api")>()),
  createConnection: vi.fn(),
  updateConnection: vi.fn(),
  testConnection: vi.fn(),
  sshConfigHosts: vi.fn(),
}));

const PI: ConfigHost = { alias: "pi", host: "192.168.1.20", user: "pi", port: 2222, identity_file: null };

const initial = useRemoteStore.getState();
let upsert: Mock<(v: RemoteConnectionView) => void>;
let onClose: Mock<() => void>;

beforeEach(() => {
  vi.mocked(createConnection).mockReset();
  vi.mocked(updateConnection).mockReset();
  vi.mocked(testConnection).mockReset();
  vi.mocked(sshConfigHosts).mockReset().mockResolvedValue([PI]);
  upsert = vi.fn();
  onClose = vi.fn();
  useRemoteStore.setState({ ...initial, upsert }, true);
});

/** Renders the dialog and lets its read of the ssh config land. */
async function open(props: { initial?: RemoteConnectionView; alias?: string } = {}) {
  render(<ConnectionDialog {...props} onClose={onClose} />);
  await act(async () => {});
}

const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
/** Clicks and lets the request it starts settle. */
const clickAndSettle = async (name: string) => {
  await act(async () => {
    click(name);
  });
};

describe("ConnectionDialog", () => {
  it("validates and saves a manual server", async () => {
    const saved = view();
    vi.mocked(createConnection).mockResolvedValue(saved);
    await open();

    expect(screen.getByRole("dialog", { name: "Add server" })).toBeInTheDocument();
    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    await clickAndSettle("Save");

    // Blank optional fields go as null, never "".
    expect(createConnection).toHaveBeenCalledWith({
      name: "staging",
      ssh_alias: null,
      host: "10.0.0.5",
      user: null,
      port: null,
      identity_file: null,
      default_path: null,
      default_mode: "run",
      policy: "ask",
      forward_api_keys: false,
    });
    expect(upsert).toHaveBeenCalledWith(saved);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("shows the backend's validation message", async () => {
    vi.mocked(createConnection).mockRejectedValue(new Error("That host name isn't valid."));
    await open();

    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "bad host");
    await clickAndSettle("Save");

    expect(screen.getByRole("alert")).toHaveTextContent("That host name isn't valid.");
    expect(upsert).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("refuses a port out of range without asking the backend", async () => {
    await open();

    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    type("Port", "70000");
    await clickAndSettle("Save");
    expect(screen.getByRole("alert")).toHaveTextContent("Ports run from 1 to 65535.");

    await clickAndSettle("Test connection");
    expect(createConnection).not.toHaveBeenCalled();
    expect(testConnection).not.toHaveBeenCalled();
  });

  it("saves a host from the ssh config, named after it", async () => {
    vi.mocked(createConnection).mockResolvedValue(view({ name: "pi", ssh_alias: "pi", host: null }));
    await open({ alias: "pi" });

    expect(screen.getByRole("radio", { name: "From SSH config" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("combobox", { name: "Host" })).toHaveValue("pi");
    expect(screen.getByLabelText("Name")).toHaveValue("pi");
    // What the config says about it.
    expect(screen.getByText("pi@192.168.1.20 · port 2222")).toBeInTheDocument();
    await clickAndSettle("Save");

    expect(createConnection).toHaveBeenCalledWith(
      expect.objectContaining({ name: "pi", ssh_alias: "pi", host: null, user: null, port: null }),
    );
  });

  it("saves the choices for new sessions, commands and API keys", async () => {
    vi.mocked(createConnection).mockResolvedValue(view());
    await open();

    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    type("User", "deploy");
    type("Port", "2222");
    type("Key file", "~/.ssh/id_ed25519");
    type("Default folder", "/srv/app");
    fireEvent.click(screen.getByRole("radio", { name: "Attach" }));
    fireEvent.click(screen.getByRole("radio", { name: "Read only" }));
    fireEvent.click(screen.getByRole("switch", { name: "Send my API keys to this server" }));
    await clickAndSettle("Save");

    expect(createConnection).toHaveBeenCalledWith({
      name: "staging",
      ssh_alias: null,
      host: "10.0.0.5",
      user: "deploy",
      port: 2222,
      identity_file: "~/.ssh/id_ed25519",
      default_path: "/srv/app",
      default_mode: "attach",
      policy: "read_only",
      forward_api_keys: true,
    });
  });

  it("sends only what changed, and null for a field the user cleared", async () => {
    const before = view({ default_path: "/srv/app", port: 2222 });
    const after = view({ policy: "full" });
    vi.mocked(updateConnection).mockResolvedValue(after);
    await open({ initial: before });

    expect(screen.getByRole("dialog", { name: "Edit server" })).toBeInTheDocument();
    expect(screen.getByLabelText("Host")).toHaveValue("10.0.0.5");
    expect(screen.getByLabelText("Port")).toHaveValue("2222");
    type("Default folder", "  ");
    fireEvent.click(screen.getByRole("radio", { name: "Full" }));
    await clickAndSettle("Save");

    expect(updateConnection).toHaveBeenCalledWith("c1", { default_path: null, policy: "full" });
    expect(upsert).toHaveBeenCalledWith(after);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes without a request when nothing changed", async () => {
    await open({ initial: view() });
    await clickAndSettle("Save");

    expect(updateConnection).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("tests the connection before it is saved", async () => {
    vi.mocked(testConnection).mockResolvedValue({ ok: true, probe: probe() });
    await open();

    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    await clickAndSettle("Test connection");

    expect(testConnection).toHaveBeenCalledWith(expect.objectContaining({ name: "staging", host: "10.0.0.5" }));
    expect(screen.getByText("Connected — Ubuntu 24.04 x86_64")).toBeInTheDocument();
    expect(createConnection).not.toHaveBeenCalled();
  });

  /** Tests the manual server `10.0.0.5`, finding `found`, then saves it
   *  as the backend returns `saved`. */
  async function testThenSave(found: ReturnType<typeof probe>, saved: RemoteConnectionView) {
    // The store's own upsert, so the saved server lands in it.
    useRemoteStore.setState({ ...initial }, true);
    vi.mocked(testConnection).mockResolvedValue({ ok: true, probe: found });
    vi.mocked(createConnection).mockResolvedValue(saved);
    await open();
    type("Name", "staging");
    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    await clickAndSettle("Test connection");
    await clickAndSettle("Save");
    return useRemoteStore.getState().connections.find((c) => c.id === saved.id);
  }

  it("shows what Test found on the server it saves, until the server is probed", async () => {
    const found = probe({ os: "Debian 12", agents: [agent("claude-code", { signed_in: true })] });
    // Saved, not connected: the backend has no probe of it yet.
    const saved = await testThenSave(found, view({ id: "c9", host: "10.0.0.5", user: null, probe: null }));
    expect(saved?.probe).toEqual(found);
  });

  it("keeps what Test found off a server saved with another destination", async () => {
    const saved = await testThenSave(probe(), view({ id: "c9", host: "10.0.0.6", user: null, probe: null }));
    expect(saved?.probe).toBeNull();
  });

  it("shows why a test failed, with ssh's output under Details", async () => {
    vi.mocked(testConnection).mockResolvedValue({
      ok: false,
      error: { kind: "auth_failed", message: "Authentication failed.", detail: "ubuntu@10.0.0.5: Permission denied (publickey)." },
    });
    await open();

    fireEvent.click(screen.getByRole("radio", { name: "Enter details" }));
    type("Host", "10.0.0.5");
    await clickAndSettle("Test connection");

    expect(screen.getByText("Authentication failed.")).toBeInTheDocument();
    click("Details");
    expect(screen.getByText("ubuntu@10.0.0.5: Permission denied (publickey).")).toBeInTheDocument();
  });

  it("closes on Escape, but leaves an Escape to the prompt above it", async () => {
    await open();
    const cancelPrompt = vi.fn();
    const { unmount } = render(
      <ConfirmDialog title="Sign in to the server" confirmLabel="Connect" onConfirm={vi.fn()} onCancel={cancelPrompt} zIndex={1100} />,
    );

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(cancelPrompt).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();

    unmount();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
