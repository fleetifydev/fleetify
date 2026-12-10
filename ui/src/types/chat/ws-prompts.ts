/** WebSocket frames that ask the user something: permission requests and the agents' question and plan cards. */

/** The attached server a permission request is for (a `server_*` tool). */
export interface PermissionServer {
  connection_id: string;
  name: string;
  policy: "read_only" | "ask" | "full";
}

export interface WSPermissionRequest {
  type: "tool_permission_request";
  id: string;
  /** The digest of the request; the answer echoes it. */
  digest?: string;
  tool_name: string;
  /** The card's verb, for a tool the renderer has no name for; null lets
   *  the renderer pick its own. */
  tool_description?: string | null;
  /** What the user approves: the command, path or raw input, in full. */
  command: string;
  /** The input the tool runs with, for the card's full view: Claude's tool
   *  input, Codex's approval params, an ACP tool call's `rawInput`. */
  input?: unknown;
  /** Set for an attached server's tool, asked by its MCP endpoint. */
  server?: PermissionServer;
  /** Whether the card offers "Always allow", as the backend decided: false
   *  for the browser's eval, for a name that is only a tool kind or a
   *  protocol method, for a prompt with nothing narrow enough to scope
   *  one "Always allow" to, and for a server under the `ask` policy, which
   *  asks every call. */
  can_always_allow?: boolean;
  /** What one "Always allow" covers (the tool plus the command, path or raw
   *  input the card shows), when the card offers it. An "Always allow"
   *  answer echoes it; the backend records it only when it is this
   *  prompt's own key. */
  always_key?: string;
}

/** Emitted by the agentic loop's permission gate when the session's mode
 *  flags a tool as Ask. Distinct event type from `tool_permission_request`
 *  (the CLI-MCP flow) so the renderer can keep the two surfaces apart,
 *  even though both feed into the same store entry + dialog component. */
export interface WSAgenticPermissionRequest {
  type: "permission_request";
  id: string;
  /** The digest of the request; the answer echoes it. */
  digest?: string;
  tool_name: string;
  input: Record<string, unknown>;
  server?: PermissionServer;
  can_always_allow?: boolean;
}

/** Claude Code's built-in `AskUserQuestion` tool, routed through the
 *  fleet_permission loopback because it can't render headlessly. The
 *  renderer shows an interactive card and round-trips an
 *  `ask_user_question_response` carrying the chosen labels per question. */
export interface WSAskUserQuestion {
  type: "ask_user_question";
  id: string;
  /** The digest of the request; the answer echoes it. */
  digest?: string;
  session_id: string;
  questions: Array<{
    question: string;
    header?: string;
    multiSelect?: boolean;
    options: Array<{ label: string; description?: string }>;
  }>;
}
