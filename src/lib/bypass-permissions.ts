/**
 * Whether the loud permission modes (Claude Code's Bypass permissions, and
 * every other agent's no-questions-asked mode, see `isLoudMode`) may be
 * picked at all.
 *
 * Off until the user turns it on in Settings → General → Permissions and
 * accepts the warning there, the way Claude Code only offers Bypass
 * permissions once it was started for it. Kept in fleet.config.json as
 * `allowBypassPermissions`.
 */
import { create } from "zustand";
import { saveConfigPatch } from "@/components/settings/general/_config";
import { isLoudMode } from "@/lib/capabilities";

type ConfigShim = { getConfig?: () => Promise<object | null> };

interface BypassState {
  allowed: boolean;
  loaded: boolean;
  load: () => Promise<void>;
  /** Saves the setting; rejects, leaving it as it was, when the save fails. */
  setAllowed: (allowed: boolean) => Promise<void>;
  /** When the setting was last asked for from a locked mode (0: never), so
   *  the Settings card can scroll into view and outline itself. */
  spotlightAt: number;
}

export const useBypassPermissions = create<BypassState>((set, get) => ({
  allowed: false,
  loaded: false,
  spotlightAt: 0,
  load: async () => {
    const api = (window as unknown as { electronAPI?: ConfigShim }).electronAPI;
    try {
      const cfg = (await api?.getConfig?.()) as { allowBypassPermissions?: unknown } | null | undefined;
      set({ allowed: cfg?.allowBypassPermissions === true, loaded: true });
    } catch {
      set({ loaded: true });
    }
  },
  setAllowed: async (allowed) => {
    const before = get().allowed;
    set({ allowed });
    try {
      await saveConfigPatch({ allowBypassPermissions: allowed });
    } catch (e) {
      set({ allowed: before });
      throw e;
    }
  },
}));

if (typeof window !== "undefined") void useBypassPermissions.getState().load();

/** Whether `mode` may be picked now. */
export const modeAllowed = (mode: string, allowed: boolean): boolean => allowed || !isLoudMode(mode);

/** Opens Settings → General and points at the switch. */
export const openBypassSetting = () => {
  useBypassPermissions.setState({ spotlightAt: Date.now() });
  window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "General" } }));
};
