/**
 * Running a session's agent on a saved server, renderer side: which agents
 * may, the mode a server's policy allows, and the names the user sees.
 *
 * The backend decides each of these again (`services/remote/profiles.rs`,
 * `services/remote/policy.rs`); the copy here is the backend's, word for
 * word, so the picker and the mode menu say ahead of time what a create,
 * a PATCH or the next turn would answer.
 */
import type { ProviderTile } from "@/lib/providers-api";
import type { Policy, ProbeResult, RemoteConnectionView } from "@/lib/remote-api";
import { isWindowsPlatform } from "@/lib/utils";
import { useRemoteStore } from "@/stores/remote-store";
import type { Session } from "@/types/session";

/** The CLI agents that run on a server. API agents with tools run there
 *  too; whether a model has tools is the turn's to say. */
export const SUPPORTED_RUN_TOOLS = ["claude-code", "codex-cli"];

/** The agents' names on a server, as the backend's profiles have them. */
const RUN_AGENT_LABELS: Record<string, string> = {
  "claude-code": "Claude Code",
  "codex-cli": "Codex",
};

const ANTIGRAVITY_REFUSED =
  "Antigravity can't run on a server. Pick Claude Code or Codex for this session, or run it here.";
const AUTO_REFUSED = "Auto can't run on a server yet. Pick Claude Code or Codex for this session.";
const FLEET_HERE = "The Fleet session runs on this machine.";
export const CLIENT_UNSUPPORTED =
  "Running agents on a server needs Fleetify on macOS or Linux for now. On Windows, attach the server to a session instead.";

export function windowsServerMessage(server: string): string {
  return `Windows servers can't run agents yet. Attach ${server} to a session instead, or pick a Linux or macOS server.`;
}

/** Agent `providerId`'s name for the user: its server profile's, else the
 *  catalog's, else the id. */
export function agentLabel(providerId: string, tiles: ProviderTile[] = []): string {
  return RUN_AGENT_LABELS[providerId] ?? tiles.find((t) => t.spec.id === providerId)?.spec.display_name ?? providerId;
}

/** Why no session can run on server `server` from here: a Windows client,
 *  or a server whose probe says Windows. Null when nothing in the way is
 *  about the two machines. */
export function platformRefusal(probe: ProbeResult | null, server: string): string | null {
  if (isWindowsPlatform()) return CLIENT_UNSUPPORTED;
  if (probe?.platform === "windows") return windowsServerMessage(server);
  return null;
}

/** Why a session with agent `tool` can't run on a server; null when it can.
 *  The Fleet session runs here, Auto isn't supported, and of the CLI agents
 *  only Claude Code and Codex are. An API agent passes. An agent the tiles
 *  don't know (not loaded yet) passes too: the backend refuses it then. */
export function runRefusal(args: { tool: string; isFleet: boolean; tiles: ProviderTile[] }): string | null {
  const { tool, isFleet, tiles } = args;
  if (isFleet) return FLEET_HERE;
  if (tool === "auto") return AUTO_REFUSED;
  if (SUPPORTED_RUN_TOOLS.includes(tool)) return null;
  if (tool === "antigravity-cli" || tool === "antigravity-sdk") return ANTIGRAVITY_REFUSED;
  const tile = tiles.find((t) => t.spec.id === tool);
  if (tile?.spec.kind !== "cli") return null;
  return `${agentLabel(tool, tiles)} can't run on a server yet. Pick Claude Code or Codex for this session, or run it here.`;
}

/** The modes that ask before acting: what an `ask` server allows, with
 *  plan mode. Claude's and the API agents' `default`, Codex's `untrusted`. */
const ASKING_MODES = new Set(["plan", "default", "untrusted"]);

/** Which permission modes a session on a server with `policy` may take,
 *  and why the others are off. A `read_only` server keeps plan mode, an
 *  `ask` one the modes that ask first; a `full` one allows every mode. */
export function modeCap(policy: Policy, server: string): { allowed: (mode: string) => boolean; reason: string | null } {
  switch (policy) {
    case "read_only":
      return { allowed: (mode) => mode === "plan", reason: `${server} is read only, so this session stays in plan mode.` };
    case "ask":
      return {
        allowed: (mode) => ASKING_MODES.has(mode),
        reason: `Commands on ${server} ask first, so this session can't skip approvals.`,
      };
    case "full":
      return { allowed: () => true, reason: null };
  }
}

/** The mode a session in `mode` takes on a server with `policy`: its own
 *  when the server allows it, else the backend's cap. */
export function cappedMode(policy: Policy, mode: string): string {
  if (modeCap(policy, "").allowed(mode)) return mode;
  return policy === "read_only" ? "plan" : "default";
}

/** Whether `session` runs its agent on a server. */
export function runsOnServer(session: Pick<Session, "exec_mode"> | null | undefined): boolean {
  return session?.exec_mode === "ssh";
}

/** The saved server `session` runs on, from `connections` (the remote
 *  store's, by default); undefined for a session that runs here, or whose
 *  server was removed. */
export function serverOf(
  session: Pick<Session, "exec_mode" | "remote_connection_id"> | null | undefined,
  connections: RemoteConnectionView[] = useRemoteStore.getState().connections,
): RemoteConnectionView | undefined {
  if (!runsOnServer(session) || !session?.remote_connection_id) return undefined;
  return connections.find((c) => c.id === session.remote_connection_id);
}

/** The name of the server `session` runs on: as Settings has it now, else
 *  the one in its folder marker (`ssh://<name><workdir>`), for a server
 *  that was removed. Null for a session that runs here. */
export function runServerName(
  session: Pick<Session, "exec_mode" | "remote_connection_id" | "remote_workdir" | "project_path"> | null | undefined,
  connections: RemoteConnectionView[] = useRemoteStore.getState().connections,
): string | null {
  if (!runsOnServer(session)) return null;
  const live = serverOf(session, connections);
  if (live) return live.name;
  const marker = session?.project_path ?? "";
  const workdir = session?.remote_workdir ?? "";
  if (!marker.startsWith("ssh://") || !workdir || !marker.endsWith(workdir)) return null;
  return marker.slice("ssh://".length, marker.length - workdir.length) || null;
}

/** A server session's folder marker, as the backend stores it in
 *  `project_path`: `ssh://<name><workdir>`. */
export function displayMarker(server: string, workdir: string): string {
  return `ssh://${server}${workdir}`;
}
