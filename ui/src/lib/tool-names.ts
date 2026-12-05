/** Friendly display names for tool calls. Raw MCP tool ids look like
 *  `mcp__fleet_browser__read_page`; users should just see "Browser read page".
 *  Shared by the tool-call summary line, the live activity verb, and the
 *  permission card so every surface reads the same. */

const MCP_SERVER_LABELS: Record<string, string> = {
  fleet_browser: "Browser",
  fleet_memory: "Memory",
  fleet_dispatch: "Dispatch",
  fleet_reveng: "Reverse-eng",
  fleet_permission: "Permission",
};

/** The tools an attached server gives an agent. */
const SERVER_TOOLS = new Set([
  "run_command",
  "read_file",
  "write_file",
  "edit_file",
  "list_dir",
  "grep",
  "glob",
  "upload",
  "download",
]);

/** An attached server's tool: `server_<slug>__<tool>` as Fleetify's own
 *  agents call it, `mcp__server_<slug>__<tool>` as a CLI agent does. The
 *  name splits on its last `__`, since a slug is `[a-z0-9_]` and may hold
 *  one. Null for any other tool. */
export function parseServerTool(name: string): { slug: string; tool: string } | null {
  const bare = name.startsWith("mcp__") ? name.slice("mcp__".length) : name;
  if (!bare.startsWith("server_")) return null;
  const rest = bare.slice("server_".length);
  const cut = rest.lastIndexOf("__");
  if (cut <= 0) return null;
  const slug = rest.slice(0, cut);
  const tool = rest.slice(cut + 2);
  if (!/^[a-z0-9_]+$/.test(slug) || !SERVER_TOOLS.has(tool)) return null;
  return { slug, tool };
}

/** The name of the server attached as `slug`: in session `sessionId`'s
 *  servers first, then in any session's. The slug itself when none has it,
 *  as for a transcript from before the server was renamed. */
export function serverNameFor(
  attachments: Record<string, { slug: string; name: string }[]>,
  slug: string,
  sessionId?: string | null,
): string {
  const own = sessionId ? attachments[sessionId]?.find((a) => a.slug === slug) : undefined;
  if (own) return own.name;
  for (const list of Object.values(attachments)) {
    const hit = list.find((a) => a.slug === slug);
    if (hit) return hit.name;
  }
  return slug;
}

/** What an attached server's `tool` asks to do, as a permission card
 *  says it after "Allow this agent to": "run a command on staging". */
export function serverToolAction(tool: string, server: string): string {
  if (tool === "run_command") return `run a command on ${server}`;
  if (tool === "write_file" || tool === "edit_file" || tool === "upload") return `change files on ${server}`;
  return `read files on ${server}`;
}

/** Turn a raw tool name into a human-readable label.
 *  `mcp__fleet_browser__read_page` → "Browser read page"; a server's tool
 *  `mcp__server_staging__run_command` → "staging · run_command", with
 *  `serverName` naming the server (else its slug).
 *  Non-MCP tools (Read, Bash, …) are returned unchanged. */
export function humanizeToolName(name: string, serverName?: (slug: string) => string): string {
  if (!name) return "tool";
  const server = parseServerTool(name);
  if (server) return `${serverName ? serverName(server.slug) : server.slug} · ${server.tool}`;
  if (name.startsWith("mcp__")) {
    const parts = name.split("__");
    const server = parts[1] ?? "";
    const action = parts.slice(2).join("__").replace(/_/g, " ").trim();
    const label = MCP_SERVER_LABELS[server] ?? server.replace(/^fleet_/, "").replace(/_/g, " ");
    return action ? `${label} ${action}` : label;
  }
  return name;
}
