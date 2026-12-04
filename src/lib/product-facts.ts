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
 * A tool's name, safe to send: a built-in tool's name as it is (`Bash`,
 * `Edit`, …), any MCP tool as `mcp` (its name carries the server name the
 * user chose), anything else as `other`.
 */
export function toolKind(name: string | null | undefined): string {
  if (!name) return "other";
  if (name.startsWith("mcp__") || name.startsWith("mcp_")) return "mcp";
  return /^[A-Za-z][A-Za-z0-9_-]{0,31}$/.test(name) ? name : "other";
}
