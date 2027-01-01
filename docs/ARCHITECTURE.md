# Fleetify Architecture

A map of how Fleetify fits together, and an index into the deeper docs.

Fleetify is a **single process** with a native window: GPUI on Windows and Linux
(`apps/gpui`), SwiftUI on macOS (`apps/macos`). Both stand on the same Rust crates: an
embedded `axum` backend on `127.0.0.1:8765` serves the REST API and the WebSocket chat,
and view models turn them into what the window shows. It's a multi-agent "cockpit" — run
many AI coding agents (Claude Code, Codex, OpenCode, Hermes, …) side by side, each in its
own session, plus cloud HTTP model providers (OpenAI, OpenRouter, …).

---

## Process & crates

```
┌────────────────────────────── one process ───────────────────────────────┐
│  the window: apps/gpui, or apps/macos through fleetify-ffi                │
│        ▲ snapshots and changes     │ commands                             │
│        │                           ▼                                      │
│  fleetify-viewmodel ── fleetify-client ──HTTP + WebSocket──┐              │
│                                                            ▼              │
│  fleetify-host (Host) ─ starts ─▶ fleetify_backend::serve(127.0.0.1:8765) │
│   └─ fleetify-desktop:             ├─ REST API (/api/...)                 │
│      sign-in, keychain,            └─ WebSocket chat (/ws/...)            │
│      settings, git, terminals                                             │
│                                                                           │
│  Spawns, on demand: CLI agents (claude/hermes/…), the fleet-*-mcp sidecars│
└───────────────────────────────────────────────────────────────────────────┘
```

| Crate | Kind | Purpose |
|---|---|---|
| `crates/fleetify-core` | library | shared helpers: `~/.fleetify` paths, the constructors every child process starts from, the loopback and TLS client builders, Fleetify's own git calls |
| `crates/fleetify-backend` | library | the embedded `axum` server — routers, bridges, services |
| `crates/fleetify-session-runtime` | library | the session runtime: one actor per session, the event log, commands; no I/O beyond its SQLite log |
| `crates/fleetify-agents` | library | the Claude Code and Codex drivers' protocol code, `BridgeEvent`, and the launch/transport and prompt seams their hosts implement; no HTTP server, no app state |
| `crates/fleetify-desktop` | library | the desktop services that need no UI framework: settings, keychain, sign-in, account devices, feedback, git and GitHub, terminals, voice, the log, providers and routers, updates |
| `crates/fleetify-host` | library | starts the core in one process: the backend with its keys and routers, and what runs for the signed-in account. An app boots its `Host` |
| `crates/fleetify-client` | library | a typed client of the backend's REST and WebSocket protocol, over a `Transport` |
| `crates/fleetify-content` | library | markdown and the chat's text rules, as a tree the apps draw; code in its colours, math, terminals |
| `crates/fleetify-viewmodel` | library | what the apps show and how it changes: the session list, the chats, the Fleet map, the settings; no UI framework, no I/O of its own |
| `crates/fleetify-tokens` | library + generator | the design's colours, type, sizes and motion, from `tokens/*.json`; its binary writes them as Rust and as Swift ([native/adr/0009](native/adr/0009-design-and-motion-tokens.md)) |
| `crates/fleetify-ffi` | library | the core as Swift sees it, through UniFFI: start and end it, follow a view model ([native/adr/0005](native/adr/0005-swift-bridge.md)) |
| `crates/fleetify-bindgen` | bin | writes the Swift side of `fleetify-ffi`, while the macOS app is built |
| `apps/macos` (`core/` is the crate `fleetify-macos`) | app | the macOS app, in SwiftUI; `core/` is the library it links ([native/README.md](native/README.md#the-macos-app)) |
| `apps/gpui` (`fleetify-gpui`) | app + library | the Windows and Linux app, on GPUI ([native/README.md](native/README.md#the-gpui-app)) |
| `crates/memory-mcp` | bin `fleet-memory-mcp` | stdio MCP: `remember` + `recall` |
| `crates/dispatch-mcp` | bin `fleet-dispatch-mcp` | stdio MCP: `dispatch_to_agent` + `spawn_agent` + `list_agents` + `send_message` |
| `crates/reveng-mcp` | bin `fleet-reveng-mcp` | stdio MCP: `fetch_url` + `discover_assets` + … |
| `crates/browser-mcp` | bin `fleet-browser-mcp` | stdio MCP: `navigate` + `read_page` + `click` + … on the backend's shared headless browser (Chromium starts on first use) |
| `crates/mcp-stdio` | library | what the four MCP sidecars share: the stdio JSON-RPC loop, and the backend's address and internal secret from their environment |
| `crates/fleet-wipe` | bin `fleet-wipe` | development helper: removes Fleetify's entries from the OS credential store (`npm run wipe` calls it on Linux); not bundled |

Every package ships the four `fleet-*-mcp` sidecars next to the app's program
(`SIDECARS` in `scripts/build-sidecars.mjs`). The permission MCP isn't one of them: the
backend serves it over HTTP, in the process.

[native/README.md](native/README.md) says how the two apps are made, and
[native/adr/](native/adr/) why they are made so.

---

## A chat turn, end to end

```
the app's client ──WS {send}──▶ connection (routers/chat_conn.rs)
   ▲                                │ command
   │                                ▼
   │                       session runtime: the session's actor runs the turn
   │                       (crates/fleetify-session-runtime)
   │                                │
   │                                ▼
   │                       chat router  ──match session.tool──▶  AnyBridge
   │                       (routers/chat.rs)                        │ send_message()
   │                                                                ▼
   │                                      transport (ACP / stdio / PTY / HTTP)
   │                                                                │
   └──WS {message_delta, tool_*, cost, …}◀── event log ◀── BridgeEvent stream
```

1. The app's client sends `{ type: "send", session_id, message, command_id, expires_at }`
   over the multiplexed WebSocket.
2. The **connection** hands it to the **session runtime** as a command. The
   session's actor runs the turn; connections only subscribe and send commands. A
   command sent again with the same ID runs once, and one past its expiry is
   refused.
3. The **chat router** selects a **bridge** from the session's `tool` (provider
   id) and calls `send_message`.
4. The **bridge** drives the provider over its transport and yields a stream of
   `BridgeEvent`s.
5. The actor appends each event to the session's **event log** and sends it, with
   its position (`seq`), to every connection that follows the session; the view
   models accumulate them into the chat message, and the window draws it.

A turn belongs to the session's actor, not to the socket, so a closed socket ends
nothing. A window that reconnects names the last position it has and gets what
came after it; a window that opens anew gets the turn in flight replayed from its
start. Stop ends the turn, and a turn cut short by a restart says so in the
session. [AGENT_BRIDGES.md](AGENT_BRIDGES.md#3-the-websocket-protocol) has the
protocol.

Providers, models, MCP servers, and routing are all layered on top of this spine.

---

## On-disk layout (`~/.fleetify/`)

`device.json`, `telemetry-outbox.sqlite`, `posthog-outbox.sqlite`,
`mcp_servers.json` (user MCP registry), `plugins/`, `marketplace-cache/`,
`library/`, `models-cache/`. The folder is `$FLEETIFY_HOME` when that is set.
The sessions database, `fleet.db`, is always in this folder, never in the
working directory. A no-auth run (`FLEETIFY_NOAUTH=1`) that doesn't set
`FLEETIFY_HOME` uses `fleet-noauth.db` here instead, which keeps the stub
user's sessions out of the signed-in user's database
([RUNNING.md](RUNNING.md#environment) has the rule). Beside it,
`fleet-runtime.db` is the session runtime's event log: the events of each
session's latest turns, kept so a window can resume
(`fleet-noauth-runtime.db` for a no-auth run on the shared home). A log file
that can't be opened is set aside as `<file>.corrupt-<unix seconds>` and a
fresh one is started. Provider
API keys are **not** here: they live in the OS keychain. MCP servers' OAuth
tokens and plugins' secret values do live here, in `mcp_secrets.json` and
`plugin_secrets.json`.
[INSTALL.md](INSTALL.md#remove-your-data) lists every place an installed
Fleetify keeps data, this folder included.

---

## Documentation map

### Architecture (how it works)
- **[PROVIDER_ARCHITECTURE.md](PROVIDER_ARCHITECTURE.md)** — the provider catalog,
  the three provider kinds, auth/key storage, the agent scan, and how a message
  is dispatched to a bridge.
- **[AGENT_BRIDGES.md](AGENT_BRIDGES.md)** — the bridge abstraction, the
  `AnyBridge`/`BridgeEvent` enums, every transport family (ACP, stream-json,
  app-server, HTTP-SSE, PTY, Python sidecar, the agentic tool loop), and the full
  WebSocket protocol.
- **[MCP_INTEGRATION.md](MCP_INTEGRATION.md)** — where MCP servers are kept (user
  registry + built-in sidecars) and how they're materialized into each agent's
  native config (`mcp::spawn_config` + the per-format emitters).
- **[MODEL_DISCOVERY.md](MODEL_DISCOVERY.md)** — how the model list is sourced
  (catalog / live CLI probe / `/models`), the dual toolbar+composer feed, and the
  unified picker (including Hermes' per-provider dropdown).
- **[REMOTE_MODEL_CATALOG.md](REMOTE_MODEL_CATALOG.md)** — the published model
  catalog the app fetches at runtime, so new models ship without an app release.
- **[ROUTING.md](ROUTING.md)** — the routers you connect and the proxy gateways; Auto is part of the official app.
- **[ANALYTICS.md](ANALYTICS.md)** — the two telemetry channels (Fleetify cloud +
  PostHog) and every event/property.

### Reference (what's wired in)
- **[PROVIDERS.md](PROVIDERS.md)** — the current 22 providers and what each is for.
- **[AGENTS.md](AGENTS.md)** — the 10 CLI agents (binary, transport, install/login).

### Integration specs
- **[OPENCODE_INTEGRATION_SPEC.md](OPENCODE_INTEGRATION_SPEC.md)** — design
  notes written when the OpenCode ACP integration was added.

### Operations
- **[RUNNING.md](RUNNING.md)** — running from source: dev loop, tests, release
  builds, configuration.
- **[INSTALL.md](INSTALL.md)** — installing a release, verifying a download, and
  uninstalling.
