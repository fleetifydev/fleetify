/**
 * Renderer-side wrapper around the shell's account-devices bridge
 * (Settings → Account → Devices). The shell makes the calls to
 * fleetify.dev with the sign-in it holds; no token crosses IPC.
 *
 * Every method resolves to `{ ok, ... }`. Without the bridge (a plain
 * browser, tests) every method answers `{ ok: false, error: "unavailable" }`.
 */

export interface AccountLocation {
  city: string | null;
  region: string | null;
  country: string | null;
}

export interface AccountDeviceSession {
  localSessionId: string;
  tool: string;
  sessionTitle: string | null;
  projectPath: string | null;
  status: string;
  lastActivityAt: string;
}

export interface AccountDesktop {
  id: string;
  deviceId: string;
  name: string | null;
  platform: string;
  appVersion: string;
  location: AccountLocation;
  signedInAt: string | null;
  lastActiveAt: string;
  signedOut: boolean;
  online: boolean;
  legacy: boolean;
  sessions: AccountDeviceSession[];
}

export interface AccountBrowser {
  id: string;
  label: string;
  location: AccountLocation;
  createdAt: string;
  updatedAt: string;
  current: boolean;
}

export interface AccountDevicesList {
  desktops: AccountDesktop[];
  browsers: AccountBrowser[];
}

export type AccountResult<T = unknown> =
  | { ok: true; data: T }
  | { ok: false; error: string };

interface AccountBridge {
  listDevices: () => Promise<AccountResult<AccountDevicesList> & { currentDeviceId?: string }>;
  renameDevice: (id: string, name: string) => Promise<AccountResult>;
  hideDevice: (id: string) => Promise<AccountResult>;
  signOutDevice: (id: string) => Promise<AccountResult>;
  signOutBrowser: (id: string) => Promise<AccountResult>;
  signOutAll: () => Promise<AccountResult>;
}

const unavailable = async () => ({ ok: false as const, error: "unavailable" });

function bridge(): AccountBridge {
  const w = (typeof window !== "undefined" ? window : {}) as {
    electronAPI?: { account?: AccountBridge };
  };
  return (
    w.electronAPI?.account ?? {
      listDevices: unavailable,
      renameDevice: unavailable,
      hideDevice: unavailable,
      signOutDevice: unavailable,
      signOutBrowser: unavailable,
      signOutAll: unavailable,
    }
  );
}

/** Turn a rejected bridge call (IPC failure, no Tauri core) into the
 * `{ ok: false }` result every method promises. */
async function settle<T>(call: () => Promise<T>): Promise<T | { ok: false; error: string }> {
  try {
    return await call();
  } catch {
    return { ok: false, error: "unavailable" };
  }
}

export const accountDevicesApi = {
  list: () => settle(() => bridge().listDevices()),
  rename: (id: string, name: string) => settle(() => bridge().renameDevice(id, name)),
  hide: (id: string) => settle(() => bridge().hideDevice(id)),
  signOutDevice: (id: string) => settle(() => bridge().signOutDevice(id)),
  signOutBrowser: (id: string) => settle(() => bridge().signOutBrowser(id)),
  signOutAll: () => settle(() => bridge().signOutAll()),
};

/** A short, readable reason for a failed call. */
export function failureMessage(error: string): string {
  if (error === "network") return "Couldn't reach Fleetify. Check your connection and try again.";
  if (error === "not_signed_in") return "You're signed out.";
  if (error === "unavailable") return "Not available here.";
  return "That didn't work. Try again.";
}

/** "Istanbul, Istanbul, TR" from the known parts; null when none. */
export function formatLocation(location: AccountLocation): string | null {
  const parts = [location.city, location.region, location.country].filter(
    (p): p is string => typeof p === "string" && p.length > 0,
  );
  return parts.length > 0 ? parts.join(", ") : null;
}

const OS_LABEL: Record<string, string> = { darwin: "macOS", win32: "Windows", linux: "Linux" };

export function osLabel(platform: string): string {
  return OS_LABEL[platform] ?? "Desktop";
}
