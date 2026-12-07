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
import type { Policy, RemoteConnectionView } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import type { Session } from "@/types/session";

/** The agents' names on a server, as the backend's profiles have them
 *  (`services/remote/profiles.rs`): the CLI agents that run there. API
 *  agents with tools run there too; whether a model has tools is the
 *  turn's to say. */
const RUN_AGENT_LABELS: Record<string, string> = {
  "claude-code": "Claude Code",
  "codex-cli": "Codex",
  opencode: "OpenCode",
  "cursor-cli": "Cursor CLI",
  "grok-build": "Grok Build",
  "github-copilot": "GitHub Copilot CLI",
  "kimi-code": "Kimi Code",
  "hermes-agent": "Hermes Agent",
  "kilo-cli": "Kilo CLI",
  "kiro-cli": "Kiro CLI",
  "cline-cli": "Cline",
  "qwen-code": "Qwen Code",
  goose: "Goose",
  "oh-my-pi": "oh-my-pi",
  openclaw: "OpenClaw",
  "pi-agent": "Pi",
};

/** The CLI agents that run on a server. */
export const SUPPORTED_RUN_TOOLS = Object.keys(RUN_AGENT_LABELS);

/** The modes a server's policy puts an agent in, by agent: the mode a
 *  read-only server runs it in, and the mode an `ask` server drops it to.
 *  The backend's `policy::server_modes`, word for word; every other agent
 *  takes plan and default. */
interface ServerModes {
  readOnly: string;
  asking: string;
  /** The agent's modes that ask first (or only read), which an `ask`
   *  server allows: its modes the backend ranks Ask or below. */
  askAllowed: string[];
}
const SERVER_MODES: Record<string, ServerModes> = {
  "cursor-cli": { readOnly: "plan", asking: "ask", askAllowed: ["plan", "ask"] },
  "grok-build": { readOnly: "plan", asking: "default", askAllowed: ["plan", "default", "acceptEdits"] },
  "github-copilot": { readOnly: "plan", asking: "ask", askAllowed: ["plan", "ask"] },
  "kimi-code": { readOnly: "plan", asking: "ask", askAllowed: ["plan", "ask"] },
  // `build` asks on a server that isn't Full: the bridge sets OpenCode's
  // permissions to ask there.
  opencode: { readOnly: "plan", asking: "build", askAllowed: ["plan", "build"] },
  "hermes-agent": { readOnly: "default", asking: "default", askAllowed: ["default"] },
};

/** Agent `tool`'s server modes ([`SERVER_MODES`]); Claude's, Codex's, the
 *  generic ACP agents', Pi's and the API agents' otherwise. */
function serverModes(tool: string | undefined): ServerModes {
  return (tool && SERVER_MODES[tool]) || { readOnly: "plan", asking: "default", askAllowed: [...ASKING_MODES] };
}

const ANTIGRAVITY_REFUSED =
  "Antigravity can't run on a server. Pick another agent for this session, or run it here.";
const AUTO_REFUSED = "Auto can't run on a server yet. Pick an agent for this session.";
const FLEET_HERE = "The Fleet session runs on this machine.";

/** Agent `providerId`'s name for the user: its server profile's, else the
 *  catalog's, else the id. */
export function agentLabel(providerId: string, tiles: ProviderTile[] = []): string {
  return RUN_AGENT_LABELS[providerId] ?? tiles.find((t) => t.spec.id === providerId)?.spec.display_name ?? providerId;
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
  return `${agentLabel(tool, tiles)} can't run on a server yet. Pick another agent for this session, or run it here.`;
}

/** The modes that ask before acting: what an `ask` server allows, with
 *  plan mode. Claude's and the API agents' `default`, Codex's `untrusted`. */
const ASKING_MODES = new Set(["plan", "default", "untrusted"]);

/** Which permission modes a session with agent `tool` on a server with
 *  `policy` may take, and why the others are off. A `read_only` server
 *  keeps the agent's read-only mode (plan mode for most), an `ask` one its
 *  modes that ask first; a `full` one allows every mode. */
export function modeCap(
  policy: Policy,
  server: string,
  tool?: string,
): { allowed: (mode: string) => boolean; reason: string | null } {
  const modes = serverModes(tool);
  switch (policy) {
    case "read_only":
      return {
        allowed: (mode) => mode === modes.readOnly,
        reason:
          modes.readOnly === "plan"
            ? `${server} is read only, so this session stays in plan mode.`
            : `${server} is read only, so this session asks first and anything but a read is turned down.`,
      };
    case "ask":
      return {
        allowed: (mode) => modes.askAllowed.includes(mode),
        reason: `Commands on ${server} ask first, so this session can't skip approvals.`,
      };
    case "full":
      return { allowed: () => true, reason: null };
  }
}

/** The mode a session with agent `tool` in `mode` takes on a server with
 *  `policy`: its own when the server allows it, else the backend's cap. */
export function cappedMode(policy: Policy, mode: string, tool?: string): string {
  if (modeCap(policy, "", tool).allowed(mode)) return mode;
  const modes = serverModes(tool);
  return policy === "read_only" ? modes.readOnly : modes.asking;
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
