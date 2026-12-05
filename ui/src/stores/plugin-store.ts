// Zustand store for plugin foundation. Single source of truth for installs,
// sources, and the in-flight catalog query result.
import { create } from "zustand";
import * as api from "@/lib/plugin-api";
import { useMCPStore } from "@/stores/mcp-store";
import {
  approvalConflict, computeUpdateInfo, isSafeUpdate,
  type InventoryReview, type UpdateInfo,
} from "@/lib/plugin-update";
import type {
  CatalogPlugin, MarketplaceSource, PluginInstall, ScopeType,
} from "@/types/plugin";

// Module-level in-flight guard for autoUpdateSweep. The sweep can be triggered
// from two places near-simultaneously (the once-per-launch sweep in App.tsx and
// the sweep on MarketplacePage mount). Two overlapping sweeps could call
// applyUpdate(id) for the SAME plugin concurrently, racing two backend
// `update_from_git` calls on the same install dir (a destructive remove_dir_all
// + swap). This is transient coordination, not rendered UI, so it lives in a
// module-scoped flag rather than store state.
let sweepInFlight = false;

/** Remember a backup folder the backend moved the user's changes to. */
function noteBackup(
  set: (f: (s: { backupNotices: { id: string; path: string }[] }) => object) => void,
  id: string, path: string | null | undefined,
): boolean {
  if (!path) return false;
  set(s => ({ backupNotices: [...s.backupNotices.filter(n => n.id !== id), { id, path }] }));
  return true;
}

/** The catalog entry an install updates from: the same source and path it
 *  was installed from. Another source listing a plugin of the same name is
 *  a different plugin. An install with no recorded source (made before
 *  provenance was tracked) falls back to the name. */
export function catalogEntryFor(
  install: PluginInstall, catalog: CatalogPlugin[],
): CatalogPlugin | undefined {
  if (!install.source_id) return catalog.find(c => c.manifest.name === install.plugin_name);
  const path = install.plugin_path ?? "";
  return catalog.find(c => c.source_id === install.source_id && c.path === path);
}

/** The install of a catalog entry, if any: one from the same source and
 *  path (`catalogEntryFor`). A plugin of the same name from another source
 *  is a different plugin. */
export function installFor(
  installs: PluginInstall[], plugin: CatalogPlugin,
): PluginInstall | undefined {
  return installs.find(i => catalogEntryFor(i, [plugin]) === plugin);
}

/** What the user was shown for an install's update: its catalog entry's
 *  version and component counts. Empty when the catalog doesn't list it. */
function shownFor(
  installs: PluginInstall[], catalog: CatalogPlugin[], id: string,
): api.ShownToUser {
  const install = installs.find(i => i.id === id);
  const c = install && catalogEntryFor(install, catalog);
  return c ? { expected_version: c.manifest.version, expected_declares: c.manifest.declares } : {};
}

interface State {
  installs: PluginInstall[];
  sources: MarketplaceSource[];
  catalog: CatalogPlugin[];
  loadingInstalls: boolean;
  loadingSources: boolean;
  loadingCatalog: boolean;
  error: string | null;
  /** Updates the launch sweep held for the user, keyed by install id, with
   *  what they would add or change (MCP servers, hooks, commands). */
  heldUpdates: Record<string, string[]>;
  /** Updates that ship more than their listing shows, each waiting for
   *  the user to confirm its real inventory; the dialog shows the first. */
  updateReviews: { id: string; review: InventoryReview }[];
  /** Where an update, an uninstall or turning a plugin off moved the
   *  user's changes to the plugin's files, until the user dismisses it. */
  backupNotices: { id: string; path: string }[];
  /** The plugin backup folders of the last 30 days (how long they're
   *  kept), from the backend. */
  backups: api.BackupFolder[];
  refreshBackups: () => Promise<void>;

  refreshAll: () => Promise<void>;
  refreshInstalls: () => Promise<void>;
  refreshSources: () => Promise<void>;
  refreshCatalog: (params?: { q?: string; tag?: string; source?: string; featured?: boolean; refresh?: boolean }) => Promise<void>;

  install: (body: api.InstallRequest) => Promise<{ install_id: string; plugin_name: string; version: string }>;
  uninstall: (id: string) => Promise<void>;
  uninstallScope: (id: string, scope_type: ScopeType, scope_id: string | null) => Promise<void>;
  setAutoUpdate: (id: string, value: boolean) => Promise<void>;
  applyUpdate: (id: string, opts?: { confirm_inventory?: string }) => Promise<void>;
  dismissUpdateReview: () => void;
  dismissBackupNotice: (id: string) => void;
  autoUpdateSweep: () => Promise<void>;
  setMasterEnabled: (id: string, enabled: boolean) => Promise<void>;
  setScope: (id: string, scope_type: ScopeType, scope_id: string | null, enabled: boolean) => Promise<void>;
  addSource: (repo_url: string, name?: string, description?: string) => Promise<void>;
  deleteSource: (id: string) => Promise<void>;
  setSourceEnabled: (id: string, enabled: boolean) => Promise<void>;
  refreshSource: (id: string) => Promise<void>;
}

export const usePluginStore = create<State>((set, get) => ({
  installs: [],
  sources: [],
  catalog: [],
  loadingInstalls: false,
  loadingSources: false,
  loadingCatalog: false,
  error: null,
  heldUpdates: {},
  updateReviews: [],
  backupNotices: [],
  backups: [],

  refreshBackups: async () => {
    try {
      const cutoff = Date.now() - 30 * 24 * 3600 * 1000;
      const all = await api.listBackups();
      set({ backups: all.filter(b => Date.parse(b.time) >= cutoff) });
    } catch {
      // The list is a convenience; the notices still say where things went.
    }
  },

  refreshAll: async () => {
    await Promise.all([get().refreshInstalls(), get().refreshSources()]);
  },

  refreshInstalls: async () => {
    set({ loadingInstalls: true, error: null });
    try {
      const installs = await api.fetchInstalls();
      set({ installs, loadingInstalls: false });
    } catch (e: any) {
      set({ error: String(e?.message || e), loadingInstalls: false });
    }
  },

  refreshSources: async () => {
    set({ loadingSources: true, error: null });
    try {
      const sources = await api.fetchSources();
      set({ sources, loadingSources: false });
    } catch (e: any) {
      set({ error: String(e?.message || e), loadingSources: false });
    }
  },

  refreshCatalog: async (params) => {
    set({ loadingCatalog: true, error: null });
    try {
      const catalog = await api.listCatalog(params || {});
      set({ catalog, loadingCatalog: false });
    } catch (e: any) {
      set({ error: String(e?.message || e), loadingCatalog: false });
    }
  },

  install: async (body) => {
    const result = await api.installPlugin(body);
    // A reinstall takes out what an earlier uninstall left; say where it went.
    if (noteBackup(set, result.install_id, result.backup)) await get().refreshBackups();
    await get().refreshInstalls();
    // A freshly installed plugin may contribute MCP servers. Refresh the MCP
    // list and probe so they show real status immediately, without the user
    // having to open Settings → Tools & MCPs and click Test connection.
    const mcp = useMCPStore.getState();
    await mcp.fetchAll();
    void mcp.refresh();
    return result;
  },

  uninstall: async (id) => {
    const res = await api.uninstallPlugin(id);
    if (noteBackup(set, id, res?.backup)) await get().refreshBackups();
    await get().refreshInstalls();
  },

  uninstallScope: async (id, scope_type, scope_id) => {
    await api.uninstallScope(id, scope_type, scope_id);
    await get().refreshInstalls();
  },

  setAutoUpdate: async (id, value) => {
    await api.setAutoUpdate(id, value);
    await get().refreshInstalls();
  },

  applyUpdate: async (id, opts) => {
    const { installs, catalog } = get();
    let backup: string | null | undefined;
    try {
      const res = await api.applyUpdate(id, { ...shownFor(installs, catalog, id), attended: true, ...opts });
      backup = res?.backup;
    } catch (e) {
      const conflict = approvalConflict(e);
      if (conflict?.code === "inventory_exceeds_declared") {
        // It ships more than its listing shows: the review dialog lists what
        // it really installs, and the user decides.
        set(s => ({
          updateReviews: [...s.updateReviews.filter(r => r.id !== id), { id, review: conflict }],
        }));
        return;
      }
      throw e;
    }
    set(s => {
      const heldUpdates = { ...s.heldUpdates };
      delete heldUpdates[id];
      return { heldUpdates, updateReviews: s.updateReviews.filter(r => r.id !== id) };
    });
    if (noteBackup(set, id, backup)) await get().refreshBackups();
    await get().refreshInstalls();
    // An update re-materializes the plugin's components, including any MCP
    // servers — same as a fresh install. Refresh + probe the MCP list so
    // changed servers show live status without a trip through Settings.
    const mcp = useMCPStore.getState();
    await mcp.fetchAll();
    void mcp.refresh();
  },

  dismissUpdateReview: () => set(s => ({ updateReviews: s.updateReviews.slice(1) })),

  dismissBackupNotice: (id) => set(s => ({ backupNotices: s.backupNotices.filter(n => n.id !== id) })),

  autoUpdateSweep: async () => {
    if (sweepInFlight) return; // a sweep is already running — skip this one
    sweepInFlight = true;
    try {
      const { installs, catalog } = get();
      const safe = installs.filter(i => {
        if (!i.auto_update) return false;
        const c = catalogEntryFor(i, catalog);
        if (!c) return false;
        return isSafeUpdate(computeUpdateInfo(i, c));
      });
      // Unattended: the backend holds an update that adds or changes a piece
      // that runs code, or ships more than its listing shows. Those wait for
      // the user, who applies them from the Installed tab.
      const held: Record<string, string[]> = {};
      for (const i of safe) {
        try {
          // Not `attended`: the backend holds what needs the user.
          const res = await api.applyUpdate(i.id, shownFor(installs, catalog, i.id));
          if (noteBackup(set, i.id, res?.backup)) await get().refreshBackups();
        } catch (e) {
          const conflict = approvalConflict(e);
          if (conflict?.code === "update_needs_review") held[i.id] = conflict.reasons;
          else if (conflict?.code === "inventory_exceeds_declared") {
            held[i.id] = ["ships more than its listing shows"];
          }
          else console.warn(`auto-update failed for ${i.id}`, e);
        }
      }
      if (Object.keys(held).length) set(s => ({ heldUpdates: { ...s.heldUpdates, ...held } }));
      if (safe.length) {
        await get().refreshInstalls();
        // Mirror applyUpdate's MCP refresh once after the batch — any updated
        // plugin may have changed its MCP servers.
        const mcp = useMCPStore.getState();
        await mcp.fetchAll();
        void mcp.refresh();
      }
    } finally {
      sweepInFlight = false; // reset even on throw so a sweep can't wedge permanently
    }
  },

  setMasterEnabled: async (id, enabled) => {
    const res = await api.setMasterEnabled(id, enabled);
    if (noteBackup(set, id, res?.backup)) await get().refreshBackups();
    await get().refreshInstalls();
  },

  setScope: async (id, scope_type, scope_id, enabled) => {
    await api.setScope(id, scope_type, scope_id, enabled);
    await get().refreshInstalls();
  },

  addSource: async (repo_url, name, description) => {
    await api.addSource(repo_url, name, description);
    await get().refreshSources();
    await get().refreshCatalog();
  },

  deleteSource: async (id) => {
    await api.deleteSource(id);
    await get().refreshSources();
    await get().refreshCatalog();
  },

  setSourceEnabled: async (id, enabled) => {
    await api.setSourceEnabled(id, enabled);
    await get().refreshSources();
    await get().refreshCatalog();
  },

  refreshSource: async (id) => {
    await api.refreshSource(id);
    await get().refreshCatalog();
  },
}));

/** Build a per-install map of available updates by matching each install
 *  with its catalog entry (`catalogEntryFor`: same source and path). Only installs with
 *  an actual update available are included (keyed by install `id`). Pure — pass
 *  `installs` + `catalog` straight from the store so the UI can derive badges
 *  without coupling to fetch order. */
export function updatesFor(
  installs: PluginInstall[], catalog: CatalogPlugin[],
): Map<string, UpdateInfo> {
  const out = new Map<string, UpdateInfo>();
  for (const i of installs) {
    const c = catalogEntryFor(i, catalog);
    if (!c) continue;
    const info = computeUpdateInfo(i, c);
    if (info.updateAvailable) out.set(i.id, info);
  }
  return out;
}
