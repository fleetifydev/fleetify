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

export const accountDevicesApi = {
  list: () => bridge().listDevices(),
  rename: (id: string, name: string) => bridge().renameDevice(id, name),
  hide: (id: string) => bridge().hideDevice(id),
  signOutDevice: (id: string) => bridge().signOutDevice(id),
  signOutBrowser: (id: string) => bridge().signOutBrowser(id),
  signOutAll: () => bridge().signOutAll(),
};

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
