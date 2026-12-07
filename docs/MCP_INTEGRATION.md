# MCP Integration

Where Fleetify keeps MCP (Model Context Protocol) servers, and how it materializes
them into each provider/agent's native config at spawn time.

> Related: [`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md),
> [`AGENT_BRIDGES.md`](AGENT_BRIDGES.md).

---

## 1. Two sources of MCP servers

Every agent spawn sees a **merged** set of MCP servers built from two sources:

1. **The user registry** — MCP servers the user added, persisted in
   `~/.fleetify/mcp_servers.json` (`services/mcp/registry.rs`). Managed from the
   Settings → MCP page via `/api/mcp/*` (`routers/mcp.rs`). Schema:

   ```json
   { "mcpServers": { "<name>": { "type": "stdio|http|sse", "command|url": …, "args": …, "headers|env": … } } }
   ```

2. **The fleet built-in MCPs** — stdio sidecar binaries Fleetify ships, spliced
   in **per spawn** (not stored in the user registry). They are gated by session
   type / agent template (see §3).

The user registry holds **only** user entries; a one-shot migration
(`purge_legacy_builtin_seeds`) strips any `"builtin": true` rows older builds
auto-seeded there.

---

## 2. The built-in MCP sidecars

Four stdio JSON-RPC 2.0 MCP servers, each a workspace crate emitting a
`fleet-*-mcp` binary:

| Crate | Binary | Tools | Purpose |
|---|---|---|---|
| `crates/memory-mcp` | `fleet-memory-mcp` | `remember(title, content, kind?)`, `recall(query?, limit?)` | Project-scoped long-term memory that survives across sessions. Reads and writes its session's memory through `GET`/`POST /api/internal/memory`, with the internal secret and its session id (the window's `/api/sessions/{id}/memory` needs the per-run API token, which a sidecar never holds). |
| `crates/dispatch-mcp` | `fleet-dispatch-mcp` | `dispatch_to_agent(agent, task)`, `spawn_agent(project_path, …)`, `list_agents(agent?)`, `send_message(agent, message)` | Agent-to-agent work and messages without returning to the user. `dispatch_to_agent` hands over a task whose report comes back (rate-limited 5 / 60 s / session; self-dispatch refused; POSTs `/api/internal/dispatch`). `list_agents` names the user's other agents (`GET /api/internal/agents`), those of the caller's project first with what they were asked last and the files they edited; with `agent`, it gives that one's recent activity and, for an agent in its own worktree, what its branch changed (`services/project_peers.rs`). Before each turn, an agent also gets a short note on the other agents of its project when it changed since the last one (the same service). `send_message` sends one a note that it reads in a turn of its own and answers, if it needs to, with `send_message` (`POST /api/internal/message`; 6 / 60 s / session, at most 6 in a row between agents until the user writes; `services/agent_messages.rs`). Both clamp like a dispatch: no task or message to an agent that runs with more permissions. |
| `crates/reveng-mcp` | `fleet-reveng-mcp` | `fetch_url`, `discover_assets`, `find_endpoints`, `save_asset` | Reverse-engineering toolkit (scrape + asset/endpoint discovery). Fetches reach public addresses only (see below); writes under `<project>/.fleetify/reveng-assets/`. |
| `crates/browser-mcp` | `fleet-browser-mcp` | `navigate`, `read_page`, `click`, `fill`, `inspect`, `back`, `forward`, `reload`, `screenshot`, `eval` | Browser automation. Owns no browser: it forwards each call to the backend's shared browser service (`POST /api/internal/browser/action`), so the agent and the user's Browser panel drive the same page. Headless Chromium starts on the first call. |
| _(in-process, no binary)_ | HTTP `/api/internal/mcp/permission/{sid}` | `permission_prompt(tool_name, input)` | Claude-CLI permission gate (`--permission-prompt-tool`), served **in-process over HTTP** by the backend — not a sidecar binary. Claude connects with the session id in the URL + an `Authorization: Bearer <internal-secret>`. Wired only by the Claude bridge. |

**Sidecars connect upward to the backend.** They receive their wiring via env
vars in their MCP config (`builtin_mcp_config`, §3):

- `FLEETIFY_SESSION_ID` — scopes memory / rate-limits dispatch.
- `FLEETIFY_BACKEND_URL` — the loopback port the backend bound (`http://127.0.0.1:<port>`); an inherited `FLEETIFY_BACKEND_URL` is never used. A sidecar without it assumes `http://127.0.0.1:8765`.
- `FLEETIFY_INTERNAL_SECRET` — loopback shared secret, sent as `X-Fleet-Internal` (memory, dispatch, browser). The permission MCP gets the same secret as `Authorization: Bearer` in its HTTP config.

The backend keeps the secret and its URL in memory
(`services/internal_auth.rs`) and never puts them in its own process
environment, so the agent CLIs, terminals and shells it starts don't inherit
them; `fleetify_core::process::command` also removes `FLEETIFY_INTERNAL_SECRET`
from what every child inherits. Only the sidecars get it, by name, in their
own MCP config entry: each agent CLI starts them with it. The Antigravity SDK
script gets the three values in its stdin request (`fleet_env`), not in its
environment, and adds them only to the stdio servers the bridge marked as
Fleetify's own sidecars.

Exposed to the model as `mcp__<server>__<tool>`, e.g.
`mcp__fleet_memory__remember`, `mcp__fleet_dispatch__dispatch_to_agent`.

**`fleet-reveng-mcp`'s fetches** (`fetch_url`, `discover_assets`) go to http
and https URLs on public addresses only. A name must resolve to public
addresses alone; the check runs in the sidecar's own DNS resolver, for the
addresses it then dials, and again on every redirect. No proxy is used.
`FLEETIFY_REVENG_ALLOW_LOCAL=1` in the sidecar's environment also allows
loopback and private addresses, for a site on your machine or network.
Link-local addresses (`169.254.0.0/16`, `fe80::/10`) and the cloud metadata
addresses outside that range (`fd00:ec2::254`, `100.100.100.200`,
`192.0.0.192`) are refused either way. A refused fetch tells the model only that
the address isn't public; the setting is for you to choose, not for the model
to ask about. The address rules live in
`fleetify_core::net`, shared with the plugin icon fetcher.

**Known issues:**

- `fleet-reveng-mcp`'s `save_asset` writes under `$FLEETIFY_PROJECT_PATH`, which
  nothing sets, so it fails; the other reveng tools work.

---

## 3. `mcp_dispatch.rs` — the materializer

`crates/fleetify-backend/src/services/mcp/spawn_config.rs` is the **single source of
truth for "what MCPs does this spawn see, and in what shape."**

### Build the canonical map

```rust
build_merged_map(session_id, is_staff, agent_template) -> BTreeMap<String, Value>
```

1. Pulls every user-registry entry.
2. Appends the gated built-ins from `builtin_names_for`:
   - `fleet_memory` — **always**.
   - `fleet_dispatch` — **not for a Fleet session** (the official app's Fleet hands out work its own way).
   - `fleet_browser` — **not for a Fleet session**. Free until used: Chromium starts on
     the first browse call.
   - `fleet_reveng` — only when the session's agent template asks for it in its
     `extra_mcp_servers`, as the built-in `reverse_engineering` template does.
   - `fleet_permission` — *not* here; the Claude bridge mounts it separately, as an in-process HTTP MCP (no sidecar).
3. `builtin_mcp_config` resolves each built-in: the stdio sidecars
   (memory/dispatch/browser/reveng) → `{ type: "stdio", command, args, env, builtin: true }`,
   or nothing when the sidecar doesn't resolve to a file (its bare name
   would be looked up on PATH);
   `fleet_permission` → `{ type: "http", url, headers, builtin: true }` pointing at
   the backend's own in-process MCP endpoint.
4. `splice_oauth` injects stored OAuth Bearer tokens into http/sse `headers`
   (from `services/mcp/secrets.rs`), and the `FLEETIFY_*` env trio into a
   registry stdio entry only when it runs one of Fleetify's own sidecars: a
   built-in name (`fleet_memory`, `fleet_dispatch`, `fleet_reveng`,
   `fleet_browser`) on the absolute path that sidecar resolves to, and then
   always the live values, over any the entry set itself. Any other
   `fleet_*` entry gets none of it.

Per-server isolation: a single malformed user entry can't drop the whole map.

### Emit into each agent's native format

The merged map is **transport-agnostic**; each bridge serializes it through a
format-specific emitter:

| Emitter | Output shape | Consumed by |
|---|---|---|
| `to_acp_servers(map)` | ACP `mcpServers` **array**; `headers`/`env` dicts → `[{name,value}]`; strips the internal `builtin` marker | GitHub Copilot, OpenCode, Cursor, Hermes, **Kimi**, Grok Build (all ACP bridges; Grok Build filters it, §4) |
| `to_codex_config(map)` | `thread/start` config overrides: dotted `mcp_servers.<n>.<key>` keys (the ones `-c` takes) with JSON values | Codex (`codex app-server`) |
| `to_antigravity_cli_json(map)` | `{ "mcpServers": { … } }`; `url` → `serverUrl` for remote | Antigravity CLI (`agy`), written to a config file |
| `to_sdk_mcp_servers(map)` | transport-tagged list; **omits `env` for stdio**; marks Fleetify's own sidecars `"fleet": true`, and the script gives the `FLEETIFY_*` env from the request's `fleet_env` to those only | Antigravity SDK (Python) |
| (Claude builds JSON directly) | `{ "mcpServers": { <name>: <config> } }` | Claude CLI (`--mcp-config`) |

> **ACP `env` quirk:** ACP requires every stdio entry to carry an `env` field.
> `ensure_stdio_env` (in each ACP bridge) backfills `env: []` on stdio entries
> that lack one — OpenCode/Hermes reject a missing `env` with `-32602 Invalid
> params`.

---

## 4. How each bridge mounts MCP

| Bridge | Mechanism |
|---|---|
| **Claude** (`bridges/claude.rs`) | `build_merged_map` → JSON → `claude -p --mcp-config <path>`. Adds `fleet_permission` (in-process HTTP MCP served by the backend) + `--permission-prompt-tool` whenever a permission handler is set (every session but a Fleet session). |
| **ACP** — GitHub Copilot / OpenCode / Cursor / Hermes / **Kimi** | `build_merged_map` → `to_acp_servers` → `ensure_stdio_env` → sent in the ACP `session/new` request's `mcpServers`. |
| **Codex** (`bridges/codex.rs`) | `build_merged_map` → `to_codex_config` → the `config` of the app-server's `thread/start` request, over its stdin. Never `-c` flags: the map carries the internal secret, OAuth bearers and the env and args of user servers, and a command line is readable by every local user. |
| **Antigravity CLI** (`bridges/antigravity.rs`) | `build_merged_map` → `to_antigravity_cli_json` → writes `~/.gemini/config/mcp_config.json` private (0600) and in one step; cleans up its own keys after the turn (preserves user entries). Each change is first recorded in `~/.fleetify/agy-mcp-pending.json` (0600), and the backend undoes any left there at startup, so a crash mid-turn doesn't leave the secret and MCP tokens in agy's config. |
| **Antigravity SDK** (`bridges/antigravity_sdk.rs`) | `build_merged_map` → `to_sdk_mcp_servers` → Python SDK `mcp_servers` list, with the fleet env in the request's `fleet_env` for the servers marked `fleet`. Before importing the SDK, the script wraps `mcp.client.stdio.stdio_client` and `_create_platform_compatible_process` to add it to those only, and it replaces the fleet values with `[redacted]` in every event it emits (the secret anywhere, all three in error text). |
| **Grok Build** (`bridges/grok_cli.rs`) | `build_merged_map` → `to_acp_servers` → `grok_acceptable_mcp` → sent in the ACP `session/new` `mcpServers`. **http/sse only** — Grok's ACP rejects stdio entries (`-32602`), so `grok_acceptable_mcp` drops any server carrying a `command`; `ensure_stdio_env` is intentionally NOT called (Grok also rejects stdio `env`). |
| **HTTP-only** — OpenAI/DeepSeek/**Grok (REST API)**/… , Perplexity, Kimi-API, Ollama | No MCP path (REST chat only). The `grok-build` *CLI agent* is separate — see the Grok Build row above. |

Hermes specifically mounts the merged map over ACP and relies on
`ensure_stdio_env` for the `fleet_*` stdio entries — see
[`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md) and `bridges/hermes.rs`.

**Kimi (Moonshot) Code CLI** (`bridges/kimi.rs`) mounts MCP the same ACP way —
the merged map rides in the `session/new` `mcpServers` array. Two Kimi-specific
notes: the bridge spawns plain **`kimi acp`** with *no* model/approval flags (the
ACP `acp` subcommand exposes none — model comes from Kimi's own config, tool
permissions route through ACP `session/request_permission`), and Kimi
authenticates **out-of-band** — run `kimi` once and send `/login` before a
session works; the bridge only calls ACP `authenticate` when `initialize`
advertises an `authMethods` entry, otherwise it goes straight to `session/new`,
and a "not logged in" error surfaces verbatim. **Do not confuse it with
"Kimi-API"** in the HTTP-only row above — that is Moonshot's OpenAI-compatible
REST endpoint (`bridges/openai_compat.rs`), a different provider with no MCP path.

---

## 5. Resolving the sidecar binaries

`mcp_registry::resolve_builtin_sidecar(basename)` resolves a `fleet-*-mcp` binary
at runtime, in order:

1. **Beside the running executable** — `current_exe()`'s dir (the Tauri bundle
   layout, where `fleetify-app(.exe)` and the `fleet-*-mcp(.exe)` ship together).
2. Debug builds only: **`which::which(basename)`** — PATH (honors `PATHEXT` on
   Windows).
3. Debug builds only: **bare basename** — the resolver's last answer, which
   `builtin_sidecar_config` refuses because it isn't an absolute path.

A release build looks beside its executable and nowhere else. In any build, a
sidecar that isn't found is left out of the session's MCP servers rather than
started by bare name, which the agent CLI would look up on its own PATH.

Because each worktree builds its own `target/`, every dev instance resolves its
own copy of the sidecars — no cross-instance conflict. The release sidecar set is
asserted by `npm run check:sidecars` (the drift guard CI runs), which compares
`SIDECARS` in `scripts/build-sidecars.mjs` against `bundle.externalBin` in
`src-tauri/tauri.conf.json`.

---

## 6. Secrets for remote (OAuth) MCP servers

`services/mcp/secrets.rs` holds per-server OAuth tokens
(`access_token`/`refresh_token`/`expires_at`/`binding`/`extra`). `build_merged_map`
calls `mcp_secrets::get(name)` and `splice_oauth` injects `Authorization: Bearer <token>`
into that server's `headers`. The OAuth (PKCE) flow + signout live behind
`/api/mcp/servers/{name}/auth/*`.

A token is **bound** to where it was issued: `binding.server_origin` (the
server URL's origin) and `binding.token_url`. It is sent only to a server whose
URL has that origin, and refreshed only at that token endpoint; otherwise the
server shows as needing sign-in. Tokens stored before bindings existed are bound
once at startup to the server their name points at then; one whose server is
gone, or whose name a plugin owns, stays unbound and is never sent. Deleting a
server deletes its token.

Discovery (`mcp_oauth_discovery.rs`) checks that the protected-resource
metadata's `resource` names the server (RFC 9728 §3.3) and that the
authorization-server metadata's `issuer` is that server (RFC 8414 §3.3). Every
URL it uses must be https; plain http is allowed only to this computer, and only
for a server the user added rather than a plugin. Its client, and the token
client, follow no redirect. A plugin's server always signs in through discovery,
never through an `oauth` block.

Server names must match `[A-Za-z0-9_-]{1,64}`: Codex's config splices them into
dotted keys. The registry refuses other names for new entries (an existing
entry can still be updated), and a plugin's are refused at install. A user's
entry stored under another name by an older build stays in the JSON configs
(Claude, ACP, the SDK, agy), where the name is a plain key, but is left out of
Codex's; the MCP list shows a warning to remove it and add it again under a
valid name. A plugin's entry with such a name is left out everywhere.

---

## 7. HTTP surface (`routers/mcp.rs`)

```
GET    /api/mcp/servers              list user registry
POST   /api/mcp/servers              add
PUT    /api/mcp/servers/{name}       update
DELETE /api/mcp/servers/{name}       remove
POST   /api/mcp/servers/{name}/probe probe one
POST   /api/mcp/probe-all            probe all
GET    /api/mcp/config-path          path to ~/.fleetify/mcp_servers.json
POST   /api/mcp/open-config          open it in the editor
POST   /api/mcp/servers/{name}/auth/start    OAuth start (PKCE)
GET    /api/mcp/auth/callback                OAuth callback
POST   /api/mcp/servers/{name}/auth/signout  clear stored secret
```

---

## Key files

| Concern | File |
|---|---|
| Materializer + format emitters | `crates/fleetify-backend/src/services/mcp/spawn_config.rs` |
| User registry (`~/.fleetify/mcp_servers.json`) | `crates/fleetify-backend/src/services/mcp/registry.rs` |
| OAuth token store | `crates/fleetify-backend/src/services/mcp/secrets.rs` |
| HTTP endpoints | `crates/fleetify-backend/src/routers/mcp.rs` |
| Built-in sidecars | `crates/{memory,dispatch,reveng,browser}-mcp/` |
| Per-bridge mounting | `crates/fleetify-backend/src/bridges/{claude,codex,antigravity,antigravity_sdk,opencode,cursor,hermes,github_copilot,kimi,grok_cli}.rs` |
| Sidecar drift guard | `npm run check:sidecars` (`scripts/build-sidecars.mjs --check`) |
