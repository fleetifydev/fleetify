# Agents (CLI)

Fleetify ships **eighteen CLI agents** — local subprocesses that run against your
machine. They're discovered via `providers::list_cli_agents()` and surface in
Settings → Agents as cards driven by `/api/agents/scan`.

> See [`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md) for how agents plug
> into the system, [`AGENT_BRIDGES.md`](AGENT_BRIDGES.md) for the transport per
> agent, and [`PROVIDERS.md`](PROVIDERS.md) for the full provider list.

## The agents

| Agent | Catalog id | Binary | Transport | Install / Login |
|---|---|---|---|---|
| Claude Code | `claude-code` | `claude` | subprocess `--output-format stream-json` | `npm i -g @anthropic-ai/claude-code` · `claude login` |
| Codex CLI | `codex-cli` | `codex` | `codex app-server` (JSON-RPC/stdio) | `npm i -g @openai/codex` · `codex login` |
| Kimi Code CLI | `kimi-code` | `kimi` | ACP (`kimi acp`) | `npm i -g @moonshot-ai/kimi-code` · `kimi login` |
| OpenCode | `opencode` | `opencode` | ACP (`opencode acp`) | `npm i -g @opencode/cli` (an OpenCode 1 from npm goes first: `npm uninstall -g opencode-ai`) · `opencode auth login` |
| GitHub Copilot CLI | `github-copilot` | `copilot` | ACP (`copilot --acp`) | `npm i -g @github/copilot` · `copilot login` |
| Grok Build | `grok-build` | `grok` | ACP (`grok agent stdio`) | shell installer · `grok login` |
| Hermes Agent | `hermes-agent` | `hermes` | ACP (`hermes acp`), multi-provider | `pip install "hermes-agent[acp]"` · `hermes model` |
| Antigravity CLI | `antigravity-cli` | `agy` | ACP (`agy acp`), generic bridge | shell installer · `agy` |
| Antigravity SDK | `antigravity-sdk` | `python3` | Python sidecar (NDJSON) | `pip install` · set `GEMINI_API_KEY` |
| Kilo CLI | `kilo-cli` | `kilo` | ACP (`kilo acp`), generic bridge | `npm i -g @kilocode/cli` · `kilo auth login` (optional) |
| Cline | `cline-cli` | `cline` | ACP (`cline --acp`), generic bridge | `npm i -g cline` · `cline auth cline` |
| Qwen Code | `qwen-code` | `qwen` | ACP (`qwen --acp`), generic bridge | `npm i -g @qwen-code/qwen-code` · `qwen` → `/auth` |
| Goose | `goose` | `goose` | ACP (`goose acp`), generic bridge | shell installer · `goose configure` |
| Kiro CLI | `kiro-cli` | `kiro-cli` | ACP (`kiro-cli acp`), generic bridge | shell installer · `kiro-cli login` |
| oh-my-pi | `oh-my-pi` | `omp` | ACP (`omp acp`), generic bridge | shell installer · `omp login` |
| Pi | `pi-agent` | `pi` | Pi's JSONL RPC mode (`pi --mode rpc`) | npm · `pi` → `/login` |
| OpenClaw | `openclaw` | `openclaw` | ACP (`openclaw acp`, via its Gateway), generic bridge | shell installer · `openclaw onboard --install-daemon` |

ACP agents share `bridges/acp.rs`'s `AcpClient` (JSON-RPC 2.0 over stdio); the
others use their own transport (see [`AGENT_BRIDGES.md`](AGENT_BRIDGES.md)). An
agent that isn't yet configured (or whose CLI lacks a feature) surfaces a clear
error rather than spawning a broken session — e.g. Hermes returns *"No LLM
provider configured. Run `hermes model`…"* until a provider is set up.

## Detection

Each agent declares its `auth_indicators` in the catalog. The scan endpoint
reports `installed=true` when the binary is found (PATH, or known off-PATH install
dirs for Copilot/Hermes/Grok Build — see the `ScanProbe` strategies), and
`authenticated=true` when the first matching indicator fires:

```rust
const CLAUDE_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::HomeDir { path: ".claude/projects" },
    AuthIndicator::HomeDir { path: ".claude/sessions" },
    AuthIndicator::HomeDir { path: ".claude/history.jsonl" },
    AuthIndicator::EnvVar { name: "ANTHROPIC_API_KEY" },
];
```

OAuth agents (Antigravity CLI) use `JsonExpiry` indicators so an expired
token reads as "not authenticated" without launching the agent. When you run
`<bin> login` and the indicator appears, the Settings tile flips to "Detected" on
the next scan (tile expand or the Refresh button).

**Grok Build is the exception.** It authenticates off the **shared xAI key** you
save for the `grok` API provider — the bridge injects it as `XAI_API_KEY`, so the
scan OR-s a keyring check on top of the catalog's `XAI_API_KEY` env indicator. Set
the key once in Settings → Models and the agent reads as authenticated; `grok
login` (device-OAuth) also works, and the in-chat login-recovery flow runs it for
you when a turn hits *"Authentication required"*.

## What the Install button runs

The **Install** button (`install_provider` in
`crates/fleetify-desktop/src/installers.rs`) runs a fixed, built-in command per agent —
never a string from the UI:

- **npm packages** (`NPM_PROVIDER_PKG`): `npm install -g <package>` for Claude
  Code, Codex, Kimi, OpenCode, GitHub Copilot, Kilo, Cline, Qwen Code and Pi (Pi
  with `--ignore-scripts`, as its docs say).
- **Vendor installer scripts**, PowerShell on Windows and a shell on
  macOS/Linux: Hermes, Grok Build and Antigravity CLI have their own
  branches; Goose, Kiro, oh-my-pi and OpenClaw share `SCRIPT_PROVIDER_INSTALLERS`,
  run under `bash` with `pipefail` so a failed download fails the install, and
  unattended: Goose with `CONFIGURE=false`, OpenClaw with `-NoOnboard` on
  Windows and its rootless `install-cli.sh` elsewhere.
- **The Antigravity SDK**: a `pip install` of its Python package.

The copy icon next to each command shows the same command, to run it yourself
instead. Sign-in is separate: a browser sign-in runs out of sight inside the
card, while an agent that signs in only in its own terminal UI shows its
command (below).

## Agents that sign in inside their own terminal UI

Qwen Code (`/auth`), Goose (`goose configure`), oh-my-pi and Pi (`/login`) and
OpenClaw (`openclaw onboard`) sign in only inside their own full-screen terminal
UI, which Fleetify can't drive out of sight. Their `cli_auth::login_spec` is
`LoginKind::Command`: the provider card, the onboarding row and the chat card show
the command to run in a terminal, and check again when you're
back. The chat card resends the waiting message only once the agent reports
signed in.

## Adding a new CLI agent

1. Append a `ProviderSpec` with `kind: ProviderKind::Cli` to `CATALOG`
   (`crates/fleetify-backend/src/providers/catalog.rs`) — `bin`,
   `auth_indicators`, `install_hint`(`s`), `login_hint`.
2. **If it speaks ACP the standard way**, add an `AcpProfile` to
   `bridges/acp_agent.rs::PROFILES` — how to start it (`bin`, `args`, `env`),
   whether it takes Fleet's MCP servers, the session modes that make it ask before
   acting or plan, and its own "sign in first" phrases. The generic bridge reads
   the rest from the agent (resume, models, modes, permission options), and
   chat dispatch, model discovery and the scan pick the profile up by id.
   Otherwise add a bridge under `crates/fleetify-backend/src/bridges/` (see
   `pi.rs` for a non-ACP protocol), an `AnyBridge` variant and dispatch arms in
   `routers/chat.rs` (the session turn and `run_dispatched_task`).
3. Detection and sign-in in `providers/cli_auth.rs`: `status_probe_for` when the
   agent has a read-only status command, `login_spec` for how it signs in, and
   `installer_paths` when its installer puts the binary off the PATH.
4. The Install button: `NPM_PROVIDER_PKG` or `SCRIPT_PROVIDER_INSTALLERS` in
   `crates/fleetify-desktop/src/installers.rs`.
5. The apps: in `crates/fleetify-viewmodel/src`, the first set-up's list
   (`first_setup/providers.rs`), the models known before the agent is asked and
   whether it is asked at all (`KNOWN`, `ASKED` and `CATALOGUED` in
   `agents/models.rs`), its name on Fleet's map (`fleet/face.rs`) and what it can do
   on a server (`remote/run.rs`, `remote/words.rs`); and its logo in
   `apps/gpui/assets/logos`, which both apps show (`apps/gpui/src/ui/logo.rs`,
   `apps/macos/Fleetify/UI/Logo.swift`).
