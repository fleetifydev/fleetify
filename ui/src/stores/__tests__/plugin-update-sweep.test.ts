import { describe, it, expect, vi, beforeEach } from "vitest";

const { applyUpdateMock, fetchInstallsMock, listCatalogMock, uninstallMock, setMasterEnabledMock } = vi.hoisted(() => ({
  applyUpdateMock: vi.fn(),
  fetchInstallsMock: vi.fn(),
  listCatalogMock: vi.fn(),
  uninstallMock: vi.fn(),
  setMasterEnabledMock: vi.fn(),
}));
const { installPluginMock, listBackupsMock } = vi.hoisted(() => ({
  installPluginMock: vi.fn(),
  listBackupsMock: vi.fn(),
}));

// The plugin-store does `import * as api from "@/lib/plugin-api"`, so the mock
// factory must export EVERY symbol the store touches off that namespace — any
// missing one is `undefined` and the store throws the moment an action calls it.
vi.mock("@/lib/plugin-api", () => ({
  applyUpdate: applyUpdateMock,
  fetchInstalls: fetchInstallsMock,
  listCatalog: listCatalogMock,
  fetchSources: vi.fn().mockResolvedValue([]),
  setAutoUpdate: vi.fn(),
  installPlugin: installPluginMock,
  listBackups: listBackupsMock,
  uninstallPlugin: uninstallMock,
  uninstallScope: vi.fn(),
  setMasterEnabled: setMasterEnabledMock,
  setScope: vi.fn(),
  addSource: vi.fn(),
  deleteSource: vi.fn(),
  setSourceEnabled: vi.fn(),
  refreshSource: vi.fn(),
}));

// applyUpdate mirrors install, which refreshes the MCP store after the mutation.
vi.mock("@/stores/mcp-store", () => ({
  useMCPStore: { getState: () => ({ fetchAll: vi.fn(), refresh: vi.fn() }) },
}));

import { usePluginStore, updatesFor } from "../plugin-store";

const install = (over: any) => ({
  id: over.plugin_name, plugin_name: over.plugin_name, version: over.version,
  source_id: "s", plugin_path: over.plugin_name, auto_update: over.auto_update ?? true, master_enabled: true,
  manifest: { requires_secrets: over.secrets ?? [] }, enablements: [], ...over,
});
const cat = (over: any) => ({
  source_id: "s", path: over.plugin_name, name: over.plugin_name,
  manifest: { name: over.plugin_name, version: over.version, requires_secrets: over.secrets ?? [] },
  ...over.entry,
});

beforeEach(() => {
  applyUpdateMock.mockReset().mockResolvedValue({ ok: true, version: "x" });
  fetchInstallsMock.mockReset().mockResolvedValue([]);
  listCatalogMock.mockReset().mockResolvedValue([]);
  uninstallMock.mockReset().mockResolvedValue({ ok: true });
  setMasterEnabledMock.mockReset().mockResolvedValue({ ok: true });
  usePluginStore.setState({ installs: [], catalog: [], heldUpdates: {}, updateReviews: [], backupNotices: [] });
});

describe("autoUpdateSweep", () => {
  it("auto-applies safe updates for auto-on plugins, skips major/secret/opted-out", async () => {
    usePluginStore.setState({
      installs: [
        install({ plugin_name: "safe", version: "0.1.0" }),                    // minor → apply
        install({ plugin_name: "major", version: "0.9.0" }),                   // major → skip
        install({ plugin_name: "secret", version: "0.1.0", secrets: [{key:"A",label:"A"}] }), // adds B → skip
        install({ plugin_name: "off", version: "0.1.0", auto_update: false }), // opted out → skip
        install({ plugin_name: "current", version: "0.1.0" }),                 // no update → skip
      ],
      catalog: [
        cat({ plugin_name: "safe", version: "0.2.0" }),
        cat({ plugin_name: "major", version: "1.0.0" }),
        cat({ plugin_name: "secret", version: "0.2.0", secrets: [{key:"A",label:"A"},{key:"B",label:"B"}] }),
        cat({ plugin_name: "off", version: "0.2.0" }),
        cat({ plugin_name: "current", version: "0.1.0" }),
      ],
    });
    await usePluginStore.getState().autoUpdateSweep();
    const applied = applyUpdateMock.mock.calls.map((c: any[]) => c[0]).sort();
    expect(applied).toEqual(["safe"]);
    // Naming the version the catalog listed, and not marked as asked for
    // by the user: nobody is watching.
    expect(applyUpdateMock).toHaveBeenCalledWith(
      "safe", expect.objectContaining({ expected_version: "0.2.0" }),
    );
    expect(applyUpdateMock.mock.calls[0][1].attended).toBeUndefined();
  });

  it("an update the backend holds for review waits, with its reasons", async () => {
    usePluginStore.setState({
      installs: [
        install({ plugin_name: "held", version: "0.1.0" }),
        install({ plugin_name: "big", version: "0.1.0" }),
      ],
      catalog: [cat({ plugin_name: "held", version: "0.2.0" }), cat({ plugin_name: "big", version: "0.2.0" })],
      heldUpdates: {},
    });
    applyUpdateMock.mockReset().mockImplementation((id: string) => Promise.reject(
      Object.assign(new Error("held"), {
        status: 409,
        body: id === "held"
          ? { code: "update_needs_review", detail: "d", reasons: ["adds the MCP server x"] }
          : { code: "inventory_exceeds_declared", detail: "d", inventory: {}, excess: [], fingerprint: "f" },
      }),
    ));
    await usePluginStore.getState().autoUpdateSweep();
    expect(usePluginStore.getState().heldUpdates).toEqual({
      held: ["adds the MCP server x"],
      big: ["ships more than its listing shows"],
    });
    expect(usePluginStore.getState().updateReviews).toEqual([]);
  });

  it("a catalog version declaring a new MCP server is not even tried", async () => {
    const d = (mcp: number) => ({ mcp_servers: mcp, templates: 0, workflows: 0, prompts: 0, providers: {} });
    usePluginStore.setState({
      installs: [install({ plugin_name: "p", version: "0.1.0", manifest: { requires_secrets: [], declares: d(1) } })],
      catalog: [cat({ plugin_name: "p", version: "0.2.0", entry: { manifest: { name: "p", version: "0.2.0", requires_secrets: [], declares: d(2) } } })],
    });
    await usePluginStore.getState().autoUpdateSweep();
    expect(applyUpdateMock).not.toHaveBeenCalled();
  });

  it("updates from the catalog entry of the source and path it was installed from", async () => {
    usePluginStore.setState({
      installs: [install({ plugin_name: "p", version: "0.1.0" })],
      catalog: [
        // Another source listing a plugin of the same name is another plugin.
        cat({ plugin_name: "p", version: "9.0.0", entry: { source_id: "other" } }),
        cat({ plugin_name: "p", version: "0.2.0" }),
      ],
    });
    expect([...updatesFor(usePluginStore.getState().installs, usePluginStore.getState().catalog).values()]
      .map(u => u.newVersion)).toEqual(["0.2.0"]);
    await usePluginStore.getState().autoUpdateSweep();
    expect(applyUpdateMock).toHaveBeenCalledWith("p", expect.objectContaining({ expected_version: "0.2.0" }));
  });

  it("a second concurrent sweep is a no-op while one is in flight", async () => {
    // one safe update available
    usePluginStore.setState({
      installs: [install({ plugin_name: "safe", version: "0.1.0" })],
      catalog: [cat({ plugin_name: "safe", version: "0.2.0" })],
    });
    // make applyUpdate hang until we release it, so the first sweep is "in flight"
    let release!: () => void;
    const gate = new Promise<void>(r => { release = r; });
    applyUpdateMock.mockReset().mockImplementation(() => gate.then(() => ({ ok: true, version: "0.2.0" })));

    const first = usePluginStore.getState().autoUpdateSweep();   // starts, blocks on applyUpdate
    await Promise.resolve();                                     // let `first` reach the await
    const second = usePluginStore.getState().autoUpdateSweep();  // should early-return immediately
    await second;                                                // resolves now (no-op)
    expect(applyUpdateMock).toHaveBeenCalledTimes(1);            // second did NOT call applyUpdate again
    release();                                                   // let the first finish
    await first;
    expect(applyUpdateMock).toHaveBeenCalledTimes(1);            // still exactly one apply for "safe"
  });

  it("records where an update, an uninstall or turning a plugin off moved the user's changes", async () => {
    usePluginStore.setState({
      installs: [install({ plugin_name: "safe", version: "0.1.0" })],
      catalog: [cat({ plugin_name: "safe", version: "0.2.0" })],
    });
    applyUpdateMock.mockReset().mockResolvedValue({ ok: true, version: "0.2.0", backup: "/b/1" });
    await usePluginStore.getState().autoUpdateSweep();
    uninstallMock.mockResolvedValue({ ok: true, backup: "/b/2" });
    await usePluginStore.getState().uninstall("gone");
    setMasterEnabledMock.mockResolvedValue({ ok: true, enabled: false, backup: "/b/3" });
    await usePluginStore.getState().setMasterEnabled("off", false);
    expect(usePluginStore.getState().backupNotices).toEqual([
      { id: "safe", path: "/b/1" },
      { id: "gone", path: "/b/2" },
      { id: "off", path: "/b/3" },
    ]);
    usePluginStore.getState().dismissBackupNotice("gone");
    expect(usePluginStore.getState().backupNotices.map(n => n.id)).toEqual(["safe", "off"]);
  });

  it("records the backup an install reports, and loads the list of backups", async () => {
    installPluginMock.mockResolvedValue({ install_id: "again", plugin_name: "again", version: "1", backup: "/b/5" });
    listBackupsMock.mockResolvedValue([{ plugin: "again", path: "/b/5", time: "2026-12-01T10:00:00+00:00" }]);
    await usePluginStore.getState().install({
      source_id: "s", plugin_path: "again", scope: { scope_type: "user", scope_id: null },
    });
    expect(usePluginStore.getState().backupNotices).toEqual([{ id: "again", path: "/b/5" }]);
    expect(usePluginStore.getState().backups).toEqual([
      { plugin: "again", path: "/b/5", time: "2026-12-01T10:00:00+00:00" },
    ]);
  });
});
