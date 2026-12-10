/** The chat message model the renderer stores and draws: a message and its content blocks (text, tools, images, cards). */
export interface TextBlock {
  type: "text";
  text: string;
}

export interface ThinkingBlock {
  type: "thinking";
  text: string;
  /** Wall-clock duration of the reasoning burst that produced this
   *  block — captured by ws-manager at flush time (first delta → flush).
   *  Lets the collapsed chip render `▸ Thought 12s` without needing a
   *  separate live timer once the block is finalized. */
  duration_ms?: number;
}

export interface ToolUseBlock {
  type: "tool_use";
  tool_id: string;
  tool_name: string;
  /** ACP tool kind for Gemini tools (read/edit/execute/search/fetch/move/delete/think/other).
   *  Absent for Claude tools — those route through tool_name-based icon mapping. */
  tool_kind?: string;
  input: Record<string, unknown>;
}

export interface ToolResultBlock {
  type: "tool_result";
  tool_id: string;
  output: string;
  is_error: boolean;
}

export interface DispatchResultBlock {
  type: "dispatch_result";
  agent_id: string;
  agent_name: string;
  task: string;
  success: boolean;
  summary: string;
  /** Absolute path of the target agent's working folder. Persisted by
   *  the backend so the DispatchResultCard can still render the folder
   *  on reload even after the session row is archived or evicted. */
  project_path?: string;
}

/** Inline permission card dispatched agents use to ask the user from the staff chat. */
export interface DispatchPermissionBlock {
  type: "dispatch_permission";
  request_id: string;
  agent_id: string;
  agent_name: string;
  tool_name: string;
  command: string;
  status: "pending" | "approved" | "denied" | "expired";
}

export interface ImageBlock {
  type: "image";
  media_type: string;
  data: string;       // base64
  preview?: string;   // data URL for display
  name?: string;
}

/** Proactive report from a dispatched agent back to the Fleet chat. */
export interface AgentReportBlock {
  type: "agent_report";
  agent_id: string;
  agent_name: string;
  message: string;
  level: "info" | "warn" | "error";
}

/** Shown immediately after dispatch, before the result comes back. */
export interface DispatchPendingBlock {
  type: "dispatch_pending";
  agent_id: string;
  agent_name: string;
  task: string;
}

/** Canonical (or partial) spawn spec — mirrors backend `SpawnSpec`. */
export interface SpawnSpecDraft {
  title?: string | null;
  project_path?: string | null;
  tool?: string | null;
  model_name?: string | null;
  permission_mode?: string | null;
  agent_template?: string | null;
  effort?: string | null;
  first_task?: string | null;
  /** Git worktree isolation — default off (work directly in the folder). */
  use_worktree?: boolean | null;
  /** The session whose agent asked for this spawn (the Staff Agent). The
   *  spawn route clamps the spawn against it when Create posts the card. */
  requested_by?: string | null;
  /** The user chose "Create anyway" on a card the clamp refused. */
  override_clamp?: boolean;
  /** A saved server: its id, or its name as Fleet wrote it. */
  server?: string | null;
  /** `run` (the agent runs on the server) or `attach` (it runs here with
   *  the server's tools); set with `server`. */
  mode?: "run" | "attach" | null;
}

export interface SpawnGap {
  field: string;
  reason: "missing" | "ambiguous";
  candidates: string[];
}

/** Inline "create agent" card. `status === "pending"` ⇒ editable form (some
 *  fields unresolved → `gaps`); otherwise a compact result card. */
export interface SpawnFormBlock {
  type: "spawn_form";
  request_id: string;
  draft: SpawnSpecDraft;
  gaps: SpawnGap[];
  status: "pending" | "creating" | "created" | "cancelled" | "failed";
  created_session_id?: string;
  error?: string;
  /** The permission clamp refused the spawn: the agent would run with more
   *  permissions than the one that asked. The card offers "Create anyway". */
  clamp_refused?: boolean;
}

/** Named output produced by an agent — file, report, code, data, or image. */
export interface ArtifactBlock {
  type: "artifact";
  artifact_id: string;
  artifact_type: "code" | "file" | "data" | "report" | "image";
  name: string;           // filename or title
  content: string;        // the actual content
  language?: string;      // for code artifacts: "python", "typescript", etc.
  size_bytes?: number;
  created_by?: string;    // agent_id that created it
  agent_name?: string;
}

/** Staff-message card produced by an in-app slash command (/skills,
 *  /hooks, /commands, /prompts, /usage, /mcp, /effort,
 *  /permissions). These never round-trip through the underlying CLI —
 *  the data is fetched from Fleetify's own API and the message is
 *  pushed straight into the local chat-store transcript so the user
 *  has a visible record of what they ran. `data` shape is owned by
 *  the renderer for each card_kind. */
export interface ResourceCardBlock {
  type: "resource_card";
  card_kind:
    | "skills" | "hooks" | "commands" | "prompts"
    | "usage" | "mcp" | "context"
    | "info" | "mode_notice"
    | "diff" | "memory";
  data: unknown;
}

/** Web citation / search result block — emitted by search-grounded
 *  providers (Perplexity Sonar). Collected during streaming and
 *  rendered as a CitationCard underneath the assistant bubble. The
 *  block carries the full list rather than one entry per block so the
 *  card renders as a single cohesive footer instead of N stacked
 *  pills. */
export interface CitationBlock {
  type: "citations";
  items: Array<{
    url: string;
    title?: string;
    snippet?: string;
    date?: string;
    /** "citation" | "search_result" — drives which icon the card uses. */
    kind: "citation" | "search_result";
  }>;
}

/**
 * Surfaces when a bridge needs the user to complete external
 * sign-in before producing a reply. Backend opens the OS browser
 * to `url` and flips `opened_in_browser` to true on success; the
 * renderer's auth-required info card uses that flag to decide
 * whether to show "Open sign-in" as the primary CTA or as a
 * de-emphasised "Re-open sign-in" link.
 */
export interface AuthRequiredBlock {
  type: "auth_required";
  provider: string;
  url: string;
  opened_in_browser: boolean;
  /** Session this sign-in belongs to. Stamped by `pushChatAuthRequired`
   *  so the card can route a pasted OOB auth code back to the right live
   *  bridge via `wsManager.sendAuthCode`. */
  session_id?: string;
  /** Flipped true once the sign-in completes — set by `markAuthSignedIn`
   *  when the bridge delivers a reply for this session. The card then
   *  swaps its "Signing in…" / "Code sent" state for a success line. */
  signed_in?: boolean;
}

/**
 * Surfaces when a session's CLI agent can't answer because it isn't signed in
 * (the backend's `login_required` event). The renderer's CliLoginCard signs
 * it in — the agent's own browser / device login run out of sight, or a key
 * field — and the prompt is re-sent once it is signed in. Pushed by
 * `pushCliLogin`; the result is recorded here.
 */
export interface CliLoginBlock {
  type: "cli_login";
  /** Catalog id of the CLI agent (`"claude-code"`, `"grok-build"`, …). */
  provider: string;
  /** Session whose prompt resumes after the sign-in. */
  session_id: string;
  /** The session's account to sign in; absent ⇒ System (the real HOME). */
  account_id?: string;
  /** What the agent said ("Not logged in · Please run /login"). */
  detail?: string;
  /** How to sign it in (`cli_auth::LoginKind`); absent when Fleetify can't
   *  sign it in in place (OpenCode's paid providers). */
  login_kind?: "browser" | "api_key" | "provider_key" | "command";
  /** Set once the sign-in succeeded; the card then shows a one-line result. */
  signed_in?: boolean;
  /** False when there was no prompt left to resume (send it again). */
  resumed?: boolean;
}

/**
 * A turn on a server that didn't start, and how to fix why (the backend's
 * `remote_refusal` frame): the server isn't ready, the agent isn't
 * installed or signed in there, the folder is missing, … The renderer's
 * RemoteRefusalCard shows `message` with one button per action. Pushed by
 * `pushRemoteRefusal`, which replaces an earlier card of the session for
 * the same reason that isn't `ready`.
 */
export interface RemoteRefusalBlock {
  type: "remote_refusal";
  /** Why (`client_unsupported`, `not_installed`, `no_folder`, …). */
  reason: string;
  /** What the user is told, in the backend's words. */
  message: string;
  /** The fixes offered: `sign_in`, `install`, `terminal`, `settings`,
   *  `pick_folder`, `server_sign_in`, `check_again`. */
  actions: string[];
  /** The saved server the session runs on, and its name. */
  connection_id: string;
  server: string;
  /** The CLI agent the session runs there; null for an API agent. */
  provider_id: string | null;
  session_id: string;
  /** Set once "Check again" found it fixed: the card then says so. */
  ready?: boolean;
}

export type ContentBlock =
  | TextBlock
  | ThinkingBlock
  | ToolUseBlock
  | ToolResultBlock
  | DispatchResultBlock
  | DispatchPermissionBlock
  | ImageBlock
  | AgentReportBlock
  | DispatchPendingBlock
  | ArtifactBlock
  | ResourceCardBlock
  | CitationBlock
  | AuthRequiredBlock
  | CliLoginBlock
  | RemoteRefusalBlock
  | SpawnFormBlock;

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | "system";
  content: ContentBlock[];
  model?: string;
  cost_usd?: number;
  usage?: { input_tokens?: number; output_tokens?: number; cache_read_tokens?: number; cache_write_tokens?: number };
  duration_ms?: number;
  timestamp: string;
}
