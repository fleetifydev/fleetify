# Agent Bridges & the WebSocket Protocol

How a chat turn flows from the renderer, through a **bridge** (the adapter for one
provider/transport), back to the UI as a stream of events.

> Related: [`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md) (how a bridge is
> *selected*), [`MCP_INTEGRATION.md`](MCP_INTEGRATION.md), [`MODEL_DISCOVERY.md`](MODEL_DISCOVERY.md).

---

## 1. The bridge abstraction

A **bridge** owns the transport to one provider and exposes a uniform contract:

```rust
async fn send_message(&self, msg: &str, ctx: BridgeContext) -> Result<mpsc::Receiver<BridgeEvent>>;
async fn abort(&self);
```

`send_message` returns a **stream of `BridgeEvent`s**; the chat router forwards
each one to the renderer over WebSocket. Every concrete bridge is a variant of
`AnyBridge` (`crates/fleetify-backend/src/bridges/mod.rs`):

| Variant | Provider(s) | Transport family |
|---|---|---|
| `Claude` | claude-code | subprocess `claude --output-format stream-json` |
| `Codex` | codex-cli | `codex app-server` (JSON-RPC over stdio) |
| `OpenCode` | opencode | **ACP** (`opencode acp`) |
| `Cursor` | cursor-cli | **ACP** (`cursor-agent acp`) + `cursor/*` extensions |
| `Hermes` | hermes-agent | **ACP** (`hermes acp`) |
| `GitHubCopilot` | github-copilot | **ACP** (`copilot --acp`) |
| `Kimi` | kimi-code | **ACP** (`kimi acp`) |
| `GrokCli` | grok-build | **ACP** (`grok agent stdio`); http/sse MCP only |
| `AcpAgent` | kilo-cli / cline-cli / qwen-code / goose / kiro-cli / oh-my-pi / openclaw / antigravity-cli | **ACP**, one generic bridge configured per agent (`acp_agent::AcpProfile`) |
| `Pi` | pi-agent | Pi's JSONL RPC mode (`pi --mode rpc`) |
| `AntigravitySdk` | antigravity-sdk | Python sidecar (NDJSON over stdout) |
| `OpenAICompat` | ollama / ollama-cloud | HTTP `/chat/completions` SSE (single-shot, no tools) |
| `Agentic` | openai / anthropic / deepseek / grok / nvidia-nim / kimi-api / gemini-api / openrouter / cloudflare-workers-ai | HTTP-compat wrapped in a tool-use loop |
| `Perplexity` | perplexity | HTTP SSE + citation/search parsing |
| `OpenAI` | — | retired (test-only) |

`BridgeContext { base_url_override, extra_headers, model_override }` carries
per-message overrides from the routing layer and the model picker.

---

## 2. `BridgeEvent` → WebSocket

Bridges emit `BridgeEvent`s; `BridgeEvent::to_json()` (`bridges/mod.rs`) serializes
each to the WS message the renderer consumes. The chat router publishes it to the
session runtime, which logs it, adds `session_id` and `seq`, and writes it to every
socket that follows the session.

| `BridgeEvent` | WS `type` | Notes |
|---|---|---|
| `Status` | `status` | `running` / `done` (`done` ends the stream) |
| `Init` | `init` | session id, model, tools_count |
| `MessageDelta` | `message_delta` | streamed assistant text |
| `Thinking` | `thinking` | reasoning chunk |
| `ToolStart` / `ToolUpdate` / `ToolEnd` | `tool_start` / `tool_update` / `tool_end` | tool-use lifecycle |
| `Cost` | `cost` | `usage`, `cost_usd`, `model` |
| `AvailableModels` | `available_models_update` | `{ models:[{id,label}], current_model }` — see [`MODEL_DISCOVERY.md`](MODEL_DISCOVERY.md) |
| `SlashCommands` | `slash_commands_update` | agent's available `/commands` |
| `PermissionRequest` | `permission_request` | tool approval (CLI-MCP path) |
| `Citation` / `SearchResult` | `citation` / `search_result` | Perplexity |
| `CompactBoundary` | `compact_boundary` | context-compaction marker |
| `AuthRequired` | `auth_required` | intercepted by the router to open the OS browser |
| `Error` | `error` | surfaced to the user (now includes ACP `error.data.details`) |

---

## 3. The WebSocket protocol

One multiplexed socket (`src/services/ws-manager.ts`) carries all sessions.

A turn belongs to the session's actor, not to the socket. A closed socket ends
nothing. A socket only subscribes to sessions and sends them commands: the
session runtime (`crates/fleetify-session-runtime`) runs the turn, keeps its
prompts and queued sends, and logs every event it sends, so a window that
reconnects or reloads picks the turn up where it is.

**Outbound (renderer → backend):**

| `type` | Shape |
|---|---|
| `send` | `{ session_id, message, images? }` |
| `enhance_prompt` | `send` with `[fleet:enhance-prompt]` prefix |
| `permission_response` | `{ session_id, id, approved, always, digest, always_key? }` — `always` records the request's own key: its tool plus the command or path its card showed. The answer echoes it as `always_key`, from its prompt's frame, and the runtime records it only when it is that prompt's key |
| `ask_user_question_response` | `{ session_id, id, answered, answers, digest }` |
| `model_switch` | `{ session_id, model }` |
| `config_switch` | `{ session_id, config_id, value }` (effort/mode for ACP agents) |
| `auth_code` | `{ session_id, code }` |
| `abort` | `{ session_id }` |
| `cursor_question_response` / `cursor_plan_response` | Cursor extension replies: `{ session_id, id, outcome, digest }` |
| `subscribe` / `unsubscribe` | `{ session_ids }` multiplex management; `subscribe` also takes `resume: { <session_id>: { epoch, seq } }`, the last position the window has of each |

Every row but `subscribe` / `unsubscribe` is a command, and also carries
`command_id` (minted by the renderer) and `expires_at` (Unix ms). A command sent
again with the same ID is carried out once, and one that arrives past its expiry
is refused. The renderer gives a `send` 10 minutes and any other command 30
seconds, and writes each again after a reconnect until the backend accepts or
refuses it. An answer's `digest` is the one its prompt came with; an answer
without one is refused.

**Inbound (backend → renderer):** the `BridgeEvent` set above, plus
`tool_permission_request` (`{ id, digest, tool_name, tool_description, command,
input, can_always_allow, always_key? }`: `command` is the command, path or raw
input in full, `input` the input the tool runs with (Claude's tool input, Codex's
approval params, an ACP tool call's `rawInput`), read by the bridge that sent the
prompt, `can_always_allow` false when nothing on the card is narrow enough to
scope an "Always allow" to, and `always_key`, when it is true, what one "Always
allow" covers), plus the
**dispatch** family for Fleet's agent-to-agent protocol (`dispatch_ack`,
`dispatch_incoming`, `dispatch_stream`, `dispatch_progress`, `dispatch_result`),
the **subagent** family (`subagent_start/progress/end`), and Cursor's
`cursor_ask_question` / `cursor_create_plan`. Full union: `src/types/chat.ts`.

Every frame the runtime logs for a session carries that record's `seq`, its
position in the session's event log; the renderer drops one it already has.
The prompt frames (`tool_permission_request`, `permission_request`,
`ask_user_question`, `cursor_ask_question`, `cursor_create_plan`) carry the
`digest` of the request. The runtime's own frames:

| `type` | Meaning |
|---|---|
| `init` | The first frame of a subscription, with `model: "pending"`. `epoch` and `seq` are the position the frames after it continue from; `state` is the session's state; `resumed` says whether they continue from the position the window asked for; `turn` is the turn in flight (`{ command_id, meta }`), whose frames follow from its first one when not resumed. |
| `resync` | As `init`, for a subscription that fell behind or whose log started a new epoch: the window shows the session afresh. |
| `command_accepted` | A command was accepted (`kind`, `queued`, and `text` for a send), or, with `duplicate: true`, was already carried out. |
| `command_rejected` | A command was refused: `reason` is `expired`, `stale_owner`, `unknown_prompt`, `digest_mismatch` or `not_ready`. |
| `send_cancelled` | A queued send that a Stop cancelled before it ran. |
| `prompt_resolved` | A prompt (`id`) was answered, in this window or another. |
| `runtime_state` | The session's state changed (`state`, and `stage` and `reason` for a failure). |

Dispatched work is grouped into **missions** (`services/fleet_mission.rs`): each
message the user writes to a session, and each Fleet Hub batch, is a request of
its own, and the tasks given out for it carry a team briefing (the request, the
other agents on it, the agents of other requests in the same folder, the report
to end with). When the last task of a mission ends, the backend sends the caller
every report itself: an `Op::Send` of its own through the session runtime, which
queues it like the user's and runs it once the session is free, with no window
open. `agent_results_injected` (`{ count, request }`) starts that turn, and its
stored message begins with `[fleet:agent-results]`; like a READ_AGENT
follow-up's, the turn's notes name it, so a window that attaches mid-turn shows
it once.

The renderer buffers `message_delta`/`thinking` on `requestAnimationFrame` (vsync,
hard-capped per buffer) and finalizes the message on `status: done`. When its
socket closes, it keeps a streaming turn on screen for 30 seconds while it
reconnects, and resumes each session from the last position it has.

---

## 4. Transport families

### ACP (`bridges/acp.rs` — shared `AcpClient`)

OpenCode, Cursor, GitHub Copilot, Kimi Code, Grok Build and **Hermes** all speak the
[Agent Client Protocol](https://agentclientprotocol.com): JSON-RPC 2.0 over
line-delimited stdio. `AcpClient` is transport-agnostic:

- `attach(reader, writer)` starts a read loop that routes responses to pending
  calls and notifications (`session/update`) / inbound requests
  (`session/request_permission`, `fs/read_text_file`, `fs/write_text_file`) to
  handlers.
- Typical flow: `initialize` → `session/new` (or `session/load` to resume) →
  `session/prompt`; model switching via `session/set_model` /
  `session/set_config_option`; cancel via `session/cancel`.
- `session/new` returns the agent's offered model list (`models.availableModels`),
  which the bridge re-emits as `AvailableModels`.
- Errors carry an `error.data.details` field that the client now surfaces (so
  "Internal error" becomes the agent's actionable message).

Cursor adds blocking extension requests (`cursor/ask_question`,
`cursor/create_plan`) handled via the generic-request mechanism.

### The generic ACP bridge (`bridges/acp_agent.rs`)

Kilo, Cline, Qwen Code, Goose, Kiro, oh-my-pi and OpenClaw share one bridge. Each
`AcpProfile` says only what the protocol can't: how to start the agent, the env it
needs (Cline's `CLINE_SESSION_BACKEND_MODE=local`, Kilo's per-spawn
`KILO_SERVER_PASSWORD`), whether it takes Fleet's MCP servers at all (Cline and
OpenClaw take none), how to make it ask before acting (Goose's default mode
approves everything, so sessions switch to `approve`; Kilo runs commands and
writes files unasked unless spawned with `KILO_PERMISSION` set to `ask`) or
plan, and its own "sign in first" phrases. It is made to ask in every mode
but the bypass ones; a request nobody can answer (no dialog: a dispatched
task, the staff agent) is refused, as OpenCode's bridge refuses it, so the
session's mode is never quietly widened. A mode switch that doesn't take ends
the start instead of running the agent wider, `plan` uses the agent's asking
mode when it has no planning one, and `fs/write_text_file` is refused in
`plan` whatever the agent asked. Setup calls after `initialize` have
deadlines, and Stop is honoured even when it comes before the prompt went
out. Everything else is read from the agent:

- **Resume:** `session/load` only when `initialize` advertises `loadSession`.
  The history an agent replays while answering it (Kilo streams every past
  message and tool call) is dropped in `AcpClient`, which buffers only state
  updates (commands, modes, config, usage) until a turn's handler is set:
  Fleet already holds the transcript.
- **MCP servers:** stdio always; http and sse entries only when
  `mcpCapabilities` advertises them (Goose takes http but refuses a session
  with an sse entry; Kiro takes stdio only).
- **Models:** `session/new`'s `models`, else its `configOptions` model entry;
  switched with `session/set_config_option` when the agent files the model there
  (Kilo, Goose, Kiro, omp), else `session/set_model`.
- **Modes:** `session/set_mode` for a listed mode, else the `mode` config option.
- **Permissions:** answered by Fleet's mode (bypass allows all, `acceptEdits`
  reads and edits, `plan` only reads; the rest ask the user), with the option
  picked by its ACP `kind`, never a guessed id.
- **Cost:** `usage_update`'s running total, as the growth since the last turn;
  otherwise priced from the turn's tokens.

### Pi (`bridges/pi.rs`)

Pi has no ACP server, by its maintainer's choice; its documented integration is
`pi --mode rpc`: strict JSONL (split on LF only), commands with an optional `id`
that their `response` repeats, and session events without one. A turn sends
`prompt`, streams `message_update` text/thinking deltas and `tool_execution_*`,
and ends on `agent_settled`; `abort` cancels; `get_available_models` / `set_model`
handle models (`provider/model`); `--session <id>` resumes. Pi reads MCP
servers only from its own `mcp.json`.

Pi has no permission system of its own; its documented way to add one is an
extension. In every mode but the bypass ones Fleetify loads a small one
(`--extension`, written to `$FLEETIFY_HOME/agents/pi/fleet-permissions.js`)
whose `tool_call` handler calls `ctx.ui.confirm`, which reaches the bridge as an
`extension_ui_request`. The bridge answers by the session's mode: Pi's
read-only tools pass, edits pass in `acceptEdits`, `plan` refuses the rest
(and runs Pi with `--tools read,grep,find,ls`), and every other call asks the
user — refused when no dialog is wired. Other extensions' dialogs are
answered `cancelled`. One deadline covers each command's write and answer, a
write that times out marks the connection broken, and a connection whose Pi
exited is dropped so the next turn starts it again.

### Other transports

- **Claude** (`bridges/claude.rs`) — spawns `claude --output-format stream-json`;
  parses each NDJSON event into `BridgeEvent`s. Resume via `--resume <id>`
  (swapped to `--continue` if the id was orphaned). Permission via
  `--permission-prompt-tool` → the backend's in-process HTTP MCP (no sidecar).
- **Codex** (`bridges/codex.rs` + `codex_client.rs`) — `codex app-server`, a
  JSON-RPC 2.0 stdio server.
- **HTTP-compat** (`bridges/openai_compat.rs`) — POST `/chat/completions` with SSE
  streaming; per-provider base URL/headers/models from the catalog. Perplexity
  extends it to emit `citation`/`search_result`.
- **Agentic runner** (`bridges/agentic_runner.rs`) — wraps an HTTP-compat provider
  in a real tool-use loop (`drive_agentic_loop`), translating `TurnEvent`s to
  `BridgeEvent`s and gating tool use through an interactive permission prompt.
  This is why HTTP API providers can use tools, not just chat.
- **Antigravity CLI** — a profile of the generic ACP bridge (`agy acp`). Its ACP
  session id is agy's conversation id. `bridges/antigravity.rs` keeps what is
  agy-specific: finding the binary, trusting the session's folder in agy's
  settings before the spawn, deleting the conversation a model-list probe saves,
  and the startup sweep of MCP config entries the earlier `agy -p` bridge left
  behind.
- **Antigravity SDK** (`bridges/antigravity_sdk.rs`) — spawns a Python sidecar
  that emits NDJSON events; one process per turn; model set via
  `LocalAgentConfig(model=…)`.

---

## 5. Permissions

Dangerous tool calls route back to the renderer for approval; on timeout/error
the default is **deny**.

A prompt waits for its answer while no window is connected: a window that
connects later shows it. An answer names the prompt and the digest of the
request it was shown for, and is applied only to that request. When the turn
ends first, the prompt is cancelled.

- **Claude** — the CLI calls the backend's in-process permission MCP over HTTP
  (`/api/internal/mcp/permission/{sid}`, no sidecar binary); the turn's prompt,
  held by the session runtime, awaits the user's answer and replies.
- **ACP bridges** — `session/request_permission` is answered by the bridge's
  permission handler (matched by option `kind`: `allow_once` / `reject_once` /
  …). A JSON-RPC id may be a number or a string (agy sends strings); the answer
  carries it back as it came.
- **Agentic runner** — an in-loop `InteractiveGate` awaits
  `/api/chat/permission_response` (5-minute timeout).

Bypass modes (`bypassPermissions` / `dontAsk`, and the native `yolo` /
`always-proceed`) auto-allow; staff sessions skip the dialog (they only call
read-only tools). A turn the Fleet dispatches is bound to no window, but it
holds the target session's turn, so its prompts are the session's prompts, as
above (`services::dispatch_prompts`): they go to every window subscribed to the
target session, the session view shows the dialog and the Fleet map the card,
and the first answer from either resolves it. A prompt nobody answers in 30
minutes is refused, and its card closes. A request with nobody to ask at all (the staff
session) is refused, and on the generic ACP bridge the turn ends with an error
that names the step and how to get past it.

---

## 6. Session resume

The previous ACP/Claude session id is persisted as `session.claude_session_id`
(populated from the prior turn's `Init`). On the next turn the bridge resumes:
Claude `--resume`, ACP `session/load` (falling back to `session/new`; for the
Antigravity CLI the session id is agy's conversation id).

---

## Key files

| Concern | File |
|---|---|
| Bridge enum + events + serialization | `crates/fleetify-backend/src/bridges/mod.rs` |
| Shared ACP transport | `crates/fleetify-backend/src/bridges/acp.rs` |
| Per-provider bridges | `crates/fleetify-backend/src/bridges/*.rs` |
| Permission gate | `crates/fleetify-backend/src/bridges/permission.rs` (`PermissionHandler`, `format_command`), `crates/fleetify-backend/src/services/session_runtime.rs` (the prompt adapters, `ChatTurnDriver`) |
| Turn flow + dispatch | `crates/fleetify-backend/src/routers/chat.rs` |
| The WebSocket connection | `crates/fleetify-backend/src/routers/chat_conn.rs` |
| Session runtime (actor, event log, commands, prompts) | `crates/fleetify-session-runtime/` |
| WS client (renderer) | `src/services/ws-manager.ts` |
| WS message types | `src/types/chat.ts` |
