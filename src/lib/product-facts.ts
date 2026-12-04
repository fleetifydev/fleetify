/**
 * What a product-analytics event may say about a session or a tool: a
 * category, a provider or a model id. Never a title, a path, a command or
 * any text the user or an agent wrote. Shared by every PostHog caller
 * (ws-manager, the composer, the Fleet chip, product-events.ts), so the
 * same session always reads the same way. It imports no analytics code, so
 * callers that load posthog lazily can still read the facts synchronously,
 * before the state they describe changes.
 *
 * docs/ANALYTICS.md lists every event and property.
 */
import { useAppStore } from "@/stores/app-store";
import { useFleetStore } from "@/stores/fleet-store";

/** Where the user acts: Fleet (the hub), an agent session, or the composer of a new session. */
export type Surface = "fleet" | "session" | "composer";

export interface SessionFacts {
  surface: Surface;
  /** The agent or provider id, such as `claude-code` or `openai`. */
  provider: string | null;
  model: string | null;
}

/** The surface, provider and model of `sessionId`; no session means the composer. */
export function sessionFacts(sessionId: string | null | undefined): SessionFacts {
  if (!sessionId) return { surface: "composer", provider: null, model: null };
  const app = useAppStore.getState();
  const session = app.sessions.find((s) => s.id === sessionId);
  return {
    surface: app.staffSessionId === sessionId ? "fleet" : "session",
    provider: session?.tool ?? null,
    model: session?.model_name ?? null,
  };
}

/** The Fleet co-pilot mode in force for a send: the hub's own for Fleet, the session's otherwise. */
export function fleetModeOf(sessionId: string, surface: Surface): string {
  const fleet = useFleetStore.getState();
  return surface === "fleet" ? fleet.globalMode : fleet.getSession(sessionId).mode;
}

/**
 * The built-in tools of the agents Fleetify runs, and Fleetify's own, by
 * name (lowercase). Only these names are ever sent: anything else could be
 * a name the user or an ACP agent chose (an ACP agent's tool title, say).
 */
const BUILT_IN_TOOLS = new Set([
  // Claude Code
  "bash", "bashoutput", "killshell", "edit", "multiedit", "write", "read", "glob", "grep", "ls",
  "webfetch", "websearch", "todowrite", "task", "notebookedit", "notebookread", "exitplanmode",
  // Codex
  "shell", "apply_patch", "exec_command", "update_plan", "view_image", "web_search",
  // OpenCode
  "list", "patch", "todoread",
  // Gemini CLI
  "run_shell_command", "replace", "write_file", "read_file", "read_many_files", "search_file_content",
  "web_fetch", "google_web_search", "list_directory",
  // Fleetify
  "run_command", "edit_file",
]);

/**
 * A tool's name, safe to send: a built-in tool's name as it is (`Bash`,
 * `Edit`, …) when it is on the list above, any MCP tool as `mcp` (its name
 * carries the server name the user chose), anything else as `other`.
 */
export function toolKind(name: string | null | undefined): string {
  if (!name) return "other";
  if (name.startsWith("mcp__") || name.startsWith("mcp_")) return "mcp";
  return BUILT_IN_TOOLS.has(name.toLowerCase()) ? name : "other";
}

/**
 * The properties of `message_sent` for a prompt the user wrote: where it
 * went, to which agent and model, in which Fleet mode, and what it carried.
 * Never the text, only its length.
 */
export function messageSentProps(
  sessionId: string,
  text: string,
  attachmentCount: number,
  extra?: Record<string, unknown>,
): Record<string, unknown> {
  const facts = sessionFacts(sessionId);
  return {
    session_id_short: sessionId.slice(0, 8),
    text_length: text.length,
    has_attachments: attachmentCount > 0,
    attachment_count: attachmentCount,
    surface: facts.surface,
    provider: facts.provider,
    model: facts.model,
    fleet_mode: fleetModeOf(sessionId, facts.surface),
    ...extra,
  };
}
