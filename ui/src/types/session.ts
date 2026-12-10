export type SessionStatus =
  | "running"
  | "waiting"
  | "idle"
  | "error"
  | "starting"
  | "stopped";

export type AgentTool =
  // ── "Auto" routing sentinel ──
  // Not a real agent. When a session's tool/model is "auto", the dispatch
  // layer routes to the best (provider, model) per turn via the router
  // (Not Diamond, or the offline built-in router as fallback). The renderer
  // surfaces it as a neutral "Auto" chip — never dispatched as a literal agent.
  | "auto"
  | "claude-code"
  | "codex-cli"
  | "aider"
  | "opencode"
  | "custom"
  // ── Cloud HTTP providers from the registry (Settings → Models) ──
  // These map to the same `session.tool` column the CLI agents use;
  // chat.rs's dispatch keys off the bare string so the backend doesn't
  // need to know about the union — only the renderer does.
  | "openai"
  | "deepseek"
  | "grok"
  | "nvidia-nim"
  | "kimi-api"
  | "gemini-api"
  | "perplexity"
  | "openrouter"
  | "ollama"
  | "ollama-cloud"
  | "kimi-code"
  // CLI agents added 2026-11-30 (generic ACP bridge; Pi over its RPC mode).
  | "kilo-cli"
  | "cline-cli"
  | "qwen-code"
  | "goose"
  | "kiro-cli"
  | "oh-my-pi"
  | "pi-agent"
  | "openclaw";

export interface Session {
  id: string;
  title: string;
  project_path: string;
  group_path: string;
  tool: AgentTool;
  command: string;
  status: SessionStatus;
  pinned: boolean;
  parent_id: string | null;
  worktree_path: string | null;
  worktree_branch: string | null;
  claude_session_id: string | null;
  model_name: string | null;
  /** Which provider/agent account drives this session (null ⇒ System). */
  account_id?: string | null;
  /** Provenance. null/undefined ⇒ a normal Fleetify-created session.
   *  'claude-bg' ⇒ auto-surfaced from a backgrounded Claude Code CLI
   *  session (`/background`) by the backend poller. The Fleet panel
   *  badges these so the user knows the row mirrors an external CLI run. */
  origin?: string | null;
  /** Who holds this session while it is open outside Fleetify: one of the
   *  user's terminals, or the CLI's background supervisor. null/undefined ⇒
   *  not open elsewhere. */
  external_where?: "terminal" | "background" | null;
  /** What it is doing there. `needs_you` ⇒ it waits for an approval or an
   *  answer in the terminal. */
  external_state?: "working" | "idle" | "needs_you" | null;
  /** Last time the backend saw it open elsewhere. Never cleared, so it also
   *  says the row was once open in a terminal (see `isTerminalLinked`). */
  external_seen_at?: string | null;
  /** Set when the user sends to the row from Fleetify. From then on it
   *  counts as brought into Fleetify. */
  adopted_at?: string | null;
  /** Set when the user opens the row in Fleetify. */
  viewed_at?: string | null;
  /** Who archived the row: `auto` (the backend's clean-up, not a dismissal)
   *  or `user`. null on a row archived before this field existed. */
  archived_by?: "auto" | "user" | null;
  permission_mode: string;
  session_mode: string;
  order_idx: number;
  created_at: string;
  last_accessed: string | null;
  /** When the session's newest message was written: for a session another
   *  app writes, what Fleetify last copied from it. Only the session list
   *  sends it, and not for a session without messages. */
  last_message_at?: string | null;
  notes: string | null;
  archived_at?: string | null;
  budget_limit?: number | null;
  budget_used?: number;
  use_worktree?: boolean;
  effort?: "low" | "medium" | "high" | "extra_high" | "max" | "ultra_code";
  sandbox?: string | null;
  tool_overrides?: string | null;
  /** Where the agent process runs. Orthogonal to the *source* (Local /
   *  Git / Remote), which is what `project_path` describes — a git
   *  worktree session can be `docker-run`, and then host git still
   *  operates on the checkout the container bind-mounts.
   *
   *  - `host`          — spawn on this machine (the default)
   *  - `docker-attach` — exec into a container the user already runs;
   *                      the files live inside it, so there is no host
   *                      workspace and the Git surface does not apply
   *  - `docker-run`    — Fleetify provisions a container from
   *                      `container_image` and mounts `project_path`
   *  - `ssh`           — on the saved server `remote_connection_id`, in
   *                      `remote_workdir` there; `project_path` holds only
   *                      a display marker, `ssh://<name><workdir>` */
  exec_mode?: "host" | "docker-attach" | "docker-run" | "ssh";
  /** The saved server an `ssh` session runs on. */
  remote_connection_id?: string | null;
  /** The folder on that server the agent works in, absolute. */
  remote_workdir?: string | null;
  container_id?: string | null;
  /** Working directory INSIDE the container. Distinct from
   *  `project_path`, which stays the HOST path for `docker-run`. */
  container_workdir?: string | null;
  /** Image to provision from. Only meaningful for `docker-run` — an
   *  attached container already exists and its image is not ours to pick. */
  container_image?: string | null;
  /** Tier B of the credential strategy: copy this provider's sign-in file
   *  into the container. Off by default — it carries a host login across
   *  the boundary, so it is never implicit. */
  container_mount_credentials?: boolean;
  /** Recipe a `docker-run` container comes from: a named `image` (default),
   *  the project's `dockerfile`, or a `compose` service. */
  container_source?: "image" | "dockerfile" | "compose";
  /** Dockerfile or compose file path, relative to the project folder. */
  container_file?: string | null;
  /** Compose service the agent runs in. */
  container_service?: string | null;
  /** Renderer-only flag: this session was created client-side by
   *  `beginDraft` and has no backend row yet. `commitDraft` swaps it
   *  out for a server-issued Session (which never carries this flag)
   *  the moment the user fires the first message. The backend never
   *  sees this field — SessionCreate doesn't model it, so extra keys
   *  get dropped silently. Every code path that touches the backend
   *  (WS subscribe, /detail polling, history fetch, infinite scroll)
   *  must early-out when `local_only` is true. */
  local_only?: boolean;
  /** Renderer-only: a git URL the user picked via the Git source
   *  picker but hasn't cloned yet. `commitComposer` clones it and
   *  drops this field before the session lands in the backend; never
   *  shipped over the wire. Co-exists with `project_path`: the chip
   *  prefers this URL while the clone is deferred. */
  pending_clone_url?: string | null;
  /** Renderer-only: branch picked for the pending clone (ls-remote fed).
   *  Consumed by `commitComposer` (clone `--branch` when worktree is off,
   *  `base_branch` on createSession when it's on); never persisted. */
  pending_clone_branch?: string | null;
}

export interface Group {
  path: string;
  name: string;
  parent_path: string | null;
  order_idx: number;
  default_path: string | null;
}
