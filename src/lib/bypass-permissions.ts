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

/** The value the config file holds, as far as we know: a failed save goes
 *  back to it, not to whatever the store showed when that save started, so
 *  two overlapping saves that both fail can't leave the store on a value the
 *  file never had. */
let confirmed = false;
/** The newest `setAllowed` call; only its failure rolls the store back. */
let latestRequest = 0;

export const useBypassPermissions = create<BypassState>((set) => ({
  allowed: false,
  loaded: false,
  spotlightAt: 0,
  load: async () => {
    const api = (window as unknown as { electronAPI?: ConfigShim }).electronAPI;
    try {
      const cfg = (await api?.getConfig?.()) as { allowBypassPermissions?: unknown } | null | undefined;
      confirmed = cfg?.allowBypassPermissions === true;
      set({ allowed: confirmed, loaded: true });
    } catch {
      set({ loaded: true });
    }
  },
  setAllowed: async (allowed) => {
    const request = ++latestRequest;
    set({ allowed });
    try {
      // Saves run one at a time (`saveConfigPatch` queues them), so each
      // success moves `confirmed` in the order the file was written.
      await saveConfigPatch({ allowBypassPermissions: allowed });
      confirmed = allowed;
    } catch (e) {
      // Only the latest choice may roll back: an older save failing must
      // not undo a newer one, which is still queued and sets its own value.
      if (request === latestRequest) set({ allowed: confirmed });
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
