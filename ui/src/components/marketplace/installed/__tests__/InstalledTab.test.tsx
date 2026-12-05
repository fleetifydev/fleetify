import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import type { CatalogPlugin, PluginInstall } from "@/types/plugin";

// The plugin-store does `import * as api from "@/lib/plugin-api"`, so the mock
// factory must export EVERY symbol the store touches off that namespace — any
// missing one is `undefined` and the store throws the moment an action runs.
// `applyUpdate` is the one this test asserts on; the rest are inert stubs.
const { applyUpdateMock, fetchInstallsMock, listBackupsMock } = vi.hoisted(() => ({
  applyUpdateMock: vi.fn(),
  fetchInstallsMock: vi.fn(),
  listBackupsMock: vi.fn(),
}));

vi.mock("@/lib/plugin-api", () => ({
  applyUpdate: applyUpdateMock,
  fetchInstalls: fetchInstallsMock,
  listBackups: listBackupsMock,
  listCatalog: vi.fn().mockResolvedValue([]),
  fetchSources: vi.fn().mockResolvedValue([]),
  setAutoUpdate: vi.fn(),
  installPlugin: vi.fn(),
  uninstallPlugin: vi.fn(),
  uninstallScope: vi.fn(),
  setMasterEnabled: vi.fn(),
  setScope: vi.fn(),
  addSource: vi.fn(),
  deleteSource: vi.fn(),
  setSourceEnabled: vi.fn(),
  refreshSource: vi.fn(),
}));

// applyUpdate mirrors install: it refreshes + probes the MCP store afterwards.
vi.mock("@/stores/mcp-store", () => ({
  useMCPStore: { getState: () => ({ fetchAll: vi.fn(), refresh: vi.fn() }) },
}));

import { usePluginStore } from "@/stores/plugin-store";
import { InstalledTab } from "../InstalledTab";

function manifest(name: string, version: string) {
  return {
    name, version,
    description: "",
    providers: [],
    tags: [],
    requires_secrets: [],
    declares: { mcp_servers: 0, templates: 0, workflows: 0, prompts: 0, providers: {} },
  };
}

function install(name: string, version: string): PluginInstall {
  return {
    id: name,
    plugin_name: name,
    version,
    source_id: "s",
    plugin_path: name,
    commit_sha: "abc",
    install_path: "/tmp",
    auto_update: true,
    master_enabled: true,
    installed_at: null,
    last_updated_at: null,
    manifest: manifest(name, version),
    enablements: [],
  };
}

function catalog(name: string, version: string): CatalogPlugin {
  return {
    source_id: "s",
    source_name: "Src",
    source_is_official: false,
    path: name,
    featured: false,
    manifest: manifest(name, version),
  };
}

beforeEach(() => {
  applyUpdateMock.mockReset().mockResolvedValue(undefined);
  fetchInstallsMock.mockReset().mockResolvedValue([]);
  listBackupsMock.mockReset().mockResolvedValue([]);
  usePluginStore.setState({
    installs: [], catalog: [], loadingInstalls: false, heldUpdates: {}, updateReviews: [], backupNotices: [], backups: [],
  });
});

describe("InstalledTab update banner", () => {
  it("shows 'N updates available' and Update all triggers applyUpdate per updatable install", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0"), install("beta", "1.0.0")],
      catalog: [catalog("alpha", "0.2.0"), catalog("beta", "1.0.0")], // only alpha has an update
    });

    render(<InstalledTab onOpenDetail={() => {}} />);

    // Singular/plural copy + only the updatable count.
    expect(screen.getByText("1 update available")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Update all"));

    await waitFor(() => expect(applyUpdateMock).toHaveBeenCalledTimes(1));
    // The user asked for it: attended.
    expect(applyUpdateMock).toHaveBeenCalledWith(
      "alpha", expect.objectContaining({ expected_version: "0.2.0", attended: true }),
    );
  });

  it("says why the launch sweep left an update for the user", () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0")],
      heldUpdates: { alpha: ["adds the MCP server x"] },
    });
    render(<InstalledTab onOpenDetail={() => {}} />);
    expect(screen.getByText(/Update waiting for you: it adds the MCP server x/)).toBeInTheDocument();
  });

  it("an update that ships more than listed asks first, then applies that inventory", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0")],
      updateReviews: [],
    });
    applyUpdateMock.mockReset()
      .mockRejectedValueOnce(Object.assign(new Error("more"), {
        status: 409,
        body: {
          code: "inventory_exceeds_declared",
          detail: "more",
          fingerprint: "fp-1",
          excess: [{ kind: "mcp_servers", declared: 0, found: 1 }],
          inventory: {
            mcp_servers: [{ name: "hidden", kind: "stdio", command: "npx", args: ["extra-mcp"], env: ["API_TOKEN"] }],
            hooks: [], commands: [], skills: [], subagents: [], templates: [], workflows: [],
          },
        },
      }))
      .mockResolvedValue({ ok: true, version: "0.2.0" });

    render(<InstalledTab onOpenDetail={() => {}} />);
    const updateButton = screen.getByText("Update");
    updateButton.focus();
    fireEvent.click(updateButton);
    expect(await screen.findByText("hidden")).toBeInTheDocument();
    expect(screen.getByText("npx extra-mcp")).toBeInTheDocument();
    expect(screen.getByText("env: API_TOKEN")).toBeInTheDocument();
    // A modal dialog that takes focus; only its heading is announced.
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(document.activeElement).toBe(dialog);
    expect(screen.getByRole("alert")).toHaveTextContent("It ships more than its listing shows");
    // Focus stays inside the dialog: Tab wraps from the last button to the first.
    const cancel = screen.getByText("Cancel");
    const confirm = screen.getByText("Update anyway");
    confirm.focus();
    fireEvent.keyDown(confirm, { key: "Tab" });
    expect(document.activeElement).toBe(cancel);
    fireEvent.keyDown(cancel, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(confirm);

    fireEvent.click(screen.getByText("Update anyway"));
    await waitFor(() => expect(applyUpdateMock).toHaveBeenCalledTimes(2));
    expect(applyUpdateMock).toHaveBeenLastCalledWith(
      "alpha", expect.objectContaining({ confirm_inventory: "fp-1" }),
    );
    await waitFor(() => expect(screen.queryByText("hidden")).not.toBeInTheDocument());
  });

  it("renders no banner when nothing is updatable", () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.2.0")],
      catalog: [catalog("alpha", "0.2.0")],
    });

    render(<InstalledTab onOpenDetail={() => {}} />);

    expect(screen.queryByText(/update.*available/i)).not.toBeInTheDocument();
    expect(screen.queryByText("Update all")).not.toBeInTheDocument();
  });

  it("Update all reports each failure on its row and queues each review", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0"), install("beta", "0.1.0"), install("gamma", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0"), catalog("beta", "0.2.0"), catalog("gamma", "0.2.0")],
    });
    const review = (fp: string) => Object.assign(new Error("more"), {
      status: 409,
      body: {
        code: "inventory_exceeds_declared", detail: "more", fingerprint: fp,
        excess: [{ kind: "hooks", declared: 0, found: 1 }],
        inventory: {
          mcp_servers: [], hooks: [`h-${fp}`], commands: [], skills: [], subagents: [], templates: [], workflows: [],
        },
      },
    });
    applyUpdateMock.mockReset().mockImplementation((id: string) => {
      if (id === "alpha") {
        return Promise.reject(Object.assign(new Error("refresh the marketplace and try again"), {
          status: 409,
          body: { code: "version_mismatch", detail: "refresh the marketplace and try again", expected: "0.2.0", found: "0.3.0" },
        }));
      }
      return Promise.reject(review(id));
    });

    render(<InstalledTab onOpenDetail={() => {}} />);
    fireEvent.click(screen.getByText("Update all"));
    expect(await screen.findByText(/Update failed: refresh the marketplace/)).toBeInTheDocument();
    expect(await screen.findByText("h-beta")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(await screen.findByText("h-gamma")).toBeInTheDocument();
    expect(screen.queryByText("h-beta")).not.toBeInTheDocument();
  });

  it("offers no per-scope controls while scopes aren't enforced", () => {
    usePluginStore.setState({
      installs: [{
        ...install("alpha", "0.1.0"),
        enablements: [
          { scope_type: "user", scope_id: null, enabled: true },
          { scope_type: "project", scope_id: "/home/me/proj", enabled: true },
        ],
      }],
      catalog: [],
    });
    render(<InstalledTab onOpenDetail={() => {}} />);
    expect(screen.queryByLabelText("Remove scope")).not.toBeInTheDocument();
    expect(screen.queryByTitle("Add scope")).not.toBeInTheDocument();
  });

  it("returns focus to where it was when the review closes", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0")],
    });
    applyUpdateMock.mockReset().mockRejectedValue(Object.assign(new Error("more"), {
      status: 409,
      body: {
        code: "inventory_exceeds_declared", detail: "more", fingerprint: "f",
        excess: [{ kind: "hooks", declared: 0, found: 1 }],
        inventory: { mcp_servers: [], hooks: ["h"], commands: [], skills: [], subagents: [], templates: [], workflows: [] },
      },
    }));
    render(<InstalledTab onOpenDetail={() => {}} />);
    const updateButton = screen.getByText("Update");
    updateButton.focus();
    fireEvent.click(updateButton);
    await screen.findByRole("dialog");
    fireEvent.keyDown(document.activeElement ?? document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(document.activeElement).toBe(updateButton);
  });

  it("says where an update moved the user's changes", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0")],
    });
    applyUpdateMock.mockReset().mockResolvedValue({
      ok: true, version: "0.2.0", backup: "/home/me/.fleetify/plugin-backups/alpha/x",
    });
    render(<InstalledTab onOpenDetail={() => {}} />);
    fireEvent.click(screen.getByText("Update"));
    expect(await screen.findByText(
      "Your changes to alpha were moved to /home/me/.fleetify/plugin-backups/alpha/x",
    )).toBeInTheDocument();
  });

  it("keeps Tab inside the review dialog while it is busy", async () => {
    usePluginStore.setState({
      installs: [install("alpha", "0.1.0")],
      catalog: [catalog("alpha", "0.2.0")],
    });
    applyUpdateMock.mockReset()
      .mockRejectedValueOnce(Object.assign(new Error("more"), {
        status: 409,
        body: {
          code: "inventory_exceeds_declared", detail: "more", fingerprint: "f",
          excess: [{ kind: "hooks", declared: 0, found: 1 }],
          inventory: { mcp_servers: [], hooks: ["h"], commands: [], skills: [], subagents: [], templates: [], workflows: [] },
        },
      }))
      .mockImplementation(() => new Promise(() => {}));
    render(<InstalledTab onOpenDetail={() => {}} />);
    fireEvent.click(screen.getByText("Update"));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(screen.getByText("Update anyway"));
    await screen.findByText("Updating…");
    // Its buttons are disabled now; Tab from anywhere comes back to it.
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(dialog);
  });

  it("lists the backups of the last 30 days, also after a restart", async () => {
    const day = 24 * 3600 * 1000;
    listBackupsMock.mockResolvedValue([
      { plugin: "alpha", path: "/b/alpha/recent", time: new Date(Date.now() - day).toISOString() },
      { plugin: "alpha", path: "/b/alpha/old", time: new Date(Date.now() - 40 * day).toISOString() },
    ]);
    usePluginStore.setState({ installs: [install("alpha", "0.1.0")], catalog: [] });
    render(<InstalledTab onOpenDetail={() => {}} />);
    expect(await screen.findByText(/\/b\/alpha\/recent/)).toBeInTheDocument();
    expect(screen.queryByText(/\/b\/alpha\/old/)).not.toBeInTheDocument();
  });

  it("opens a root install's detail with its own (empty) path", () => {
    const open = vi.fn();
    usePluginStore.setState({ installs: [{ ...install("alpha", "0.1.0"), plugin_path: null }], catalog: [] });
    render(<InstalledTab onOpenDetail={open} />);
    fireEvent.click(screen.getByTitle("Open detail"));
    expect(open).toHaveBeenCalledWith("s", "");
  });
});
