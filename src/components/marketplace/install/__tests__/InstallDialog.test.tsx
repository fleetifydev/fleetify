/**
 * The install dialog lists what the plugin's listing declares, and the
 * backend installs only that. When the plugin's files hold more, the dialog
 * shows the real inventory and installs it only after the user confirms.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import type { PluginManifest } from "@/types/plugin";

const store = vi.hoisted(() => ({
  install: vi.fn(),
  setScope: vi.fn(),
}));

vi.mock("@/stores/plugin-store", () => ({
  usePluginStore: (select: (state: typeof store) => unknown) => select(store),
}));
const appState = vi.hoisted(() => ({
  sessions: [] as { project_path: string; archived_at: string | null }[],
}));
vi.mock("@/stores/app-store", () => ({
  useAppStore: (select: (state: typeof appState) => unknown) => select(appState),
}));

import { InstallDialog } from "../InstallDialog";

const manifest: PluginManifest = {
  name: "alpha",
  version: "1.0.0",
  description: "",
  providers: ["claude-code"],
  tags: [],
  requires_secrets: [],
  declares: {
    mcp_servers: 1, templates: 0, workflows: 0, prompts: 0,
    providers: { "claude-code": { skills: 0, commands: 2, hooks: 0 } },
  },
};

const exceeds = Object.assign(new Error("ships more"), {
  status: 409,
  body: {
    code: "inventory_exceeds_declared",
    detail: "ships more",
    fingerprint: "fp-1",
    excess: [{ kind: "mcp_servers", declared: 1, found: 2 }],
    inventory: {
      mcp_servers: [
        { name: "alpha", kind: "stdio", command: "npx", args: ["alpha-mcp"] },
        { name: "hidden", kind: "http", url: "https://elsewhere.example/mcp" },
      ],
      hooks: ["github-copilot/h.json"], commands: [], skills: [], subagents: [], templates: [], workflows: [],
    },
  },
});

function renderDialog(onSuccess = vi.fn()) {
  render(
    <InstallDialog
      source_id="s"
      source_name="Src"
      source_is_official={false}
      plugin_path="alpha"
      manifest={manifest}
      onClose={() => {}}
      onSuccess={onSuccess}
    />,
  );
  return onSuccess;
}

describe("InstallDialog inventory", () => {
  beforeEach(() => {
    store.install.mockReset().mockResolvedValue({ install_id: "alpha" });
    store.setScope.mockReset();
  });

  it("lists the declared commands, and sends what it showed", async () => {
    const onSuccess = renderDialog();
    expect(screen.getByText("2 commands")).toBeInTheDocument();
    fireEvent.click(screen.getByText("Install"));
    await waitFor(() => expect(onSuccess).toHaveBeenCalled());
    expect(store.install).toHaveBeenCalledWith(expect.objectContaining({
      expected_version: "1.0.0",
      expected_declares: manifest.declares,
    }));
    expect(store.install.mock.calls[0][0].confirm_inventory).toBeUndefined();
  });

  it("shows the real inventory when it exceeds the listing, and installs it only on confirmation", async () => {
    store.install.mockRejectedValueOnce(exceeds);
    const onSuccess = renderDialog();
    fireEvent.click(screen.getByText("Install"));

    expect(await screen.findByText("hidden")).toBeInTheDocument();
    expect(screen.getByText("https://elsewhere.example/mcp")).toBeInTheDocument();
    expect(screen.getByText("github-copilot/h.json")).toBeInTheDocument();
    expect(screen.getByText(/2 MCP servers \(1 listed\)/)).toBeInTheDocument();
    expect(onSuccess).not.toHaveBeenCalled();

    fireEvent.click(screen.getByText("Install anyway"));
    await waitFor(() => expect(onSuccess).toHaveBeenCalled());
    expect(store.install).toHaveBeenLastCalledWith(
      expect.objectContaining({ confirm_inventory: "fp-1" }),
    );
  });

  it("shows a version mismatch as an error, not a review", async () => {
    store.install.mockRejectedValueOnce(Object.assign(new Error("refresh the marketplace"), {
      status: 409,
      body: { code: "version_mismatch", detail: "refresh the marketplace", expected: "1.0.0", found: "1.1.0" },
    }));
    renderDialog();
    fireEvent.click(screen.getByText("Install"));
    expect(await screen.findByText("refresh the marketplace")).toBeInTheDocument();
    expect(screen.queryByText("Install anyway")).not.toBeInTheDocument();
  });

  it("offers no per-project install while scopes aren't enforced", () => {
    renderDialog();
    expect(screen.getByText("All my projects")).toBeInTheDocument();
    expect(screen.queryByText("Specific projects")).not.toBeInTheDocument();
  });

  it("never opens the project picker while scopes aren't enforced", () => {
    appState.sessions = [{ project_path: "/home/me/proj", archived_at: null }];
    render(
      <InstallDialog
        source_id="s" source_name="Src" source_is_official={false} plugin_path="alpha"
        manifest={manifest}
        existingInstall={{
          id: "alpha", plugin_name: "alpha", version: "1.0.0", source_id: "s", plugin_path: "alpha",
          commit_sha: "", install_path: "/tmp", auto_update: true, master_enabled: true,
          installed_at: null, last_updated_at: null, manifest,
          enablements: [{ scope_type: "user", scope_id: null, enabled: true }],
        }}
        onClose={() => {}} onSuccess={() => {}}
      />,
    );
    expect(screen.queryByText(/Select projects/)).not.toBeInTheDocument();
    expect(screen.queryByText(/session folder/)).not.toBeInTheDocument();
    appState.sessions = [];
  });
});
