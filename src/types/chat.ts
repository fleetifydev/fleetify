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

/** Server push that delivers a spawn form/result into the staff transcript. */
export interface WSSpawnForm {
  type: "spawn_form";
  session_id: string;
  request_id: string;
  draft: SpawnSpecDraft;
  gaps: SpawnGap[];
  status: "pending" | "creating" | "created" | "cancelled" | "failed";
  created_session_id?: string;
  title?: string;
  error?: string;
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

// WebSocket message types
//
// Every frame the session runtime logs for a session also carries that
// record's `seq`: its position in the session's event log. The connection
// (`ws-manager`) reads it off the raw frame to drop a repeat, so the types
// below leave it out.

/** The turn in flight, as a window attaching mid-turn sees it. */
export interface WSTurnView {
  /** The ID of the send that started it; `null` for a turn Fleet dispatched. */
  command_id: string | null;
  /** What the turn set about itself; `null` until it does. In Fleet's
   *  follow-up with agent histories, `exchange_message_ids` names the rows
   *  the exchange's earlier turns stored, which the turn's frames show again. */
  meta: { assistant_message_id?: string; exchange_message_ids?: string[] } | null;
}

/** Fields of the `init` or `resync` a subscription starts with. */
export interface WSAttachFields {
  /** With `seq`: the position the frames after this continue from. */
  epoch: number;
  seq: number;
  /** The session's state in the runtime: `running`, `waiting_approval`, `idle`, … */
  state: string;
  /** Whether the frames continue from the position the window asked for. */
  resumed: boolean;
  /** The turn in flight, whose frames follow from its first one. */
  turn: WSTurnView | null;
}

/** Two frames share this type: the one a subscription starts with (with
 *  `model: "pending"` and the attach fields), and the agent's own once it is
 *  ready (with `claude_session_id`). */
export interface WSInitMessage extends Partial<WSAttachFields> {
  type: "init";
  session_id: string;
  model?: string;
}

/** A subscription that fell behind, or whose log started a new epoch, starts
 *  again here: what the window showed of the session can't be continued. */
export interface WSResync extends WSAttachFields {
  type: "resync";
  session_id: string;
}

/** A command was accepted: from the session's log (with `kind`, `queued`, and
 *  `text` for a send), or, with `duplicate`, one already carried out. */
export interface WSCommandAccepted {
  type: "command_accepted";
  session_id: string;
  command_id: string;
  kind?: string;
  queued?: boolean;
  text?: string;
  duplicate?: boolean;
}

/** A command was refused: `expired`, `stale_owner`, `unknown_prompt`,
 *  `digest_mismatch` or `not_ready`. */
export interface WSCommandRejected {
  type: "command_rejected";
  session_id: string;
  command_id: string;
  reason: string;
}

/** A queued send that a Stop cancelled before it ran. */
export interface WSSendCancelled {
  type: "send_cancelled";
  session_id: string;
  command_id: string;
}

/** A prompt was answered, from this window or another. `null` for an answer
 *  to a prompt that had no ID. */
export interface WSPromptResolved {
  type: "prompt_resolved";
  session_id: string;
  id: string | null;
  /** Set when Stop, Interrupt or the turn's end closed the prompt
   *  unanswered: the turn is over, not running on. */
  cancelled?: boolean;
}

/** The session's state in the runtime changed. */
export interface WSRuntimeState {
  type: "runtime_state";
  session_id: string;
  state: string;
  /** For `failed`: `preparing`, `environment`, `container`, `agent` or `push`. */
  stage: string | null;
  reason: string | null;
}

export interface WSMessageDelta {
  type: "message_delta";
  delta: { type: "text"; text: string };
  /** When set, this delta belongs to a dispatched sub-agent and should
   *  be appended to that sub-agent's streaming buffer instead of the
   *  parent session. None / absent → parent session (default). */
  parent_task_id?: string | null;
}

export interface WSThinking {
  type: "thinking";
  text: string;
  parent_task_id?: string | null;
}

export interface WSToolStart {
  type: "tool_start";
  tool_id: string;
  name: string;
  tool_kind?: string;
  input: Record<string, unknown>;
  parent_task_id?: string | null;
}

export interface WSToolUpdate {
  type: "tool_update";
  tool_id: string;
  input: Record<string, unknown>;
  parent_task_id?: string | null;
}

export interface WSToolEnd {
  type: "tool_end";
  tool_id: string;
  output: string;
  is_error: boolean;
  parent_task_id?: string | null;
}

/** Sub-agent dispatched — bridge maps the SDK's TaskStartedMessage to
 *  this event so the frontend can spin up a Tasks card + Agent pane
 *  the moment dispatch begins. */
export interface WSSubagentStart {
  type: "subagent_start";
  task_id: string;
  /** The parent's tool_use.id that triggered this dispatch. Lets the
   *  chat "Ran agent X" inline row link to the right pane. */
  tool_use_id: string | null;
  description: string;
  task_type: string | null;
}

/** Live progress beat from the SDK's TaskProgressMessage — fires every
 *  few seconds while the sub-agent runs. Carries the cumulative usage
 *  totals so the card metadata can update without re-aggregating. */
export interface WSSubagentProgress {
  type: "subagent_progress";
  task_id: string;
  description: string;
  total_tokens: number;
  tool_uses: number;
  duration_ms: number;
  last_tool_name: string | null;
}

/** Terminal event from TaskNotificationMessage. status is the SDK's
 *  enum: completed | failed | stopped. usage is null for stopped or
 *  errored tasks that didn't report finals. */
export interface WSSubagentEnd {
  type: "subagent_end";
  task_id: string;
  status: "completed" | "failed" | "stopped";
  summary: string | null;
  total_tokens: number | null;
  tool_uses: number | null;
  duration_ms: number | null;
}

export interface WSCost {
  type: "cost";
  usage: Record<string, number>;
  cost_usd: number;
  /** Optional model name — backend includes when known so the
   *  frontend can show "claude-sonnet-4-6" on the message. */
  model?: string;
  /** Set on the last events of a Fleet turn that asked for agent
   *  histories: the turn ends, but the exchange goes on with a follow-up
   *  turn that answers from them, so the chat keeps streaming. */
  continues?: boolean;
}

export interface WSStatus {
  type: "status";
  status: string;
  /** As on `WSCost`: a `done` the exchange goes on after. */
  continues?: boolean;
}

/** Fleet's follow-up turn with the agent histories it asked for
 *  (`[[READ_AGENT:…]]`) starts: the exchange is still streaming. */
export interface WSAgentContextInjected {
  type: "agent_context_injected";
  session_ids: string[];
  continues?: boolean;
}

/** Every agent the session gave work to for one request is done: the
 *  backend starts the session's turn with their reports itself. */
export interface WSAgentResultsInjected {
  type: "agent_results_injected";
  /** How many reports the turn hands over. */
  count: number;
  /** The request they answer, when the backend has it. */
  request?: string | null;
}

export interface WSError {
  type: "error";
  error: string;
}

export interface WSAuthRequired {
  type: "auth_required";
  provider: string;
  url: string;
  opened_in_browser: boolean;
}

/** The session's CLI agent isn't signed in. The renderer shows CliLoginCard,
 *  which signs it in and resumes the prompt on success. */
export interface WSLoginRequired {
  type: "login_required";
  provider: string;
  detail?: string;
  /** The session's account, when it isn't System. */
  account_id?: string;
  login_kind?: "browser" | "api_key" | "provider_key" | "command";
}

/** The backend refused a send: the session is open outside Fleetify, or it
 *  couldn't tell whether it is, or, with a `reason`, for that reason alone.
 *  No turn started and nothing was stored. Mirrors `ExternalInfo` in the
 *  backend's `cli_sessions/guard.rs`. */
export interface WSExternalOpen {
  type: "external_open";
  session_id: string;
  /** `true`: open elsewhere. `null`: that could not be checked, or wasn't. */
  open: boolean | null;
  /** Who holds it. */
  where: "terminal" | "background" | null;
  /** What it is doing there. */
  state: "working" | "idle" | "needs_you" | null;
  /** How Fleetify could make the holder let go: `auto` (it can close the
   *  session itself), `guided` (the user has to) or `none`. */
  release: "auto" | "guided" | "none";
  /** Whether the conversation can be continued in a copy instead. */
  can_copy: boolean;
  /** Why the send was refused, when where the session is open has nothing
   *  to do with it, in words to show as they are: an Enhance on a session
   *  from a terminal. */
  reason?: string;
}

/** The backend mirrored what a terminal wrote to the session's transcript
 *  into its stored messages. */
export interface WSTranscriptImported {
  type: "transcript_imported";
  session_id: string;
  /** Messages stored. Can be 0 when the import only removed some. */
  count: number;
  /** Messages removed, after a rewind in the terminal. */
  removed: number;
}

export interface WSDispatchAck {
  type: "dispatch_ack";
  target_id: string;
  task: string;
  success: boolean;
  message: string;
  /** True for the MCP `dispatch_to_agent` path: the chat already shows a
   *  "Dispatched: …" tool row, so the renderer creates the Tasks/Agent-pane
   *  sub-agent card WITHOUT adding a duplicate "Dispatching…" chat bubble. */
  tool_card?: boolean;
}

export interface WSDispatchResult {
  type: "dispatch_result";
  target_id: string;
  /** Target agent's title (was looked up via app-store on the live event;
   *  backend now includes it so the card renders correctly even before
   *  the sessions list has hydrated). */
  target_name?: string;
  /** Absolute path of the target agent's working folder. */
  project_path?: string;
  task: string;
  success: boolean;
  summary: string;
  artifacts?: Array<{
    artifact_id: string;
    artifact_type: "code" | "file" | "data" | "report" | "image";
    name: string;
    content: string;
    language?: string;
    size_bytes?: number;
    created_by?: string;
    agent_name?: string;
  }>;
}

export interface WSDispatchIncoming {
  type: "dispatch_incoming";
  text: string;
  timestamp?: string;
}

/** Live mirror of a target agent's stream while a dispatch is in flight.
 *  Backend filters to the high-signal event kinds — text/thinking deltas,
 *  tool starts/ends, errors — so the staff chat can render a glance
 *  preview under the dispatch_pending card without leaving the Fleet view. */
export interface WSDispatchStream {
  type: "dispatch_stream";
  target_id: string;
  kind: "message_delta" | "thinking" | "tool_start" | "tool_end" | "error" | "cost";
  text?: string;
  tool_name?: string;
  tool_id?: string;
  is_error?: boolean;
  error?: string;
  /** Sub-agent tool stdout/result, forwarded on `tool_end` so the parent's
   *  dispatched tool cards show output, not just the command. */
  output?: string;
  /** Sub-agent per-turn token usage, forwarded on `kind:"cost"`; the Tasks
   *  card accumulates these into a live token total. */
  total_tokens?: number;
}

/** Lifecycle status update from the backend dispatch handler. Fires on
 *  three transitions:
 *    "received"  — task accepted, target was already idle/running
 *    "starting"  — target was stopped/error/idle, auto-waking up
 *    "running"   — bridge yielded its first stream event
 *  The pending card reads `phase` to render a status badge so the
 *  user can tell which stage the dispatch is in instead of staring at
 *  a silent spinner during the 2-5s bridge boot window. */
export interface WSDispatchProgress {
  type: "dispatch_progress";
  target_id: string;
  agent_name: string;
  phase: "received" | "starting" | "running";
  /** True when the backend had to auto-wake a stopped/error agent. */
  auto_woken?: boolean;
}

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

export interface WSDispatchPermissionRequest {
  type: "dispatch_permission_request";
  request_id: string;
  agent_id: string;
  agent_name: string;
  tool_name: string;
  command: string;
}

export interface WSDispatchPermissionResolved {
  type: "dispatch_permission_resolved";
  request_id: string;
  approved: boolean;
}

export interface WSAgentReport {
  type: "agent_report";
  agent_id: string;
  agent_name: string;
  message: string;
  level: "info" | "warn" | "error";
}

export interface WSAgentStopped {
  type: "agent_stopped";
  target_id: string;
  name: string;
}

export interface WSAgentRestarted {
  type: "agent_restarted";
  target_id: string;
  name: string;
}

/** Backend → frontend "enhance_done" event. Fired by the
 *  prompt-enhance flow (wand button) instead of persisting an
 *  assistant chat message. The text field IS the rewrite the
 *  chat-input should adopt. ws-manager catches this and resolves
 *  its pending enhance promise. */
export interface WSEnhanceDone {
  type: "enhance_done";
  text: string;
}

/** Fired when a /compact (claude+codex) or /compress (gemini) flow
 *  enters the running phase. The frontend uses it to insert an
 *  inline "Compacting…" / "Compressing…" status pill (role=system,
 *  type=compaction_status) and lock the input.
 *  `command` is the actual provider command that was sent so the
 *  UI label can mention "/compact" or "/compress" if it wants to. */
export interface WSCompactionStatus {
  type: "compaction_status";
  state: "starting";
  provider: string;
  command: string;
}

/** One step of making a container ready for a `docker-run` session.
 *
 *  Emitted on the first turn only, while the image is pulled and the
 *  container started — a cold `docker pull` runs for minutes, and reporting
 *  nothing is indistinguishable from a hang. `pct` is a 0–1 fraction and is
 *  only present for the pull; the other steps are single beats. */
export interface WSContainerSetup {
  type: "container_setup";
  /** `pull` | `start` | `verify`. */
  step: string;
  /** Already phrased for the user by the backend; rendered verbatim. */
  detail: string;
  pct: number | null;
}

/** Provisioning finished. `error` non-null means it failed — a normal
 *  `error` event follows immediately, so the pill only has to clear. */
export interface WSContainerSetupDone {
  type: "container_setup_done";
  error: string | null;
}

/** Interim progress while the app-owned summariser streams. `pct` is a
 *  monotonic 0–100 the inline pill renders as a progress bar; `phase` is
 *  "prepare" | "summarize" | "persist". Emitted between compaction_status
 *  and compaction_done. */
export interface WSCompactionProgress {
  type: "compaction_progress";
  pct: number;
  phase: string;
}

/** Fired when the app-owned compactor finishes. `pre_chars`/`post_chars`
 *  measure transcript size before/after summarisation (the prior token-
 *  based metric was Claude-only; switching to char counts gives every
 *  provider a comparable number). `pre_message_count` is the row count
 *  the compactor hard-deleted. `compact_at` is the ISO timestamp the
 *  backend stamped on the session row — the frontend uses it to drop
 *  pre-compact messages from the local store in lockstep with the
 *  server. `error` is non-null when the summariser model failed; the
 *  inline status flips to "Compact failed" and the message hard-delete
 *  is skipped. */
/** Web citation emitted by search-grounded providers (Perplexity Sonar).
 *  ws-manager buffers these during streaming and pushes a single
 *  CitationBlock onto the assistant message when the stream finalizes. */
export interface WSCitation {
  type: "citation";
  url: string;
  title?: string | null;
  snippet?: string | null;
}

/** Richer search-result row from Perplexity's `search_results` field. */
export interface WSSearchResult {
  type: "search_result";
  url: string;
  title: string;
  snippet?: string | null;
  date?: string | null;
}

export interface WSCompactionDone {
  type: "compaction_done";
  provider: string;
  pre_chars: number | null;
  post_chars: number | null;
  pre_message_count: number | null;
  compact_at: string | null;
  model: string | null;
  trigger: string;
  /** The generated summary text. Persisted as an assistant message on
   *  the backend (tagged with `[fleet:compact-summary]`) and echoed here
   *  so the frontend can render the "Conversation summary" card without
   *  a follow-up fetch. */
  summary?: string | null;
  /** ID of the persisted summary message row — matches what the backend
   *  wrote to the DB, so reloads agree with the live state. */
  summary_message_id?: string | null;
  /** ISO timestamp the summary message was stamped at. Always slightly
   *  after `compact_at` (by ~1ms) so the chat sorts as /compact then
   *  summary on reload. */
  summary_at?: string | null;
  error?: string | null;
}

/** Live model catalog for an agent that sources its models at runtime
 *  (OpenCode over ACP) rather than from the static provider catalog. */
export interface WSAvailableModels {
  type: "available_models_update";
  models: Array<{ id: string; label: string }>;
  current_model: string;
}

/** Runtime slash commands advertised by an agent (OpenCode over ACP). */
export interface WSSlashCommands {
  type: "slash_commands_update";
  commands: Array<{ name: string; description: string }>;
}

/** Cursor's blocking `cursor/ask_question` extension request. The renderer
 *  shows a multiple-choice card and round-trips a `cursor_question_response`
 *  carrying the chosen option ids; the bridge unblocks the agent with it. */
export interface WSCursorAskQuestion {
  type: "cursor_ask_question";
  id: string;
  /** The digest of the request; the answer echoes it. */
  digest?: string;
  session_id: string;
  title?: string;
  questions: Array<{
    id: string;
    prompt: string;
    options: Array<{ id: string; label: string }>;
    allowMultiple?: boolean;
  }>;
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

/** Cursor's blocking `cursor/create_plan` extension request. The renderer
 *  shows a plan-approval card and round-trips a `cursor_plan_response`. */
export interface WSCursorCreatePlan {
  type: "cursor_create_plan";
  id: string;
  /** The digest of the request; the answer echoes it. */
  digest?: string;
  session_id: string;
  name?: string;
  overview?: string;
  plan: string;
  todos: Array<{ id: string; content: string; status: string }>;
  phases: Array<{
    name: string;
    todos: Array<{ id: string; content: string; status: string }>;
  }>;
}

/** How the agent's account is billed and its plan's usage windows (backend `bridges/usage.rs`). */
export interface WSUsage {
  type: "usage";
  session_id: string;
  provider: string;
  billing: "subscription" | "api" | null;
  plan: string | null;
  windows: { id: string; used: number | null; resets_at: number | null; status: "ok" | "warning" | "limited"; minutes: number | null; overage: boolean }[];
}

/** How full the session's context window is after the turn (backend `BridgeEvent::Context`). */
export interface WSContext { type: "context"; session_id: string; used: number; window: number }

/** What the agent is going through right now (backend `BridgeEvent::Live`). */
export interface WSLive { type: "live"; session_id: string; kind: string; detail: Record<string, unknown> }

/** How the turn went: times, model calls, stop reason, denials, tokens per model (backend `BridgeEvent::TurnStats`). */
export interface WSTurnStats { type: "turn_stats"; session_id: string; [k: string]: unknown }

/** What the session runs with (backend `BridgeEvent::Env`). */
export interface WSEnv { type: "env"; session_id: string; env: Record<string, unknown> }

export type WSServerMessage =
  | WSEnv
  | WSTurnStats
  | WSLive
  | WSContext
  | WSUsage
  | WSInitMessage
  | WSResync
  | WSCommandAccepted
  | WSCommandRejected
  | WSSendCancelled
  | WSPromptResolved
  | WSRuntimeState
  | WSMessageDelta
  | WSThinking
  | WSToolStart
  | WSToolUpdate
  | WSToolEnd
  | WSSubagentStart
  | WSSubagentProgress
  | WSSubagentEnd
  | WSCost
  | WSStatus
  | WSError
  | WSDispatchAck
  | WSDispatchResult
  | WSDispatchIncoming
  | WSAgentContextInjected
  | WSAgentResultsInjected
  | WSDispatchStream
  | WSDispatchProgress
  | WSPermissionRequest
  | WSAgenticPermissionRequest
  | WSDispatchPermissionRequest
  | WSDispatchPermissionResolved
  | WSAgentReport
  | WSAgentStopped
  | WSAgentRestarted
  | WSEnhanceDone
  | WSCompactionStatus
  | WSContainerSetup
  | WSContainerSetupDone
  | WSCompactionProgress
  | WSCompactionDone
  | WSCitation
  | WSSearchResult
  | WSAvailableModels
  | WSSlashCommands
  | WSCursorAskQuestion
  | WSAskUserQuestion
  | WSCursorCreatePlan
  | WSAuthRequired
  | WSLoginRequired
  | WSExternalOpen
  | WSTranscriptImported
  | WSSpawnForm;
