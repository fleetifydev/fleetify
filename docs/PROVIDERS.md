# Providers

What's wired into Fleetify today, and what each provider is for. Everything here
is driven by the single static catalog in
`crates/fleetify-backend/src/providers/catalog.rs` — see
[`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md) for *how* it all connects,
and [`AGENTS.md`](AGENTS.md) for the CLI-agent details.

The catalog currently ships **30 providers**: **18 CLI agents**, **11 cloud HTTP
APIs**, and **1 local HTTP** (Ollama).

---

## CLI agents (`kind: cli`)

Local subprocess agents that run against your machine. Auth is **out-of-band**
(each agent's own `login`); Fleetify only *detects* the logged-in state and never
holds the credential. Surface in Settings → Agents via `/api/agents/scan`.

| Agent | Catalog id | Binary | What it is | Install / Login |
|---|---|---|---|---|
| Claude Code | `claude-code` | `claude` | Anthropic's agentic CLI; Fleetify's default agent. | `npm i -g @anthropic-ai/claude-code` · `claude login` |
| Codex CLI | `codex-cli` | `codex` | OpenAI's coding agent (ChatGPT/Codex models). | `npm i -g @openai/codex` · `codex login` |
| Kimi Code CLI | `kimi-code` | `kimi` | Moonshot's coding agent. | `npm i -g @moonshot-ai/kimi-code` · `kimi login` |
| OpenCode | `opencode` | `opencode` | Open-source multi-model agent; free `opencode/*` models work with no key. **ACP.** | `npm i -g @opencode/cli` (an OpenCode 1 from npm goes first: `npm uninstall -g opencode-ai`) · `opencode auth login` |
| GitHub Copilot CLI | `github-copilot` | `copilot` | GitHub Copilot subscription (GPT-5.x, Claude, Gemini). **ACP.** | `npm i -g @github/copilot` · `copilot login` |
| Grok Build | `grok-build` | `grok` | xAI's Grok Build coding agent; auths with your xAI key (`XAI_API_KEY`, shared with `grok`) or `grok login`. **ACP.** | shell installer · `grok login` |
| Hermes Agent | `hermes-agent` | `hermes` | Nous Research's agent; **fans one agent across every provider you've authenticated** (Copilot, Anthropic, OpenRouter, Nous, …). **ACP.** | `pip install "hermes-agent[acp]"` · `hermes model` |
| Antigravity CLI | `antigravity-cli` | `agy` | Google's Antigravity terminal agent (Google sign-in). **ACP** (`agy acp`): asks through the permission dialog, lists its models live. | shell installer · `agy` |
| Antigravity SDK | `antigravity-sdk` | `python3` | Python SDK wrapping `google.antigravity`; uses a `GEMINI_API_KEY`. | `pip install` · set `GEMINI_API_KEY` |
| Kilo CLI | `kilo-cli` | `kilo` | Kilo Code's terminal agent (an OpenCode fork); free models work signed out, the Kilo gateway or your own keys add the rest. **ACP.** | `npm i -g @kilocode/cli` · `kilo auth login` (optional) |
| Cline | `cline-cli` | `cline` | Cline's terminal agent: a Cline account or a ChatGPT subscription (`cline auth`), or a Cline API key in `CLINE_API_KEY`. A key for another provider saved in Cline isn't used over ACP, so it doesn't count as signed in. **ACP.** | `npm i -g cline` · `cline auth` |
| Qwen Code | `qwen-code` | `qwen` | Alibaba's agent (a Gemini CLI fork): Qwen subscription, ModelStudio or any OpenAI-compatible/Anthropic/Gemini key. **ACP.** | `npm i -g @qwen-code/qwen-code` · `qwen` → `/auth` |
| Goose | `goose` | `goose` | The Agentic AI Foundation's general-purpose MCP agent, 85+ providers. **ACP.** | shell installer · `goose configure` |
| Kiro CLI | `kiro-cli` | `kiro-cli` | AWS's agent on a Kiro subscription (Builder ID, Google, GitHub or Identity Center). **ACP.** | shell installer · `kiro-cli login` |
| oh-my-pi | `oh-my-pi` | `omp` | Stencil Labs' Pi fork: LSP on writes, debugger support, 60+ providers. **ACP.** | shell installer · `omp login` |
| Pi | `pi-agent` | `pi` | Mario Zechner's minimal coding agent, ~40 providers. **Its own RPC mode** (no ACP). | `npm i -g --ignore-scripts @earendil-works/pi-coding-agent` · `pi` → `/login` |
| OpenClaw | `openclaw` | `openclaw` | A self-hosted personal assistant (chat channels, OS control); its ACP mode is a bridge to the OpenClaw Gateway daemon. **ACP.** | shell installer · `openclaw onboard --install-daemon` |

> Hermes is unusual: a single agent that dispatches to whatever model provider its
> own `hermes model` config has authenticated. The picker shows a **provider
> dropdown** (Copilot / Anthropic / …) above the models — see
> [`MODEL_DISCOVERY.md`](MODEL_DISCOVERY.md).

---

## Cloud HTTP APIs (`kind: api`)

OpenAI-compatible endpoints; you supply an API key (stored in the OS keychain).
HTTP providers run through the **agentic tool-use loop** (`AgenticBridgeRunner`)
so they get real tool calls, not just chat — see [`AGENT_BRIDGES.md`](AGENT_BRIDGES.md).
Ollama Cloud is the exception: like a local Ollama, it is chat only.

| Provider | Catalog id | Base URL | Get a key |
|---|---|---|---|
| OpenAI | `openai` | `https://api.openai.com/v1` | <https://platform.openai.com/api-keys> |
| Anthropic (Claude API) | `anthropic` | `https://api.anthropic.com/v1` | <https://console.anthropic.com/settings/keys> |
| DeepSeek | `deepseek` | `https://api.deepseek.com` | <https://platform.deepseek.com/api_keys> |
| Grok (xAI) | `grok` | `https://api.x.ai/v1` | <https://console.x.ai/> |
| NVIDIA NIM | `nvidia-nim` | `https://integrate.api.nvidia.com` | <https://build.nvidia.com/> (free tier, daily cap) |
| Kimi (Moonshot) | `kimi-api` | `https://api.moonshot.ai/v1` | <https://platform.moonshot.ai/> |
| Gemini API | `gemini-api` | `https://generativelanguage.googleapis.com/v1beta/openai` | <https://aistudio.google.com/apikey> |
| Perplexity | `perplexity` | `https://api.perplexity.ai` | <https://www.perplexity.ai/settings/api> |
| OpenRouter | `openrouter` | `https://openrouter.ai/api/v1` | <https://openrouter.ai/keys> |
| Cloudflare Workers AI | `cloudflare-workers-ai` | `https://api.cloudflare.com/.../accounts/{account_id}/ai/v1` | <https://dash.cloudflare.com/profile/api-tokens> (+ account id) |
| Ollama Cloud | `ollama-cloud` | `https://ollama.com` | <https://ollama.com/settings/keys> |

- **OpenRouter** is an aggregator: its full catalog (hundreds of models) is
  discovered live from `GET /api/v1/models` (proxied at
  `GET /providers/openrouter/models`, TTL-cached) and shown with a search box; the
  static catalog ships only a small curated fallback. Every request to OpenRouter
  carries its [app-attribution headers](https://openrouter.ai/docs/app-attribution)
  (`HTTP-Referer: https://fleetify.dev`, `X-OpenRouter-Title: Fleetify`,
  `X-OpenRouter-Categories: programming-app`), so OpenRouter credits the usage to
  Fleetify in its public app rankings. They name the app, never the user, and no
  other provider gets them.
- **Cloudflare Workers AI** uses a base-URL template with `{account_id}`,
  substituted at dispatch from the saved account id.
- **Ollama Cloud** is Ollama's hosted service, a sibling of the local Ollama
  provider below. Its models are listed live from `GET /api/tags` (proxied at
  `GET /providers/ollama-cloud/models`), and chat goes to its OpenAI-compatible
  `/v1/chat/completions` without the tool-use loop. With no key saved, the bridge
  falls back to `OLLAMA_API_KEY` from the environment.
- **Grok (xAI)** shares its key and model lineup with the **Grok Build** CLI agent
  (above): the `XAI_API_KEY` you save here is the same key the `grok-build` bridge
  injects into its subprocess, and both draw from the same curated Grok lineup
  (discovered live from `GET /v1/models` → remote catalog → baked fallback).

---

## Local HTTP (`kind: local_http`)

| Provider | Catalog id | Default URL | Notes |
|---|---|---|---|
| Ollama | `ollama` | `http://127.0.0.1:11434` | No auth. Auto-detects models via `/api/tags`. To drive a remote rig, set `OLLAMA_HOST` to its LAN URL (e.g. `http://192.168.1.50:11434`), or enter that in the first-run setup, which asks for it when no Ollama answers. The saved URL wins; change it later in `fleet.config.json`. Chat only: no tool-use loop. |

---

## How keys are stored

API keys live in the **OS keychain** under `Fleetify-Provider-<id>` (account =
the user's OIDC `sub`). `fleet.config.json` carries only non-secret state:

```json
{
  "providers": {
    "connected": { "openai": true, "perplexity": true },
    "enabled_models": { "openai": ["gpt-5.5"] },
    "ollama_base_url": "http://192.168.1.50:11434",
    "enabled_agents": ["claude-code", "codex-cli", "hermes-agent"]
  }
}
```

Legacy `cfg.apiKeys` JSON from older installs is migrated into the keychain at
boot (stripped only when every write succeeds, so a Linux box without
secret-service retries next boot).

## How keys reach the bridge

```
Settings → Models
    └─ providers_set_key IPC
         ├─ writes keychain (Fleetify-Provider-<id>)
         ├─ writes fleet.config.json#providers.connected
         └─ POST /api/internal/providers/reload  ─→  in-process key cache
                                                      ↑
                                                      └─ bridge spawn reads here
```

The cache (`providers::keys::PROVIDER_KEYS`) is process-wide, so a key change in
Settings is visible to the very next chat turn — no restart. A bridge that finds
no cached key falls back to the spec's `auth.env_hint` env var.

The same request carries the settings a turn needs beside the keys: the
Cloudflare account id and the saved Ollama and Ollama Cloud URLs.

## Perplexity citations

Sonar models emit `citations` + `search_results` arrays alongside the streamed
text. `PerplexityBridge` parses them into `BridgeEvent::Citation` /
`BridgeEvent::SearchResult`; the renderer buffers them and renders a
`<CitationCard>` footer (a globe glyph + title + hostname + snippet) per
source. No favicon is fetched, so no third party learns the cited hosts.

## Test Connection

Settings → Models' Test button calls `providers_test_connection`, hitting
`<base>/models` with the draft key (4s timeout):

| Code | Meaning |
|---|---|
| `AUTH` | 401/403 — key wrong or revoked. |
| `NETWORK` | Couldn't reach the host or 5xx. |
| `TIMEOUT` | Took longer than 4 s. |
| `NOT_FOUND` | 404 at `<base>/models` (Perplexity has no models endpoint). |

Test is optional — you can Save without testing.
