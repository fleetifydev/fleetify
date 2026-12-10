/**
 * Settings → Remote: the user's saved servers with their live state, the
 * ssh config hosts not saved yet, and the way to add one.
 */
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { sshConfigHosts, type ConfigHost, type RemoteConnectionView } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { RemoteSection } from "../../remote-section";
import { CONNECTED, view } from "./fixtures";

vi.mock("@/lib/remote-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/remote-api")>()),
  sshConfigHosts: vi.fn(),
}));

const host = (alias: string): ConfigHost => ({ alias, host: null, user: null, port: null, identity_file: null });

const initial = useRemoteStore.getState();
let refresh: Mock<() => Promise<void>>;

beforeEach(() => {
  vi.mocked(sshConfigHosts).mockReset().mockResolvedValue([]);
  refresh = vi.fn(async () => {});
});

/** Renders the section over a store holding `connections`, and lets its
 *  reads land. */
async function show(connections: RemoteConnectionView[]) {
  useRemoteStore.setState({ ...initial, connections, loaded: true, refresh }, true);
  render(<RemoteSection />);
  await act(async () => {});
}

describe("RemoteSection", () => {
  it("lists servers with their live state", async () => {
    await show([view({ state: CONNECTED })]);

    expect(screen.getByText("Run agents on your servers, or let agents here work on them.")).toBeInTheDocument();
    expect(screen.getByText("staging")).toBeInTheDocument();
    expect(screen.getByText("Connected · 34 ms")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Disconnect" })).toBeInTheDocument();
    // The list is read again when the section opens.
    expect(refresh).toHaveBeenCalled();
  });

  it("says when there are no servers yet", async () => {
    await show([]);
    expect(screen.getByText("No servers yet.")).toBeInTheDocument();
  });

  it("opens an empty dialog from Add server", async () => {
    await show([]);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add server" }));
    });
    expect(screen.getByRole("dialog", { name: "Add server" })).toBeInTheDocument();
    expect(screen.getByLabelText("Name")).toHaveValue("");
  });

  it("offers ssh config hosts that aren't saved yet", async () => {
    vi.mocked(sshConfigHosts).mockResolvedValue([host("pi"), host("prod")]);
    // Saved meanwhile: the list's own copy wins over the config read.
    await show([view({ id: "c2", name: "prod", ssh_alias: "prod", host: null })]);

    expect(screen.getByText("Found in ~/.ssh/config:")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "prod" })).not.toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "pi" }));
    });

    expect(screen.getByRole("dialog", { name: "Add server" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "From SSH config" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("combobox", { name: "Host" })).toHaveValue("pi");
  });

  it("shows nothing from the ssh config when it has no new hosts", async () => {
    await show([view()]);
    expect(screen.queryByText("Found in ~/.ssh/config:")).not.toBeInTheDocument();
  });
});
