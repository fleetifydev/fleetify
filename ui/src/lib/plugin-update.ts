import type { CatalogPlugin, Declares, PluginInstall } from "@/types/plugin";
import { semverGt, isMajorBump } from "./semver";

export interface UpdateInfo {
  updateAvailable: boolean;
  currentVersion: string;
  newVersion: string;
  isMajor: boolean;
  addsSecret: boolean;
  newSecretKeys: string[];
  /** The catalog version declares more MCP servers, hooks or commands than
   *  the installed one: pieces that run code, which an unattended update
   *  never adds. */
  addsCodeRunning: boolean;
}

/** Sum a per-agent count across every agent in a manifest's `declares`. */
function perAgent(d: Declares | undefined, key: "hooks" | "commands"): number {
  return Object.values(d?.providers ?? {}).reduce((sum, p) => sum + (p?.[key] ?? 0), 0);
}

/** Compute whether `install` has an update in `catalog` (semver), and
 *  whether it's "safe" to auto-apply (not major, no newly-required secret,
 *  no new piece that runs code).
 *
 *  The installed version's required-secret keys come from the install's
 *  *own* manifest (`install.manifest.requires_secrets`), so `addsSecret`
 *  means "the catalog version requires a secret KEY this install did not" —
 *  the case a silent auto-update must not introduce, since it would leave an
 *  unresolved `${secret:KEY}` reference behind. */
export function computeUpdateInfo(install: PluginInstall, catalog: CatalogPlugin): UpdateInfo {
  const currentVersion = install.version;
  const newVersion = catalog.manifest.version;
  const updateAvailable = semverGt(newVersion, currentVersion);
  const have = new Set((install.manifest.requires_secrets ?? []).map(s => s.key));
  const newSecretKeys = (catalog.manifest.requires_secrets ?? [])
    .map(s => s.key)
    .filter(k => !have.has(k));
  const was = install.manifest.declares as Declares | undefined;
  const now = catalog.manifest.declares as Declares | undefined;
  const addsCodeRunning = (now?.mcp_servers ?? 0) > (was?.mcp_servers ?? 0)
    || perAgent(now, "hooks") > perAgent(was, "hooks")
    || perAgent(now, "commands") > perAgent(was, "commands");
  return {
    updateAvailable,
    currentVersion,
    newVersion,
    isMajor: updateAvailable && isMajorBump(currentVersion, newVersion),
    addsSecret: updateAvailable && newSecretKeys.length > 0,
    newSecretKeys,
    addsCodeRunning: updateAvailable && addsCodeRunning,
  };
}

/** Safe = auto-appliable silently: an available, non-major update that adds
 *  no new required secret and declares no new piece that runs code. The
 *  backend checks the real files again and holds the update otherwise. */
export function isSafeUpdate(u: UpdateInfo): boolean {
  return u.updateAvailable && !u.isMajor && !u.addsSecret && !u.addsCodeRunning;
}

/** A plugin's real component inventory, read by the backend from its files
 *  (not from what its manifest declares). */
export interface PluginInventory {
  mcp_servers: {
    name: string;
    kind: string;
    command?: string;
    args?: string[];
    url?: string;
    /** The names only of its env vars, headers and sign-in settings. */
    env?: string[];
    headers?: string[];
    oauth?: string[];
    /** Settings that name a command an agent runs for it, with the command
     *  as the plugin's author wrote it (`path: command`). */
    runs?: string[];
  }[];
  hooks: string[];
  commands: string[];
  skills: string[];
  subagents: string[];
  templates: string[];
  workflows: string[];
}

/** One component kind a plugin ships more of than its listing declares. */
export interface InventoryExcess {
  kind: string;
  declared: number;
  found: number;
}

/** The plugin ships more than its listing shows: it installs only once the
 *  user confirms this exact inventory (by its `fingerprint`). */
export interface InventoryReview {
  code: "inventory_exceeds_declared";
  detail: string;
  inventory: PluginInventory;
  excess: InventoryExcess[];
  fingerprint: string;
}

/** An install or update the backend refused until the user looks at it
 *  (HTTP 409 with a `code`). */
export type ApprovalConflict =
  | InventoryReview
  | { code: "update_needs_review"; detail: string; reasons: string[] }
  | { code: "version_mismatch"; detail: string; expected: string; found: string };

const APPROVAL_CODES = new Set(["inventory_exceeds_declared", "update_needs_review", "version_mismatch"]);

/** The approval conflict a failed plugin request carries, if that's what
 *  it is. Reads `status` and `body` off the error the HTTP client throws. */
export function approvalConflict(e: unknown): ApprovalConflict | null {
  const err = e as { status?: unknown; body?: unknown } | null;
  if (!err || typeof err !== "object" || err.status !== 409) return null;
  const body = err.body as { code?: unknown } | null;
  if (!body || typeof body !== "object" || typeof body.code !== "string") return null;
  return APPROVAL_CODES.has(body.code) ? (body as ApprovalConflict) : null;
}
