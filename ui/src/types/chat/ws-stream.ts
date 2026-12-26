/** WebSocket frames for one turn as it streams: text, thinking, tools, subagents, cost, status, errors, sign-in, compaction, containers, citations, models and usage. */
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
  /** The agent's own word for the task, when it says (Claude Code:
   *  `local_bash` for a command it left running, `local_agent` for a
   *  sub-agent, `local_workflow`). */
  kind?: string | null;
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

export interface WSError {
  type: "error";
  error: string;
  /** The command that failed, when the error is about one: another
   *  backend's session couldn't carry it out. */
  command_id?: string;
  /** That backend couldn't be reached: the command may still land. */
  unreachable?: boolean;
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

/** A turn on a server didn't start: what is missing and the fixes offered.
 *  No `status: done` follows. Mirrors `remote_turn::refusal_frame`. */
export interface WSRemoteRefusal {
  type: "remote_refusal";
  session_id: string;
  reason: string;
  message: string;
  actions: string[];
  connection_id: string;
  server: string;
  provider_id: string | null;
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

/** What an Auto turn was routed to, and the effort the agent really runs with (backend `routers::chat`). */
export interface WSRouted { type: "routed"; session_id: string; agent: string; model: string; effort: string | null; requested_effort: string }

/** What the agent is going through right now (backend `BridgeEvent::Live`). */
export interface WSLive { type: "live"; session_id: string; kind: string; detail: Record<string, unknown> }

/** How the turn went: times, model calls, stop reason, denials, tokens per model (backend `BridgeEvent::TurnStats`). */
export interface WSTurnStats { type: "turn_stats"; session_id: string; [k: string]: unknown }

/** What the session runs with (backend `BridgeEvent::Env`). */
export interface WSEnv { type: "env"; session_id: string; env: Record<string, unknown> }
