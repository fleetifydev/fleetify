# Permissions

How Fleetify exposes each provider's **native permission surface** — the modes shown in the
composer/toolbar permission picker, the optional sandbox axis, and the per-tool allow/deny
matrix — plus exactly which provider offers which.

Everything here is driven by the single lookup in
[`crates/fleetify-backend/src/providers/capabilities.rs`](../crates/fleetify-backend/src/providers/capabilities.rs)
(`permission_capability`, `tool_matrix`, `config_timing`), served to the renderer over the
`providers_list_catalog` IPC as `ProviderTile.capabilities`, and consumed by each bridge at
spawn/turn time. See [`EFFORTS.md`](EFFORTS.md) for the sibling effort system and
[`PROVIDERS.md`](PROVIDERS.md) for the provider list.

> **Each provider exposes its OWN native modes**, verbatim. Copilot shows `ask`/`autopilot`,
> Codex shows approval *tiers*, OpenCode shows `build`/`plan` — not one Claude-style list for
> everyone. A provider's stored `permission_mode` is one of *its* ids; bridges also still
> accept the legacy Fleet-canonical ids for backward compatibility.

---

## Permission families

A provider's permission surface is one of three shapes:

| Family | Shape | Used by |
|---|---|---|
| **Modes** | a single mode enum, optionally with an independent **sandbox** toggle | Claude, Cursor, Copilot, OpenCode, Kimi, Grok Build, Hermes, Antigravity, the HTTP providers |
| **ApprovalSandbox** | two orthogonal axes — *approval policy* × *sandbox tier* (a true cross-product) | Codex only |
| **None** | no tool-authorization concept | Perplexity |

Two overlays sit on top of the family:

- **Sandbox axis** — an OS-sandbox control independent of the mode. The
  Antigravity SDK carries an `off`/`on` toggle; Codex's sandbox is one of its two axes (below).
- **Tool matrix** — a per-tool allow/ask/deny override for the agents that support one
  (OpenCode, Cursor, Copilot, Kimi). Edited via the composer's **Tools** button → persisted to
  `session.tool_overrides`.

---

## Per-provider permission modes

### CLI agents

| Agent (`id`) | Family | Modes (`id` → label) | Sandbox axis |
|---|---|---|---|
| Claude Code (`claude-code`) | Modes | `default` → Ask permissions · `acceptEdits` → Accept edits · `plan` → Plan mode · `bypassPermissions` → Bypass permissions | — |
| Codex CLI (`codex-cli`) | ApprovalSandbox | **approval:** `untrusted` · `on-request` · `never` | **sandbox:** `read-only` · `workspace-write` · `danger-full-access` |
| GitHub Copilot CLI (`github-copilot`) | Modes | `ask` → Ask permissions · `plan` → Plan mode · `autopilot` → Autopilot | — |
| OpenCode (`opencode`) | Modes | `build` → Build · `plan` → Plan | — |
| Cursor CLI (`cursor-cli`) | Modes | `agent` → Agent · `plan` → Plan · `ask` → Ask (read-only) | — |
| Kimi Code CLI (`kimi-code`) | Modes | `ask` → Ask permissions · `plan` → Plan mode · `yolo` → YOLO (bypass) | — |
| Grok Build (`grok-build`) | Modes | `default` → Ask permissions · `acceptEdits` → Accept edits · `plan` → Plan mode · `bypassPermissions` → Bypass permissions | — |
| Hermes Agent (`hermes-agent`) | Modes | `default` → Ask permissions · `acceptEdits` → Accept edits · `bypassPermissions` → Bypass permissions | — |
| Antigravity CLI (`antigravity-cli`) | Modes | `request-review` → Request review · `acceptEdits` → Accept edits · `plan` → Plan mode · `always-proceed` → Always proceed (YOLO). Over ACP, Request review asks through the permission dialog; a session saved as `proceed-in-sandbox` asks the same way. | — |
| Antigravity SDK (`antigravity-sdk`) | Modes + sandbox | `request-review` → Request review · `proceed-in-sandbox` → Proceed in sandbox · `always-proceed` → Always proceed (YOLO) | `off` / `on` |
| Kilo CLI, Cline, Qwen Code, Goose, Kiro CLI, oh-my-pi, OpenClaw (`kilo-cli`, `cline-cli`, `qwen-code`, `goose`, `kiro-cli`, `oh-my-pi`, `openclaw`) | Modes | `default` → Ask permissions · `acceptEdits` → Accept edits · `plan` → Plan mode · `bypassPermissions` → Bypass permissions. On the generic ACP bridge, `plan` takes the agent's planning mode, or asks and refuses every write for an agent without one. | — |

> **Claude Code** gets its mode on the command line in every mode: `default` (and any mode the
> bridge doesn't map) passes `--permission-mode default`, and `dontAsk` passes
> `--permission-mode dontAsk` (Claude's own: deny what its permission rules don't allow). So a
> `defaultMode` in the user's or the project's Claude settings no longer changes a `default`
> session's mode, as it did while no flag was passed. Claude's allow rules still apply.

### Cloud HTTP APIs

| Provider(s) (`id`) | Family | Modes |
|---|---|---|
| Perplexity (`perplexity`) | **None** | — (no tool-authorization concept — picker hidden) |
| OpenAI, Anthropic, DeepSeek, Grok, NVIDIA NIM, Kimi API, Gemini API, OpenRouter, Cloudflare Workers AI | Modes (Fleet agentic-runner tiers) | `default` → Ask permissions · `acceptEdits` → Accept edits · `bypassPermissions` → Bypass permissions |
| Ollama (`ollama`), Ollama Cloud (`ollama-cloud`) | Modes (the same three tiers, from the lookup's default branch) | no effect: these turns run as single-shot chat, without tools |

> The tiers apply to chat turns. In a chat turn, HTTP providers run through Fleetify's own
> agentic runner, which maps the three tiers to its autonomy levels: `default` → reads auto /
> writes & shell ask · `acceptEdits` → reads+writes auto / shell ask · `bypassPermissions` →
> everything auto. Any other stored value runs as `default`. Ollama and Ollama Cloud skip the
> runner (`routers/chat.rs`): their turns go out single-shot, with no tools to authorize. A task
> dispatched to an HTTP-provider session goes out single-shot too, through the same bridge as
> Ollama's turns, so the tiers don't apply to it either.

---

## Per-tool matrix

Only these agents expose a per-tool override surface. The tool names are each agent's **real
vocabulary** (they differ per agent); a decision overrides the mode for that tool.

| Agent (`id`) | Tools | Decisions | Glob patterns |
|---|---|---|---|
| OpenCode (`opencode`) | `read` · `edit` · `bash` · `glob` · `grep` · `webfetch` · `websearch` | allow / **ask** / deny | yes |
| Cursor CLI (`cursor-cli`) | `Read` · `Write` · `Shell` · `WebFetch` · `Mcp` | allow / deny | yes |
| GitHub Copilot CLI (`github-copilot`) | `shell` · `write` · `read` | allow / deny¹ | yes |
| Kimi Code CLI (`kimi-code`) | `mcp_tool` | allow / deny | yes |
| *(all others)* | — | — | — |

¹ Copilot has no hard `--deny-tool`; a `deny` override simply withholds the `--allow-tool`
flag (the tool then follows Copilot's default ask/deny). `allow`/`deny` for OpenCode/Cursor/Kimi
short-circuit the ACP permission prompt at runtime (`bridges::acp_override_decision`). Each matrix
tool stands for an ACP tool kind (`bash`/`Shell` → `execute`, `edit`/`Write` → `edit`, `read` →
`read`, `glob`/`grep` → `search`, `webfetch`/`websearch` → `fetch`). An `allow` applies through
the request's kind only, never through the title or name the agent chose, so an MCP allow (no
kind) allows nothing. A `deny` applies through the kind or a title or name equal to the tool, and
wins over an allow.

---

## When a change applies

`config_timing(provider_id)` decides whether changing a permission re-spawns the agent or
applies mid-session:

| Permission applies | Effort applies | Providers |
|---|---|---|
| **Live** (ACP `set_config_option`) | **Live** | OpenCode, Cursor, Grok Build, Hermes |
| **Spawn** (next message) | **Live** | GitHub Copilot |
| **Spawn** | **Spawn** | everyone else (Claude, Codex, Kimi, Antigravity, all HTTP) |

---

## Naming a mode at spawn

The Staff Agent's spawn directive and the `spawn_agent` tool name the new agent's permission in
a `perm` / `permission_mode` hint. `services::spawn::resolve_permission` maps it to a mode the
provider offers:

1. the provider's own mode id or label, case-insensitive (`always-proceed`, "Always proceed (YOLO)");
2. else a tier in plain words, which takes the first of these ids the provider has:

| Tier (words in the hint) | Mode ids, in order |
|---|---|
| full auto (`bypass`, `yolo`, `always`, `autopilot`, `don't ask`, `auto`, …) | `bypassPermissions` · `always-proceed` · `yolo` · `autopilot` · `agent` (Cursor) · `build` (OpenCode) · `never` (Codex) |
| accept edits (`accept`, `edit`) | `acceptEdits` · `proceed-in-sandbox` · `on-request` (Codex) |
| plan (`plan`, `read-only`) | `plan` |
| ask (`ask`, `default`, `review`, `confirm`) | `default` · `request-review` · `ask` · `untrusted` (Codex) |

A hint that names no tier, or a tier the provider has no mode for, starts the agent in the
provider's default. Codex takes its approval value, the one its settings show; no approval value
alone is read-only, so Codex has no plan tier. Cursor's `ask` is read-only, below asking, so an
ask hint never lands on its auto-approving `agent`. The Staff Agent's prompt lists every
provider's modes, generated from `permission_capability`, so the ids it gives exist. The mode a
hint resolves to is then clamped like any other (below).

## Spawn and dispatch clamp

An agent can start another agent (`spawn_agent`, the Staff Agent's spawn directive) or hand one
a task (`dispatch_to_agent`, the Staff Agent's dispatch directive). Neither may produce an agent
that runs with more permissions than the one that asked. Each mode has a **rank**, set per
provider in `capabilities.rs` (`PermMode::rank`, `permission_rank`), by what that provider's
bridge does with it:

| Rank | Meaning | Examples |
|---|---|---|
| read-only | reads, no edits or commands | Claude/Grok/Cursor `plan`, Codex `plan` (`never` + `read-only`) as the agent asking, Perplexity |
| ask | asks before edits and commands | `default`, Cursor/Copilot/Kimi `ask`, Codex `untrusted`, Copilot/Kimi/Hermes/HTTP `plan` (run as ask), OpenCode `plan`, Antigravity `request-review`, Cursor/Kimi/Grok `acceptEdits` (their bridges ask for every tool) |
| accept edits | edits without asking, or a middle tier | `acceptEdits` elsewhere, Codex `on-request`, Antigravity `proceed-in-sandbox` as a target (as the agent asking it ranks ask: neither bridge acts on it) |
| auto | runs tools without asking | `bypassPermissions`, Kimi `yolo`, Copilot `autopilot`, Antigravity `always-proceed`, Cursor/Grok `agent`, OpenCode `build`, Codex `never` (and Codex `plan` as a target) |

- A mode a provider doesn't list ranks **auto** for the agent being started or handed work, and
  **read-only** for the agent asking. The bypass ids each bridge still honours
  (`bypassPermissions`, `dontAsk`, …) are listed per provider, so they keep their rank.
- A tool that isn't a provider (the `auto` routing sentinel) runs each turn on one of the tools
  routing can pick (`AUTO_ROUTE_TOOLS`): as a target it takes the highest rank the mode has there,
  as a caller the lowest.
- Codex ranks its approval policy in the sandbox the session actually gets, so `plan` with a
  `danger-full-access` sandbox override ranks auto. As a target, approval `never` ranks auto in any
  sandbox: MCP tools run outside Codex's sandbox, every non-staff Codex session mounts
  `fleet_browser` and the user's MCP servers, and under `never` Codex calls them without asking.
- The caller ranks by what the user granted it. The target ranks by what it will do: in a
  container (any `docker` exec mode, with or without a container recorded yet) Claude and
  Antigravity skip their prompts and Codex runs without its own sandbox, so those count, and so
  does a per-tool override that allows a tool (an allowed shell, MCP or unrecognised tool ranks
  auto, an allowed edit or write ranks accept edits). A spawned agent ranks where its project
  runs: a project that is a `docker://` marker makes a container session, ranked as one.
- A refused spawn or dispatch comes back to the agent as an error; nothing starts. A Fleet Hub
  batch the user approves with "Dispatch all" isn't clamped. In auto mode the hub fires the
  planner's plan unseen, and the plan is built from titles and folders agents chose, so that batch
  runs as the Staff Agent's and is clamped against it; a refused item fails in the hub. An agent's
  dispatch that waits for a slot is clamped again when it is admitted, with both sessions as they
  are then.
- A user's message is never read for directives: it carries agent-chosen text, such as the session
  titles in Fleet's status block. Text an agent controls goes into the Staff Agent's prompts with
  its double brackets turned into lookalikes (`⟦ ⟧`), so no directive rides in it for the Staff
  Agent to repeat: titles and folders in the status block and in the staff roster, recent
  activity, and another agent's messages read with `READ_AGENT`. A title a user or an agent sets
  can't contain `[[` or `]]`: creation, rename and every spawn path refuse one, and the spawn paths
  reserve "Staff Agent", whose session's output is read for directives. Titles Fleetify makes
  itself (a terminal session's, a fork's, an agent's intro name, a folder name) are neutralised
  instead. Neutralising is best effort: an agent can still talk the Staff Agent into writing a
  directive of its own. The boundary is the clamp, which holds every spawn and dispatch the Staff
  Agent asks for to the Staff Agent's own rank, or to full access when the user picked that for
  Fleet's agents (below).
- **Fleet's agent mode** (`fleet_agent_mode`, picked under "Agents Fleet starts" in the Fleet mode
  menu, kept in `fleet-settings.json` beside FLEET.md). *Ask first*, the default, keeps the clamp as
  above, and an agent the Staff Agent spawns without naming a mode starts in its provider's ask
  tier. *Full access* starts such an agent in its provider's full-auto tier, and ranks the Staff
  Agent **auto** as the agent asking, so it may start and hand work to agents that run with full
  access. The user granted it, as they grant any session its mode. The Staff Agent's own tools keep
  its session's mode either way, and an agent the user started keeps the mode the user gave it.
- A Staff Agent spawn that needs a folder goes to the user's folder picker only after the clamp.
  The card shows the permission mode and names the staff session as its requester, so the spawn
  route clamps it again (the container check included) when the user creates it. A refused card
  offers "Create anyway in <mode>" and shows everything that approves: provider, model, template,
  mode, folder and the whole first task. The user's click is the approval, and only a request
  carrying that override skips the clamp. The spawn's first turn is then the staff agent's,
  clamped again when admitted, unless the user overrode the clamp.
- The spawn route's re-check covers the flow an agent asked for (a card that names its
  requester). A request without `requested_by` isn't clamped either: the route serves the user's
  own client, and the clamp isn't a boundary against it.

---

## Approval prompts and "Always allow"

When an agent asks before running a tool, the card shows what it would run: the command, the
path, or the tool's raw input, in full, with a control to expand long text and to show the
whole input (`bridges/permission.rs`, `subject`). Codex names its approval methods as the tool,
and ACP agents their own title, so the card reads the request in the shape of the bridge that
sent it (never guessed from the input): Codex's `command` and folder or patched paths, an ACP
tool call's `rawInput` or locations.

One "Always allow" covers the tool plus the exact command or path the card showed, for the rest
of the session: a Codex command with the same params (the command, its folder, any network access
or extra permissions: everything but ids and fields that only describe it, so an unknown field asks
again), a Codex permissions grant in the same folder, a Codex patch with the same paths, change
types and renames,
an ACP call with the same `rawInput` (less descriptions and timeouts when the call is a command:
for an MCP tool a description is often the content), or, for a call on paths (read, edit, delete,
move, search) with no `rawInput`, the same locations. It never covers a tool or a protocol method on its own. The session runtime keeps the key
with the open prompt (its `auto_key`), and the prompt's frame carries it as `always_key`. An "Always
allow" reply echoes that key with the prompt's ID and digest, and the runtime records it only when it
is the prompt's own key, so a reply can't widen what it covers.

A call can be always-allowed (`can_always_allow`) only when its bridge's parser built such a
precise key. A name that is only an ACP kind or a Codex approval method neither allows nor rules it
out: a Codex command approval, or an ACP call without a title but with a `rawInput`, is
always-allowed for exactly that command and folder or that `rawInput`. A prompt with no precise key
offers no "Always allow": a request in a shape its bridge doesn't document, an ACP call with an
empty `rawInput` and no locations or with only a title, a Codex file change (no paths), a grant over
a whole root, or a question. The browser's `eval`, which runs any script in whatever page the
browser is on, is never always-allowed, whatever key it would have, however the agent reports it:
by name, by an ACP call's title or name, by a raw input (or its `arguments`) with a `script` beside a
label that mentions `eval` or `fleet_browser`, or by a `server` and `tool` in Codex's params or
`item` or in an ACP call's raw input.

---

## Storage & dispatch (brief)

- The chosen mode persists to `session.permission_mode`; the sandbox tier to
  `session.sandbox`; the per-tool matrix to `session.tool_overrides` (a JSON string).
- At dispatch each bridge maps `permission_mode` to its CLI flag / ACP session-mode / approval
  policy, accepting **both** the provider-native id and the legacy Fleet-canonical id.
- "Auto mode" is intentionally **not** a permission mode — it is the routing sentinel
  (`tool == "auto"`), unrelated to tool authorization.

---

*Keep this file in sync with `permission_capability`, the mode ranks (`permission_rank`),
`tool_matrix`, and `config_timing` in
`crates/fleetify-backend/src/providers/capabilities.rs`.*
