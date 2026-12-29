/**
 * The source picker's Remote tab: the user's saved servers with their live
 * state, and a folder browser on the one picked, connecting it first when it
 * isn't connected.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { CONNECTED, probe, view } from "@/components/settings/remote/__tests__/fixtures";
import { connectServer, listServerDir, type RemoteDirListing } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { RemoteSshPanel } from "../remote-ssh-panel";

vi.mock("@/lib/remote-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/remote-api")>()),
  connectServer: vi.fn(),
  listServerDir: vi.fn(),
}));

const APP: RemoteDirListing = {
  path: "/srv/app",
  entries: [
    { name: "my project", type: "folder", size: null },
    { name: "src", type: "folder", size: null },
    { name: "README.md", type: "file", size: 120 },
  ],
};
const SRC: RemoteDirListing = {
  path: "/srv/app/src",
  entries: [{ name: "main.rs", type: "file", size: 40 }],
};

/** The listing the server would send for each folder asked for. */
function serverFolders(byPath: Record<string, RemoteDirListing>) {
  vi.mocked(listServerDir).mockImplementation(async (_id, path) => {
    const listing = byPath[path ?? "(default)"];
    if (!listing) throw new Error(`No such folder: ${path}`);
    return listing;
  });
}

/** A promise the test settles by hand. */
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => { resolve = r; });
  return { promise, resolve };
}

const initial = useRemoteStore.getState();

beforeEach(() => {
  vi.mocked(connectServer).mockReset();
  vi.mocked(listServerDir).mockReset();
  useRemoteStore.setState(
    { ...initial, loaded: true, connections: [], refresh: vi.fn().mockResolvedValue(undefined) },
    true,
  );
});

function showServers(...views: ReturnType<typeof view>[]) {
  useRemoteStore.setState({ connections: views });
}

const server = (name: string) => screen.getByRole("button", { name: new RegExp(`^${name}\\b`) });

describe("RemoteSshPanel", () => {
  it("lists saved servers and opens Settings from Manage servers", () => {
    showServers(view({ id: "c1", name: "staging" }), view({ id: "c2", name: "prod", state: CONNECTED }));
    const opened = vi.fn();
    window.addEventListener("fleet:open-settings", opened);
    render(<RemoteSshPanel onPick={() => {}} />);

    expect(server("staging")).toHaveTextContent("Not connected");
    expect(server("prod")).toHaveTextContent("Connected · 34 ms");
    fireEvent.click(screen.getByRole("button", { name: "Manage servers…" }));

    expect(opened).toHaveBeenCalledTimes(1);
    expect((opened.mock.calls[0]![0] as CustomEvent).detail).toEqual({ tab: "Remote" });
    window.removeEventListener("fleet:open-settings", opened);
  });

  it("says when Fleetify will try a server again", () => {
    const failed = { kind: "error", error: "unreachable", message: "Can't reach staging.", detail: "" } as const;
    showServers(view({ id: "c1", name: "staging", state: { ...failed, retrying: true } }), view({ id: "c2", name: "prod", state: { ...failed, retrying: false } }));
    render(<RemoteSshPanel onPick={() => {}} />);

    expect(server("staging")).toHaveTextContent("Fleetify will try again shortly.");
    expect(server("prod")).not.toHaveTextContent("Fleetify will try again shortly.");
  });

  it("offers Manage servers when there are no saved servers", () => {
    const opened = vi.fn();
    window.addEventListener("fleet:open-settings", opened);
    render(<RemoteSshPanel onPick={() => {}} />);

    expect(screen.getByText("No saved servers yet.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Manage servers…" }));

    expect((opened.mock.calls[0]![0] as CustomEvent).detail).toEqual({ tab: "Remote" });
    window.removeEventListener("fleet:open-settings", opened);
  });

  it("says when the servers can't be read, with a retry", async () => {
    const refresh = vi.fn().mockRejectedValueOnce(new Error("The backend isn't running.")).mockResolvedValue(undefined);
    useRemoteStore.setState({ loaded: false, refresh });
    render(<RemoteSshPanel onPick={() => {}} />);

    expect(await screen.findByText("Couldn't load your servers: The backend isn't running.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(refresh).toHaveBeenCalledTimes(2);
    expect(await screen.findByText("Loading servers…")).toBeInTheDocument();
  });

  it("connects a disconnected server before browsing it", async () => {
    showServers(view({ id: "c1", name: "staging" }));
    vi.mocked(connectServer).mockResolvedValue(CONNECTED);
    serverFolders({ "(default)": APP });
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));

    expect(await screen.findByRole("button", { name: "src" })).toBeInTheDocument();
    expect(connectServer).toHaveBeenCalledWith("c1");
    expect(listServerDir).toHaveBeenCalledWith("c1", null);
    expect(vi.mocked(connectServer).mock.invocationCallOrder[0]!)
      .toBeLessThan(vi.mocked(listServerDir).mock.invocationCallOrder[0]!);
    expect(screen.getByText("README.md")).toBeInTheDocument();
  });

  it("browses a connected server without connecting again", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    serverFolders({ "(default)": APP });
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));

    expect(await screen.findByRole("button", { name: "src" })).toBeInTheDocument();
    expect(connectServer).not.toHaveBeenCalled();
  });

  it("says the server is waiting for the user while ssh asks", async () => {
    showServers(view({ id: "c1", name: "staging" }));
    vi.mocked(connectServer).mockReturnValue(new Promise(() => {}));
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));
    act(() => useRemoteStore.setState({ states: { c1: { kind: "needs_you", prompt_id: "p1" } } }));

    expect(screen.getByText("Waiting for you to sign in…")).toBeInTheDocument();
    expect(listServerDir).not.toHaveBeenCalled();
  });

  it("opens the waiting sign-in from the picker", () => {
    const focusPrompt = vi.fn();
    useRemoteStore.setState({ focusPrompt });
    showServers(view({ id: "c1", name: "staging" }));
    vi.mocked(connectServer).mockReturnValue(new Promise(() => {}));
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));
    act(() => useRemoteStore.setState({ states: { c1: { kind: "needs_you", prompt_id: "p1" } } }));
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));

    expect(focusPrompt).toHaveBeenCalledWith("p1");
  });

  it("offers the sign-in a reconnect waits on while a folder is shown", async () => {
    const focusPrompt = vi.fn();
    useRemoteStore.setState({ focusPrompt });
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    serverFolders({ "(default)": APP });
    render(<RemoteSshPanel onPick={() => {}} />);
    fireEvent.click(server("staging"));
    await screen.findByRole("button", { name: "src" });

    // The connection dropped; its reconnect asks in the background.
    act(() => useRemoteStore.setState({ states: { c1: { kind: "needs_you", prompt_id: "p2" } } }));
    expect(screen.getByText("Waiting for you to sign in…")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));

    expect(focusPrompt).toHaveBeenCalledWith("p2");
    expect(screen.getByRole("button", { name: "src" })).toBeInTheDocument();
  });

  it("navigates into folders and back up", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    serverFolders({ "(default)": APP, "/srv/app": APP, "/srv/app/src": SRC, "/srv": { path: "/srv", entries: [] } });
    render(<RemoteSshPanel onPick={() => {}} />);
    fireEvent.click(server("staging"));

    fireEvent.click(await screen.findByRole("button", { name: "src" }));
    expect(await screen.findByText("main.rs")).toBeInTheDocument();
    expect(listServerDir).toHaveBeenLastCalledWith("c1", "/srv/app/src");

    fireEvent.click(screen.getByRole("button", { name: ".." }));
    expect(await screen.findByRole("button", { name: "my project" })).toBeInTheDocument();
    expect(listServerDir).toHaveBeenLastCalledWith("c1", "/srv/app");

    // A name with a space is sent as it is shown.
    fireEvent.click(screen.getByRole("button", { name: "my project" }));
    await waitFor(() => expect(listServerDir).toHaveBeenLastCalledWith("c1", "/srv/app/my project"));
  });

  it("goes to a folder from its breadcrumb", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    serverFolders({ "(default)": APP, "/srv": { path: "/srv", entries: [{ name: "app", type: "folder", size: null }] } });
    render(<RemoteSshPanel onPick={() => {}} />);
    fireEvent.click(server("staging"));

    const crumbs = () =>
      within(screen.getByRole("navigation", { name: "Folder path" })).getAllByRole("button").map((b) => b.textContent);
    await waitFor(() => expect(crumbs()).toEqual(["/", "srv", "app"]));
    fireEvent.click(screen.getByRole("button", { name: "srv" }));

    await waitFor(() => expect(crumbs()).toEqual(["/", "srv"]));
    expect(screen.getByRole("button", { name: "app" })).toBeInTheDocument();
    expect(listServerDir).toHaveBeenLastCalledWith("c1", "/srv");
  });

  it("shows the server's home as ~ in the folder path", async () => {
    const home = probe({ home: "/home/ubuntu" });
    showServers(view({ id: "c1", name: "staging", state: CONNECTED, probe: home }));
    useRemoteStore.setState({ probes: { c1: home } });
    serverFolders({
      "(default)": { path: "/home/ubuntu/projects/app", entries: [] },
      "/home/ubuntu": { path: "/home/ubuntu", entries: [{ name: "projects", type: "folder", size: null }] },
      "/home": { path: "/home", entries: [{ name: "ubuntu", type: "folder", size: null }] },
    });
    render(<RemoteSshPanel onPick={() => {}} />);
    fireEvent.click(server("staging"));

    const crumbs = () =>
      within(screen.getByRole("navigation", { name: "Folder path" })).getAllByRole("button").map((b) => b.textContent);
    await waitFor(() => expect(crumbs()).toEqual(["~", "projects", "app"]));
    fireEvent.click(screen.getByRole("button", { name: "~" }));
    await waitFor(() => expect(crumbs()).toEqual(["~"]));
    expect(listServerDir).toHaveBeenLastCalledWith("c1", "/home/ubuntu");

    // Outside the home, the whole path.
    fireEvent.click(screen.getByRole("button", { name: ".." }));
    await waitFor(() => expect(crumbs()).toEqual(["/", "home"]));
  });

  it("shows the server's error with a retry", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    vi.mocked(listServerDir).mockRejectedValueOnce(new Error("Can't reach staging."));
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));

    const error = await screen.findByRole("alert");
    expect(error).toHaveTextContent("Can't reach staging.");
    // Nothing was listed yet: the error stands alone, with a way back.
    expect(within(error).getByRole("button", { name: "Back to servers" })).toBeInTheDocument();
    serverFolders({ "(default)": APP });
    fireEvent.click(within(error).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "src" })).toBeInTheDocument();
    expect(listServerDir).toHaveBeenCalledTimes(2);
  });

  it("keeps the last folder listed when the next one fails to open", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    const SRV: RemoteDirListing = {
      path: "/srv",
      entries: [{ name: "app", type: "folder", size: null }, { name: "secret", type: "folder", size: null }],
    };
    serverFolders({ "(default)": SRV });
    render(<RemoteSshPanel onPick={() => {}} />);
    fireEvent.click(server("staging"));

    fireEvent.click(await screen.findByRole("button", { name: "secret" }));

    const error = await screen.findByRole("alert");
    expect(error).toHaveTextContent("No such folder: /srv/secret");
    expect(screen.getByRole("button", { name: "app" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: ".." })).toBeInTheDocument();
    expect(within(error).queryByRole("button", { name: "Back to servers" })).not.toBeInTheDocument();
    fireEvent.click(within(error).getByRole("button", { name: "Retry" }));
    expect(listServerDir).toHaveBeenLastCalledWith("c1", "/srv/secret");
  });

  it("shows why connecting failed, with a retry that connects again", async () => {
    showServers(view({ id: "c1", name: "staging" }));
    vi.mocked(connectServer).mockResolvedValueOnce({
      kind: "error", error: "unreachable", message: "Can't reach staging.", detail: "", retrying: false,
    });
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));

    expect(await screen.findByText("Can't reach staging.")).toBeInTheDocument();
    expect(listServerDir).not.toHaveBeenCalled();
    vi.mocked(connectServer).mockResolvedValueOnce(CONNECTED);
    serverFolders({ "(default)": APP });
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "src" })).toBeInTheDocument();
    expect(connectServer).toHaveBeenCalledTimes(2);
  });

  it("ignores a slow listing once the user picked another server", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }), view({ id: "c2", name: "prod", state: CONNECTED }));
    const slow = deferred<RemoteDirListing>();
    vi.mocked(listServerDir).mockImplementation((id) =>
      id === "c1" ? slow.promise : Promise.resolve({ path: "/home/prod", entries: [{ name: "deploy", type: "folder", size: null }] }));
    render(<RemoteSshPanel onPick={() => {}} />);

    fireEvent.click(server("staging"));
    fireEvent.click(screen.getByRole("button", { name: "Back to servers" }));
    fireEvent.click(server("prod"));
    expect(await screen.findByRole("button", { name: "deploy" })).toBeInTheDocument();
    await act(async () => slow.resolve(APP));

    expect(screen.getByRole("button", { name: "deploy" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "src" })).not.toBeInTheDocument();
  });

  it("shows Run in this folder disabled, with the reason, for a session that can't run on servers", async () => {
    showServers(view({ id: "c1", name: "staging", state: CONNECTED }));
    serverFolders({ "(default)": APP });
    const onPick = vi.fn();
    render(<RemoteSshPanel onPick={onPick} runRefusal="This session has already started here." />);
    fireEvent.click(server("staging"));
    await screen.findByRole("button", { name: "src" });

    const use = screen.getByRole("button", { name: "Run in this folder" });
    expect(use).toBeDisabled();
    expect(use).toHaveAttribute("title", "This session has already started here.");
    fireEvent.click(use);
    expect(onPick).not.toHaveBeenCalled();
  });
});
