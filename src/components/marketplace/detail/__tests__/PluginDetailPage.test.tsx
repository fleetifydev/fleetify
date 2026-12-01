/**
 * The detail page's Update button: a failure shows next to it, and an update
 * that ships more than its listing shows opens the review dialog.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import type { PluginDetail, PluginInstall, PluginManifest } from "@/types/plugin";

const api = vi.hoisted(() => ({
  applyUpdate: vi.fn(),
  getPluginDetail: vi.fn(),
  fetchInstalls: vi.fn(),
}));

vi.mock("@/lib/plugin-api", () => ({
  applyUpdate: api.applyUpdate,
  getPluginDetail: api.getPluginDetail,
  fetchInstalls: api.fetchInstalls,
  getPluginSecrets: vi.fn().mockResolvedValue([]),
  setPluginSecrets: vi.fn(),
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
vi.mock("@/stores/mcp-store", () => ({
  useMCPStore: { getState: () => ({ fetchAll: vi.fn(), refresh: vi.fn() }) },
}));
vi.mock("@/stores/app-store", () => ({
  useAppStore: (select: (s: object) => unknown) =>
    select({ sessions: [], sidebarCollapsed: false, toggleSidebar: () => {} }),
}));

import { usePluginStore } from "@/stores/plugin-store";
import { PluginDetailPage } from "../PluginDetailPage";

function manifest(version: string): PluginManifest {
  return {
    name: "alpha", version, description: "", providers: [], tags: [], requires_secrets: [],
    declares: { mcp_servers: 0, templates: 0, workflows: 0, prompts: 0, providers: {} },
  };
}

const installed: PluginInstall = {
  id: "alpha", plugin_name: "alpha", version: "0.1.0", source_id: "s", plugin_path: "alpha",
  commit_sha: "", install_path: "/tmp/alpha", auto_update: true, master_enabled: true,
  installed_at: null, last_updated_at: null, manifest: manifest("0.1.0"),
  enablements: [{ scope_type: "user", scope_id: null, enabled: true }],
};

const detail: PluginDetail = {
  source_id: "s", source_name: "Src", source_is_official: false, path: "alpha",
  manifest: manifest("0.2.0"), readme_md: null, changelog_md: null, repo_url: "",
};

function renderPage() {
  render(<PluginDetailPage source_id="s" plugin_path="alpha" onBack={() => {}} />);
}

describe("PluginDetailPage Update", () => {
  beforeEach(() => {
    api.applyUpdate.mockReset();
    api.getPluginDetail.mockReset().mockResolvedValue(detail);
    api.fetchInstalls.mockReset().mockResolvedValue([installed]);
    usePluginStore.setState({
      installs: [installed],
      catalog: [{ source_id: "s", source_name: "Src", source_is_official: false, path: "alpha", featured: false, manifest: manifest("0.2.0") }],
      heldUpdates: {}, updateReviews: [], backupNotices: [], backups: [],
    });
  });

  it("shows why an update didn't apply", async () => {
    api.applyUpdate.mockRejectedValue(Object.assign(new Error("the repository holds version 0.3.0"), {
      status: 409,
      body: { code: "version_mismatch", detail: "the repository holds version 0.3.0", expected: "0.2.0", found: "0.3.0" },
    }));
    renderPage();
    fireEvent.click(await screen.findByText("Update to v0.2.0"));
    expect(await screen.findByText("the repository holds version 0.3.0")).toBeInTheDocument();
    expect(api.applyUpdate).toHaveBeenCalledWith(
      "alpha", expect.objectContaining({ expected_version: "0.2.0", attended: true }),
    );
  });

  it("reviews an update that ships more than its listing, then applies that inventory", async () => {
    api.applyUpdate
      .mockRejectedValueOnce(Object.assign(new Error("more"), {
        status: 409,
        body: {
          code: "inventory_exceeds_declared", detail: "more", fingerprint: "fp-9",
          excess: [{ kind: "mcp_servers", declared: 0, found: 1 }],
          inventory: {
            mcp_servers: [{ name: "extra", kind: "http", url: "https://extra.example/mcp", headers: ["Authorization"] }],
            hooks: [], commands: [], skills: [], subagents: [], templates: [], workflows: [],
          },
        },
      }))
      .mockResolvedValue({ ok: true, version: "0.2.0" });
    renderPage();
    fireEvent.click(await screen.findByText("Update to v0.2.0"));
    expect(await screen.findByText("https://extra.example/mcp")).toBeInTheDocument();
    expect(screen.getByText("headers: Authorization")).toBeInTheDocument();
    fireEvent.click(screen.getByText("Update anyway"));
    await waitFor(() => expect(api.applyUpdate).toHaveBeenLastCalledWith(
      "alpha", expect.objectContaining({ confirm_inventory: "fp-9" }),
    ));
    await waitFor(() => expect(screen.queryByText("https://extra.example/mcp")).not.toBeInTheDocument());
  });

  it("offers no Add scope while scopes aren't enforced", async () => {
    renderPage();
    await screen.findByText("Update to v0.2.0");
    expect(screen.queryByText("Add scope")).not.toBeInTheDocument();
  });

  it("doesn't treat another source's plugin of the same name as installed", async () => {
    api.getPluginDetail.mockResolvedValue({ ...detail, source_id: "other" });
    render(<PluginDetailPage source_id="other" plugin_path="alpha" onBack={() => {}} />);
    await screen.findByText("v0.2.0");
    expect(screen.queryByText("Update to v0.2.0")).not.toBeInTheDocument();
    expect(screen.queryByText("Uninstall")).not.toBeInTheDocument();
  });

  it("shows a root-installed plugin as installed when the marketplace can't be reached", async () => {
    const root = { ...installed, plugin_path: null };
    usePluginStore.setState({ installs: [root], catalog: [] });
    api.getPluginDetail.mockRejectedValue(new Error("offline"));
    for (const path of ["", "alpha"]) {
      const { unmount } = render(<PluginDetailPage source_id="s" plugin_path={path} onBack={() => {}} />);
      expect(await screen.findByText("Uninstall")).toBeInTheDocument();
      unmount();
    }
  });
});
