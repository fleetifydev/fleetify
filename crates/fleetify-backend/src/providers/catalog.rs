//! `'static` provider catalog — single source of truth for the renderer's
//! Settings tiles, the chat composer's model picker, and the chat-dispatch
//! site in `routers/chat.rs`.
//!
//! Schema is shaped by what the renderer needs to render a tile (display
//! name, kind, default models, auth flavor) plus what the backend needs to
//! dispatch (default base URL, env-var hint for legacy migration). Anything
//! provider-specific that doesn't fit (Perplexity citations, NVIDIA NIM
//! provider-prefixed model ids, Ollama dynamic models) lives in
//! `ProviderExtras` so the renderer can branch on capability flags without
//! hard-coding provider ids.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Cloud HTTP API the user supplies a key for (OpenAI, DeepSeek, ...).
    Api,
    /// Local HTTP daemon (Ollama). Same dispatch shape as `Api` minus the
    /// keychain entry; renderer surfaces a base-URL input instead of a key.
    LocalHttp,
    /// Subprocess agent driven over ACP / stdio (claude / codex / kimi).
    /// Not a chat provider — appears in Settings → Agents only.
    Cli,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthSpec {
    /// `Authorization: Bearer <key>`. `env_hint` is the legacy environment
    /// variable users may already have set — surfaced in the renderer as a
    /// "fall back to env" placeholder and consulted by the one-shot
    /// migration when no JSON / keychain entry is present.
    Bearer { env_hint: Option<&'static str> },
    /// Custom header name (e.g. `x-api-key`). Same `env_hint` semantics.
    ApiKey {
        header: &'static str,
        env_hint: Option<&'static str>,
    },
    /// No credential needed (Ollama on localhost, CLI agents that handle
    /// auth out-of-band).
    None,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Human-readable context window (e.g. `"128K"`, `"1M"`) — purely
    /// display, never parsed for routing decisions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<&'static str>,
    /// "Legacy", "Preview", etc. Surfaces as a small badge next to the
    /// model in the picker so users can tell newer variants apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
    /// Optional grouping label. Renderer buckets models by this string
    /// inside one provider tile (Perplexity uses "Sonar API" / "Agent
    /// API" today). `None` => render flat, matching current behaviour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    /// Optional per-model endpoint override consulted by the backend
    /// dispatch layer (Perplexity's `/v1/agent` lives at a different
    /// path than its Sonar chat completions). `None` => fall back to
    /// `ProviderSpec::default_base_url`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<&'static str>,
    /// True when the model exposes a reasoning-effort lever the
    /// composer's Effort column should be enabled for. False for
    /// pure chat models — the column is then rendered greyed out.
    pub supports_effort: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct ProviderExtras {
    /// Provider returns `citations: [{url, ...}]` alongside text deltas
    /// (Perplexity Sonar family). Renderer reserves a `<CitationCard>` slot
    /// under the assistant message when this is set.
    #[serde(default)]
    pub citations: bool,
    /// Provider returns `search_results: [{url, title, snippet}]`
    /// (Perplexity again). Same renderer slot, different schema.
    #[serde(default)]
    pub search_results: bool,
    /// Model list is fetched at runtime instead of being curated in this
    /// table (Ollama). Renderer hides the static checkbox grid and shows a
    /// "Detect models" button instead.
    #[serde(default)]
    pub dynamic_models: bool,
    /// Provider supports SSE / chunked streaming. Default for all the
    /// catalog entries below, but breaking it out explicitly leaves room
    /// for a future polling-only fallback without rewriting the schema.
    #[serde(default)]
    pub supports_streaming: bool,
}

/// A sign-in signal for a CLI agent: a credential the agent itself reads.
/// Backs the "Signed in" / "Sign in" state in Settings → Agents, onboarding
/// and the per-account list (evaluated by `providers::cli_auth`). Any single
/// indicator firing means signed in.
///
/// Only credentials count, never usage artifacts: a signed-out run still
/// creates `~/.claude/projects`, and installers write template configs.
/// Agents with their own `auth status` command are asked that first (see
/// `cli_auth::status_probe_for`); their indicators are the fallback.
///
/// Variants use struct form because serde's internally-tagged enums refuse
/// newtype variants wrapping a primitive (the renderer reads the catalog
/// as JSON, so this needs to serialize cleanly).
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthIndicator {
    /// Path relative to the user's home dir (`~`). Existence ⇒ authed.
    HomeDir { path: &'static str },
    /// Environment variable set to a non-empty value ⇒ authed. Used for
    /// headless / CI flows that skip the interactive `login` browser dance.
    EnvVar { name: &'static str },
    /// Read a JSON file under `$HOME/<path>` and treat the indicator as
    /// satisfied when `field` holds something (not null, `""`, `[]` or
    /// `{}`). Used for CLI agents that record login state as a config field
    /// rather than a separate credentials file.
    JsonFieldPresent {
        path: &'static str,
        field: &'static str,
    },
    /// A credential file inside the agent's own config directory, which the
    /// agent lets users relocate with an env var (`CLAUDE_CONFIG_DIR`,
    /// `CODEX_HOME`, `GROK_HOME`, …) — and which Fleetify itself sets for a
    /// per-account login. The directory is `$<env>/<env_subdir>` when `env`
    /// is set, else `~/<home_dir>`. With `field`, the file must be JSON whose
    /// `field` holds something; without, the file must hold something (a JSON
    /// file must not be empty, `{}` or `[]`).
    ConfigFile {
        env: &'static str,
        env_subdir: &'static str,
        home_dir: &'static str,
        file: &'static str,
        field: Option<&'static str>,
    },
    /// One of `names` is set: in the environment, or in the agent's dotenv
    /// file (`$<env>/<file>`, else `~/<home_dir>/<file>`). For agents that
    /// keep provider keys in their own `.env` (Hermes).
    ProviderKey {
        env: &'static str,
        home_dir: &'static str,
        file: &'static str,
        names: &'static [&'static str],
    },
    /// The agent's YAML config, located like `ConfigFile`, sets one of the
    /// top-level `keys` to a non-empty value (Goose's `active_provider`).
    /// Skipped while `unless_env` holds an absolute path: the agent then
    /// reads its config only from there (Goose's `GOOSE_PATH_ROOT`).
    YamlKey {
        env: &'static str,
        env_subdir: &'static str,
        home_dir: &'static str,
        file: &'static str,
        keys: &'static [&'static str],
        unless_env: &'static str,
    },
    /// The agent's YAML config points `<section>.base_url` at a loopback
    /// address: a local model server, which needs no key.
    YamlLocalEndpoint {
        env: &'static str,
        home_dir: &'static str,
        file: &'static str,
        section: &'static str,
    },
    /// A login the agent stored in the OS credential store under
    /// (`service`, `user`) in the `go-keyring` layout (Antigravity CLI).
    /// Existence only: the secret is never read.
    OsCredential {
        service: &'static str,
        user: &'static str,
    },
    /// A key the user saved in Fleetify for `provider`, which the bridge
    /// hands the agent at spawn (Grok Build's xAI key, the Antigravity SDK's
    /// Gemini key).
    FleetifyKey { provider: &'static str },
    /// A JSON credential file, located like `ConfigFile`, whose `field` is a
    /// JWT that is still valid for at least `min_ttl_secs` (its `exp` claim),
    /// with every field in `with` holding something too. For agents that
    /// gate on the token itself: an expired token stays on disk until the
    /// next login (Cursor).
    JwtInFile {
        env: &'static str,
        env_subdir: &'static str,
        home_dir: &'static str,
        file: &'static str,
        field: &'static str,
        with: &'static [&'static str],
        min_ttl_secs: u64,
    },
}

/// Per-OS install command set. Resolved at scan time by
/// `routers::providers::resolve_install_hint` using `cfg!()` so the
/// renderer only ever sees the one string that applies to the user's
/// machine.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct InstallHints {
    pub windows: &'static str,
    pub macos: &'static str,
    pub linux: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ProviderSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub kind: ProviderKind,
    /// Default API endpoint. Overridable per-install for `LocalHttp`
    /// (Ollama remote) via `ProvidersConfig::ollama_base_url`. For most
    /// cloud providers this is a static URL; for Cloudflare Workers AI it
    /// is a template (`{account_id}` substituted at dispatch via
    /// `cloudflare_base_url_from_cfg` in `routers/chat.rs`).
    pub default_base_url: &'static str,
    pub auth: AuthSpec,
    /// Curated model list shown in the chat composer's picker. Each entry
    /// is opt-in / opt-out per user via `ProvidersConfig::enabled_models`
    /// (Settings → Models → checkboxes).
    pub default_models: &'static [ModelSpec],
    pub extras: ProviderExtras,
    /// CLI-only: PATH binary the renderer checks via `which`. `""` for HTTP
    /// providers.
    pub bin: &'static str,
    /// CLI-only: indicators that flag the agent as authenticated. Empty
    /// for HTTP providers.
    pub auth_indicators: &'static [AuthIndicator],
    /// Shown verbatim in Settings → Agents when the binary isn't on PATH
    /// (e.g. `"npm install -g @anthropic-ai/claude-code"`). Empty for HTTP
    /// providers, which surface their own "Get an API key" link instead.
    pub install_hint: &'static str,
    /// Per-OS override for `install_hint`. When `Some`, the scan endpoint
    /// picks the OS-matching string via `cfg!()` and ignores `install_hint`.
    /// When `None` (CLI agents installing via `npm install -g`), the single
    /// `install_hint` works everywhere.
    pub install_hints: Option<InstallHints>,
    /// Shown verbatim when the binary is installed but the auth indicator
    /// hasn't fired (e.g. `"claude login"`). Empty otherwise.
    pub login_hint: &'static str,
}

// ─── HTTP providers ──────────────────────────────────────────────────────

// Verified against developers.openai.com/api/docs/models (2026-05-25).
// gpt-5.5 / gpt-5.4 / gpt-5.4-mini confirmed on models page with context windows.
// gpt-5.4-nano referenced in docs text + Perplexity Agent pricing table.
// gpt-5 / gpt-5-mini confirmed via Perplexity Agent docs (openai.com hrefs).
// Dropped: gpt-5.5-pro, gpt-5.3-codex (not in any live docs), gpt-5-nano (not confirmed).
const OPENAI_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "gpt-5.5",
        label: "GPT-5.5",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5.4",
        label: "GPT-5.4",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5.4-mini",
        label: "GPT-5.4 mini",
        context_window: Some("400K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5.4-nano",
        label: "GPT-5.4 nano",
        context_window: Some("400K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5",
        label: "GPT-5",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5-mini",
        label: "GPT-5 mini",
        context_window: Some("400K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-4.1",
        label: "GPT-4.1",
        context_window: Some("1M"),
        note: Some("Non-reasoning"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// Anthropic's OpenAI-compatible endpoint (https://api.anthropic.com/v1) accepts
// Claude model names in DASH form (per the platform.claude.com OpenAI-SDK
// compatibility docs). These are the same ids the Claude CLI dispatches and
// that `auto_pool::nd_model_to_dispatch` produces, so Auto's Anthropic-API
// fallback runs the exact model it routed.
const ANTHROPIC_API_MODELS: &[ModelSpec] = &[
    // First = the offline default, matching the embedded catalog snapshot.
    ModelSpec {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-opus-4-8",
        label: "Claude Opus 4.8",
        context_window: Some("200K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-sonnet-4-6",
        label: "Claude Sonnet 4.6",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-haiku-4-5",
        label: "Claude Haiku 4.5",
        context_window: Some("200K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// Verified against api-docs.deepseek.com/quick_start/pricing (2026-05-25).
// Exactly two models in the "Model Details" table.
// deepseek-v3.1 and deepseek-r1 are NOT present — deprecated/stale.
// Footnote: deepseek-chat → non-thinking deepseek-v4-flash (being deprecated).
//           deepseek-reasoner → thinking deepseek-v4-flash (being deprecated).
const DEEPSEEK_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "deepseek-v4-pro",
        label: "DeepSeek V4 Pro",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "deepseek-v4-flash",
        label: "DeepSeek V4 Flash",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
];

// Baked offline fallback for the xAI provider. The live lineup comes from
// discover_grok_models (xAI GET /v1/models) → the fleetifydev/models remote
// catalog → this. Per-model effort lives in models-snapshot.json (see
// catalog_snapshot), NOT here. Verified against docs.x.ai/developers/models
// + the live /v1/models endpoint (2026-06-19).
const GROK_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "grok-4.3",
        label: "Grok 4.3",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "grok-4.20-0309-reasoning",
        label: "Grok 4.20 (Reasoning)",
        context_window: Some("2M"),
        note: Some("Reasoning"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "grok-4.20-0309-non-reasoning",
        label: "Grok 4.20 (Non-Reasoning)",
        context_window: Some("2M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "grok-4.20-multi-agent-0309",
        label: "Grok 4.20 (Multi-Agent)",
        context_window: Some("2M"),
        note: Some("Multi-agent"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "grok-build-0.1",
        label: "Grok Build 0.1",
        context_window: Some("256K"),
        note: Some("Coding"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

/// NVIDIA NIM curated subset of build.nvidia.com — keep ~10 to avoid
/// drowning the picker. Provider-prefixed ids (`vendor/model`) are
/// canonical for NIM and passed through to the SSE call as-is.
/// Verified against build.nvidia.com model pages (2026-05-25).
/// Dropped: qwen/qwen3.5-coder-480b (404), meta/llama-4-405b-instruct (404),
///          meta/llama-4-70b-instruct (404).
/// Replaced llama-4 with meta/llama-4-maverick-17b-128e-instruct (live).
const NVIDIA_NIM_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "deepseek-ai/deepseek-v4-pro",
        label: "DeepSeek V4 Pro",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "deepseek-ai/deepseek-v4-flash",
        label: "DeepSeek V4 Flash",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "moonshotai/kimi-k2.6",
        label: "Kimi K2.6",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "openai/gpt-oss-120b",
        label: "GPT-OSS 120B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "openai/gpt-oss-20b",
        label: "GPT-OSS 20B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "nvidia/nemotron-3-super-120b-a12b",
        label: "Nemotron 3 Super 120B",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "meta/llama-4-maverick-17b-128e-instruct",
        label: "Llama 4 Maverick 17B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "z-ai/glm-5.1",
        label: "GLM 5.1",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "minimaxai/minimax-m2.7",
        label: "MiniMax M2.7",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "mistralai/mistral-nemotron",
        label: "Mistral Nemotron",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// Verified against platform.kimi.ai/docs/models (2026-05-25).
// Multi-modal model table lists kimi-k2.6 and kimi-k2.5 (both 256K).
// kimi-k2.6-thinking and kimi-k2.6-agent are NOT valid model IDs —
// thinking is a mode of kimi-k2.6, agent is a capability flag.
// kimi-k2 series (kimi-k2-thinking etc.) being discontinued May 25 2026.
const KIMI_API_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "kimi-k2.6",
        label: "Kimi K2.6",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "kimi-k2.5",
        label: "Kimi K2.5",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
];

// SDK model lineup matches the picker labels we surfaced earlier from
// agy's `/model` TUI (Gemini 3.5 Flash Medium/High, 3.1 Pro Low/High,
// Claude Sonnet/Opus 4.6 Thinking, GPT-OSS 120B Medium). The id format
// bakes the effort suffix in; the Python sidecar strips it before
// passing to `LocalAgentConfig(model=...)` so the SDK sees a clean
// base name. context_window labels mirror the family-level windows
// agy itself advertises.
const ANTIGRAVITY_SDK_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "gemini-3.5-flash-medium",
        label: "Gemini 3.5 Flash (Medium)",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gemini-3.5-flash-high",
        label: "Gemini 3.5 Flash (High)",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gemini-3.1-pro-low",
        label: "Gemini 3.1 Pro (Low)",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gemini-3.1-pro-high",
        label: "Gemini 3.1 Pro (High)",
        context_window: Some("1M"),
        note: Some("Most capable"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-sonnet-4-6-thinking",
        label: "Claude Sonnet 4.6 (Thinking)",
        context_window: Some("200K"),
        note: Some("Reasoning"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-opus-4-6-thinking",
        label: "Claude Opus 4.6 (Thinking)",
        context_window: Some("200K"),
        note: Some("Reasoning"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gpt-oss-120b-medium",
        label: "GPT-OSS 120B (Medium)",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

const GEMINI_API_MODELS: &[ModelSpec] = &[
    // Verified against ai.google.dev/gemini-api/docs/models (2026-05-25).
    // Source B (live v1beta REST) returned 400 (no key) — relying on Source A only.
    ModelSpec {
        id: "gemini-3.5-flash",
        label: "Gemini 3.5 Flash",
        context_window: Some("1M"),
        note: Some("Stable; frontier agentic/coding"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-3.1-pro-preview",
        label: "Gemini 3.1 Pro Preview",
        context_window: Some("1M"),
        note: Some("Most capable; advanced reasoning"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-3-flash-preview",
        label: "Gemini 3 Flash Preview",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-3.1-flash-lite",
        label: "Gemini 3.1 Flash-Lite",
        context_window: Some("1M"),
        note: Some("Stable; budget/fast"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-2.5-pro",
        label: "Gemini 2.5 Pro",
        context_window: Some("1M"),
        note: Some("Stable; deep reasoning"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-2.5-flash",
        label: "Gemini 2.5 Flash",
        context_window: Some("1M"),
        note: Some("Stable; best price-performance"),
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gemini-2.5-flash-lite",
        label: "Gemini 2.5 Flash-Lite",
        context_window: Some("1M"),
        note: Some("Stable; fastest/cheapest"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

const PERPLEXITY_AGENT_EP: &str = "https://api.perplexity.ai/v1/agent";

// Verified against docs.perplexity.ai/docs/sonar/models and
// docs.perplexity.ai/docs/agent-api/models (2026-05-25).
// Sonar 4-model lineup unchanged.
// Agent API: added claude-opus-4-5, claude-sonnet-4-5, openai/gpt-5.4,
//   google/gemini-3.1-flash-lite, google/gemini-3-flash-preview.
const PERPLEXITY_MODELS: &[ModelSpec] = &[
    // ── Sonar API (native search models, default base URL) ──────
    ModelSpec {
        id: "sonar",
        label: "Sonar",
        context_window: Some("128K"),
        note: None,
        group: Some("Sonar API"),
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "sonar-pro",
        label: "Sonar Pro",
        context_window: Some("200K"),
        note: None,
        group: Some("Sonar API"),
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "sonar-reasoning-pro",
        label: "Sonar Reasoning Pro",
        context_window: Some("128K"),
        note: Some("Reasoning"),
        group: Some("Sonar API"),
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "sonar-deep-research",
        label: "Sonar Deep Research",
        context_window: Some("128K"),
        note: Some("Research"),
        group: Some("Sonar API"),
        endpoint: None,
        supports_effort: true,
    },
    // ── Agent API (marketplace, base URL = /v1/agent) ───────────
    ModelSpec {
        id: "anthropic/claude-opus-4-7",
        label: "Claude Opus 4.7",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "anthropic/claude-opus-4-6",
        label: "Claude Opus 4.6",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "anthropic/claude-opus-4-5",
        label: "Claude Opus 4.5",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "anthropic/claude-sonnet-4-6",
        label: "Claude Sonnet 4.6",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "anthropic/claude-sonnet-4-5",
        label: "Claude Sonnet 4.5",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "anthropic/claude-haiku-4-5",
        label: "Claude Haiku 4.5",
        context_window: Some("200K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: false,
    },
    ModelSpec {
        id: "openai/gpt-5.5",
        label: "GPT-5.5",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "openai/gpt-5.4",
        label: "GPT-5.4",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "openai/gpt-5.4-mini",
        label: "GPT-5.4 mini",
        context_window: Some("400K"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "openai/gpt-5",
        label: "GPT-5",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "google/gemini-3.5-flash",
        label: "Gemini 3.5 Flash",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "google/gemini-3.1-pro-preview",
        label: "Gemini 3.1 Pro",
        context_window: Some("2M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "google/gemini-3.1-flash-lite",
        label: "Gemini 3.1 Flash Lite",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: false,
    },
    ModelSpec {
        id: "google/gemini-3-flash-preview",
        label: "Gemini 3 Flash",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: false,
    },
    ModelSpec {
        id: "xai/grok-4.3",
        label: "Grok 4.3",
        context_window: Some("1M"),
        note: None,
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
    ModelSpec {
        id: "xai/grok-4.20-reasoning",
        label: "Grok 4.20 Reasoning",
        context_window: Some("1M"),
        note: Some("Reasoning"),
        group: Some("Agent API"),
        endpoint: Some(PERPLEXITY_AGENT_EP),
        supports_effort: true,
    },
];

// ─── CLI-agent auth indicators ───────────────────────────────────────────
//
// Each list names the credentials the agent itself authenticates with, as
// verified against the CLI (2026-11-28). See `AuthIndicator` for the rules:
// usage artifacts such as `~/.claude/projects` never count.

// Claude Code answers `claude auth status --json` (see `cli_auth`); these are
// the fallback for builds without it. The OAuth login lives in
// `<config>/.credentials.json` (`claudeAiOauth`) on Linux and Windows, and in
// the macOS keychain, where `.claude.json`'s `oauthAccount` is the on-disk
// trace. `<config>` is `$CLAUDE_CONFIG_DIR`, else `~/.claude` (with
// `.claude.json` at the home root).
const CLAUDE_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "CLAUDE_CONFIG_DIR",
        env_subdir: "",
        home_dir: ".claude",
        file: ".credentials.json",
        field: Some("claudeAiOauth"),
    },
    AuthIndicator::ConfigFile {
        env: "CLAUDE_CONFIG_DIR",
        env_subdir: "",
        home_dir: "",
        file: ".claude.json",
        field: Some("oauthAccount"),
    },
    AuthIndicator::EnvVar {
        name: "ANTHROPIC_API_KEY",
    },
    AuthIndicator::EnvVar {
        name: "CLAUDE_CODE_OAUTH_TOKEN",
    },
];

// Codex answers `codex login status`; this is the fallback. `auth.json` in
// `$CODEX_HOME` (else `~/.codex`) carries ChatGPT `tokens` or a stored
// `OPENAI_API_KEY`. An `OPENAI_API_KEY` in the environment alone does not sign
// Codex in (it reports "Not logged in"), so it isn't an indicator.
const CODEX_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "CODEX_HOME",
        env_subdir: "",
        home_dir: ".codex",
        file: "auth.json",
        field: Some("tokens"),
    },
    AuthIndicator::ConfigFile {
        env: "CODEX_HOME",
        env_subdir: "",
        home_dir: ".codex",
        file: "auth.json",
        field: Some("OPENAI_API_KEY"),
    },
];

// Kimi Code (`@moonshot-ai/kimi-code`) keeps its device-flow token in
// `$KIMI_CODE_HOME` (else `~/.kimi-code`) `/credentials/kimi-code.json`. A
// revoked token stays on disk as a tombstone with an empty `access_token`, and
// `kimi logout` deletes the file, so the token field is the signal. The Python
// kimi-cli 1.x, also installed as `kimi`, writes the same file under its share
// dir: `$KIMI_SHARE_DIR`, else `~/.kimi` (verified on kimi-cli 1.46).
const KIMI_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "KIMI_CODE_HOME",
        env_subdir: "",
        home_dir: ".kimi-code",
        file: "credentials/kimi-code.json",
        field: Some("access_token"),
    },
    AuthIndicator::ConfigFile {
        env: "KIMI_SHARE_DIR",
        env_subdir: "",
        home_dir: ".kimi",
        file: "credentials/kimi-code.json",
        field: Some("access_token"),
    },
    AuthIndicator::EnvVar {
        name: "KIMI_API_KEY",
    },
];

// OpenCode runs its free `opencode/*` models with no credentials at all, so it
// never needs a sign-in (`cli_auth::sign_in_required`). These record whether a
// paid provider is linked: `$XDG_DATA_HOME/opencode/auth.json`, else
// `~/.local/share/opencode/auth.json` (also under `%USERPROFILE%` on Windows).
const OPENCODE_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "XDG_DATA_HOME",
        env_subdir: "opencode",
        home_dir: ".local/share/opencode",
        file: "auth.json",
        field: None,
    },
    AuthIndicator::EnvVar {
        name: "OPENCODE_API_KEY",
    },
];

/// Hermes' home: `$HERMES_HOME`, else `~/.hermes` (`%LOCALAPPDATA%\hermes` on
/// Windows).
#[cfg(not(windows))]
const HERMES_HOME_DIR: &str = ".hermes";
#[cfg(windows)]
const HERMES_HOME_DIR: &str = "AppData/Local/hermes";

/// The provider keys Hermes resolves a model with (its `hermes_cli/auth.py`
/// registry, 2026-11-28). Tool keys such as `FIRECRAWL_API_KEY` are left out:
/// they don't configure a model.
const HERMES_PROVIDER_KEYS: &[&str] = &[
    "OPENROUTER_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "AZURE_FOUNDRY_API_KEY",
    "AZURE_ANTHROPIC_KEY",
    "AI_GATEWAY_API_KEY",
    "DEEPSEEK_API_KEY",
    "XAI_API_KEY",
    "GLM_API_KEY",
    "ZAI_API_KEY",
    "Z_AI_API_KEY",
    "KIMI_API_KEY",
    "KIMI_CODING_API_KEY",
    "KIMI_CN_API_KEY",
    "MINIMAX_API_KEY",
    "MINIMAX_CN_API_KEY",
    "DASHSCOPE_API_KEY",
    "ALIBABA_CODING_PLAN_API_KEY",
    "NVIDIA_API_KEY",
    "HF_TOKEN",
    "OLLAMA_API_KEY",
    "LM_API_KEY",
    "STEPFUN_API_KEY",
    "ARCEEAI_API_KEY",
    "GMI_API_KEY",
    "KILOCODE_API_KEY",
    "XIAOMI_API_KEY",
    "OPENCODE_ZEN_API_KEY",
    "OPENCODE_GO_API_KEY",
    "TOKENHUB_API_KEY",
    "TOKENPLAN_API_KEY",
    "ACTUAL_API_KEY",
];

/// Hermes has a model provider configured: an OAuth login in `auth.json`
/// (`active_provider`), a pooled credential there (`credential_pool`, e.g. the
/// Copilot provider backed by `gh auth token`), a provider key in the
/// environment or its `.env` (where `hermes model` writes it), or a local
/// model server in `config.yaml`. The installer copies template `config.yaml`
/// and `.env` files into place, so their existence alone means nothing.
const HERMES_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "HERMES_HOME",
        env_subdir: "",
        home_dir: HERMES_HOME_DIR,
        file: "auth.json",
        field: Some("active_provider"),
    },
    AuthIndicator::ConfigFile {
        env: "HERMES_HOME",
        env_subdir: "",
        home_dir: HERMES_HOME_DIR,
        file: "auth.json",
        field: Some("credential_pool"),
    },
    AuthIndicator::ProviderKey {
        env: "HERMES_HOME",
        home_dir: HERMES_HOME_DIR,
        file: ".env",
        names: HERMES_PROVIDER_KEYS,
    },
    AuthIndicator::YamlLocalEndpoint {
        env: "HERMES_HOME",
        home_dir: HERMES_HOME_DIR,
        file: "config.yaml",
        section: "model",
    },
];

// Cursor CLI counts itself signed in when it holds an access token with more
// than five minutes left and a refresh token (its ACP server decides this once
// at start-up, without refreshing first), or when it's given `CURSOR_API_KEY` /
// `CURSOR_AUTH_TOKEN` (verified against Cursor Agent 2026.05.28). The tokens
// live in `%APPDATA%\Cursor\auth.json` on Windows and
// `$XDG_CONFIG_HOME/cursor/auth.json` (else `~/.config/cursor`) on Linux, and
// stay there after they expire. The `authInfo` profile in `cli-config.json` is
// a cache that outlives them, so it isn't a signal.
const CURSOR_CLI_INDICATORS: &[AuthIndicator] = &[
    CURSOR_TOKENS,
    AuthIndicator::EnvVar {
        name: "CURSOR_API_KEY",
    },
    AuthIndicator::EnvVar {
        name: "CURSOR_AUTH_TOKEN",
    },
];

/// Cursor treats a token as expired five minutes early. (macOS reads no
/// token, see below.)
#[cfg(not(target_os = "macos"))]
const CURSOR_TOKEN_MIN_TTL_SECS: u64 = 300;

#[cfg(windows)]
const CURSOR_TOKENS: AuthIndicator = AuthIndicator::JwtInFile {
    env: "APPDATA",
    env_subdir: "Cursor",
    home_dir: "AppData/Roaming/Cursor",
    file: "auth.json",
    field: "accessToken",
    with: &["refreshToken"],
    min_ttl_secs: CURSOR_TOKEN_MIN_TTL_SECS,
};

#[cfg(all(unix, not(target_os = "macos")))]
const CURSOR_TOKENS: AuthIndicator = AuthIndicator::JwtInFile {
    env: "XDG_CONFIG_HOME",
    env_subdir: "cursor",
    home_dir: ".config/cursor",
    file: "auth.json",
    field: "accessToken",
    with: &["refreshToken"],
    min_ttl_secs: CURSOR_TOKEN_MIN_TTL_SECS,
};

/// On macOS the tokens are login-keychain items. Reading one (to see its
/// expiry) could prompt, so the item's presence is the signal there, and an
/// expired login is caught when Cursor refuses to start
/// (`cli_auth::note_sign_in_rejected`).
#[cfg(target_os = "macos")]
const CURSOR_TOKENS: AuthIndicator = AuthIndicator::OsCredential {
    service: "cursor-access-token",
    user: "cursor-user",
};

// Grok Build: `grok login` (browser or device OAuth) stores the session in
// `$GROK_HOME` (else `~/.grok`) `/auth.json`, and `grok logout` clears it. An
// xAI API key also works: from the environment, or the key the user saved in
// Fleetify, which the bridge injects as `XAI_API_KEY`.
const GROK_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "GROK_HOME",
        env_subdir: "",
        home_dir: ".grok",
        file: "auth.json",
        field: None,
    },
    AuthIndicator::EnvVar {
        name: "XAI_API_KEY",
    },
    AuthIndicator::EnvVar {
        name: "GROK_CODE_XAI_API_KEY",
    },
    AuthIndicator::FleetifyKey { provider: "grok" },
];

// Antigravity CLI (agy 1.5) keeps its Google login in the OS credential store,
// service `gemini`, user `antigravity` (written with go-keyring). Its access
// token expires hourly and is refreshed from the stored refresh token, so an
// expiry date says nothing about being signed in. Older agy builds wrote
// `~/.gemini/oauth_creds.json`; its refresh token is the equivalent signal.
// The `installation_id` marker is agy's first-run marker, not a login.
const AGY_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::OsCredential {
        service: "gemini",
        user: "antigravity",
    },
    AuthIndicator::JsonFieldPresent {
        path: ".gemini/oauth_creds.json",
        field: "refresh_token",
    },
];

// Antigravity SDK: a Gemini API key, saved in Fleetify (Settings → Agents)
// or set in the environment for scripted launches.
const ANTIGRAVITY_SDK_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::FleetifyKey {
        provider: "antigravity-sdk",
    },
    AuthIndicator::EnvVar {
        name: "GEMINI_API_KEY",
    },
    AuthIndicator::EnvVar {
        name: "GOOGLE_API_KEY",
    },
];

// Ollama CLI is detect-only: no `login` flow exists. Presence of the
// binary alone counts as "ready" (the daemon may or may not be running,
// which the LocalHttp probe answers separately).
const OLLAMA_CLI_INDICATORS: &[AuthIndicator] = &[];

// ─── GitHub Copilot CLI ──────────────────────────────────────────────────

// Copilot looks for credentials in this order: `COPILOT_GITHUB_TOKEN`,
// `GH_TOKEN`, `GITHUB_TOKEN`, the token `copilot login` stored (OS keychain,
// service `copilot-cli`, or plaintext), then the GitHub CLI's login. A stored
// login is listed in `config.json` (`$COPILOT_HOME`, else `~/.copilot`), which
// logout empties; the file itself exists after any run. Current builds write
// `loggedInUsers` under a `//` comment header, older ones `logged_in_users`.
// The GitHub CLI fallback is `gh`'s `hosts.yml` (`cli_auth` checks it).
const GITHUB_COPILOT_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "COPILOT_HOME",
        env_subdir: "",
        home_dir: ".copilot",
        file: "config.json",
        field: Some("loggedInUsers"),
    },
    AuthIndicator::ConfigFile {
        env: "COPILOT_HOME",
        env_subdir: "",
        home_dir: ".copilot",
        file: "config.json",
        field: Some("logged_in_users"),
    },
    AuthIndicator::EnvVar {
        name: "COPILOT_GITHUB_TOKEN",
    },
    AuthIndicator::EnvVar { name: "GH_TOKEN" },
    AuthIndicator::EnvVar {
        name: "GITHUB_TOKEN",
    },
];

// ─── Agents added 2026-11-30 (facts from each agent's current docs/source) ──

// Kilo CLI runs anonymous free models with no sign-in
// (`cli_auth::sign_in_required`). These record a Kilo login or a provider
// key: `$XDG_DATA_HOME/kilo/auth.json`, else `~/.local/share/kilo/auth.json`.
const KILO_CLI_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "XDG_DATA_HOME",
        env_subdir: "kilo",
        home_dir: ".local/share/kilo",
        file: "auth.json",
        field: None,
    },
    AuthIndicator::EnvVar {
        name: "KILO_API_KEY",
    },
];

/// One Cline login it restores by itself over ACP: an access token or a key
/// saved for the `cline`, `cline-pass` or `openai-codex` provider in
/// `providers.json` (`$CLINE_DIR/data/settings`, else
/// `~/.cline/data/settings`).
macro_rules! cline_login {
    ($field:literal) => {
        AuthIndicator::ConfigFile {
            env: "CLINE_DIR",
            env_subdir: "data/settings",
            home_dir: ".cline/data/settings",
            file: "providers.json",
            field: Some($field),
        }
    };
}

// Cline has no status command. Over ACP it restores only these logins (a key
// saved for another provider isn't), or takes `CLINE_API_KEY`.
const CLINE_CLI_INDICATORS: &[AuthIndicator] = &[
    cline_login!("providers.cline.settings.auth.accessToken"),
    cline_login!("providers.cline.settings.apiKey"),
    cline_login!("providers.cline-pass.settings.auth.accessToken"),
    cline_login!("providers.cline-pass.settings.apiKey"),
    cline_login!("providers.openai-codex.settings.auth.accessToken"),
    cline_login!("providers.openai-codex.settings.apiKey"),
    AuthIndicator::EnvVar {
        name: "CLINE_API_KEY",
    },
];

// Qwen Code has no status command (`qwen auth status` is a stub that exits
// 0). The auth type picked in its `/auth` menu is
// `security.auth.selectedType` in `settings.json` (`$QWEN_HOME`, else
// `~/.qwen`); without one, its ACP session refuses to start.
const QWEN_CODE_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ConfigFile {
    env: "QWEN_HOME",
    env_subdir: "",
    home_dir: ".qwen",
    file: "settings.json",
    field: Some("security.auth.selectedType"),
}];

/// Goose's config dir when `GOOSE_PATH_ROOT` isn't set.
#[cfg(not(windows))]
const GOOSE_CONFIG_DIR: &str = ".config/goose";
#[cfg(windows)]
const GOOSE_CONFIG_DIR: &str = "AppData/Roaming/Block/goose/config";

// Goose is set up once `goose configure` picks a provider: `active_provider`
// in `config.yaml` (older builds: `GOOSE_PROVIDER`), or `GOOSE_PROVIDER` in
// the environment. Its keys live in the OS keyring, which isn't read.
const GOOSE_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::YamlKey {
        env: "GOOSE_PATH_ROOT",
        env_subdir: "config",
        home_dir: GOOSE_CONFIG_DIR,
        file: "config.yaml",
        keys: &["active_provider", "GOOSE_PROVIDER"],
        unless_env: "",
    },
    AuthIndicator::YamlKey {
        env: "XDG_CONFIG_HOME",
        env_subdir: "goose",
        home_dir: GOOSE_CONFIG_DIR,
        file: "config.yaml",
        keys: &["active_provider", "GOOSE_PROVIDER"],
        unless_env: "GOOSE_PATH_ROOT",
    },
    // macOS builds have also used the Application Support layout.
    AuthIndicator::YamlKey {
        env: "",
        env_subdir: "",
        home_dir: "Library/Application Support/Block/goose/config",
        file: "config.yaml",
        keys: &["active_provider", "GOOSE_PROVIDER"],
        unless_env: "GOOSE_PATH_ROOT",
    },
    AuthIndicator::EnvVar {
        name: "GOOSE_PROVIDER",
    },
];

// Kiro CLI answers `kiro-cli whoami` (`cli_auth::status_probe_for`); its
// token store isn't documented. An API key (paid plans) also works.
const KIRO_CLI_INDICATORS: &[AuthIndicator] = &[AuthIndicator::EnvVar {
    name: "KIRO_API_KEY",
}];

/// Provider keys the multi-provider agents (Pi, oh-my-pi, OpenClaw) read from
/// the environment.
const COMMON_PROVIDER_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
];

// oh-my-pi answers `omp models --json` (`cli_auth::status_probe_for`): the
// models it can use. Its store is an (optionally encrypted) SQLite file, so
// the fallback is a provider key in the environment or its `.env`.
const OH_MY_PI_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ProviderKey {
    env: "",
    home_dir: ".omp/agent",
    file: ".env",
    names: COMMON_PROVIDER_KEYS,
}];

// Pi keeps its logins and saved keys in `auth.json` (`$PI_CODING_AGENT_DIR`,
// else `~/.pi/agent`); provider keys in the environment work too.
const PI_AGENT_INDICATORS: &[AuthIndicator] = &[
    AuthIndicator::ConfigFile {
        env: "PI_CODING_AGENT_DIR",
        env_subdir: "",
        home_dir: ".pi/agent",
        file: "auth.json",
        field: None,
    },
    AuthIndicator::ProviderKey {
        env: "PI_CODING_AGENT_DIR",
        home_dir: ".pi/agent",
        file: ".env",
        names: COMMON_PROVIDER_KEYS,
    },
];

// OpenClaw answers `openclaw models status --check`
// (`cli_auth::status_probe_for`); the fallback is a provider key in its
// `.env` (`$OPENCLAW_STATE_DIR`, else `~/.openclaw`) or the environment.
const OPENCLAW_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ProviderKey {
    env: "OPENCLAW_STATE_DIR",
    home_dir: ".openclaw",
    file: ".env",
    names: COMMON_PROVIDER_KEYS,
}];

const GITHUB_COPILOT_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "auto",
        label: "Auto (Copilot picks)",
        context_window: None,
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gpt-5.3-codex",
        label: "GPT-5.3 Codex",
        context_window: None,
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-5.2",
        label: "GPT-5.2",
        context_window: None,
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "claude-sonnet-4.6",
        label: "Claude Sonnet 4.6",
        context_window: None,
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "claude-haiku-4.5",
        label: "Claude Haiku 4.5",
        context_window: None,
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// OpenRouter aggregates hundreds of models behind one OpenAI-compatible
// endpoint. This curated set is only a FALLBACK — shown in Settings → Models
// and in the picker before the live discovery (`GET /api/v1/models`, surfaced
// via `routers::providers::list_provider_models`) resolves the full catalog.
// Slugs follow OpenRouter's `vendor/model` convention; the live list is the
// source of truth. Keep every entry one OpenRouter still serves: a session with
// no model heals to the first entry (`resolve_dispatch_model`).
const OPENROUTER_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "anthropic/claude-sonnet-4.6",
        label: "Claude Sonnet 4.6",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "anthropic/claude-opus-4.8",
        label: "Claude Opus 4.8",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "openai/gpt-4o",
        label: "GPT-4o",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "openai/gpt-5.5",
        label: "GPT-5.5",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "google/gemini-2.5-pro",
        label: "Gemini 2.5 Pro",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "google/gemini-2.5-flash",
        label: "Gemini 2.5 Flash",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "deepseek/deepseek-v4-pro",
        label: "DeepSeek V4 Pro",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "meta-llama/llama-3.3-70b-instruct",
        label: "Llama 3.3 70B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// Workers AI text-generation models. Every id below was verified live (2026-06)
// against the account-scoped OpenAI-compat endpoint
// (`/accounts/{id}/ai/v1/chat/completions`) — all returned 200. Sourced from
// the catalog at developers.cloudflare.com/workers-ai/models/ (task = Text
// Generation), ordered flagship → reasoning/coding → small.
//
// Deliberately excluded: `@cf/meta/llama-guard-3-8b` (a safety classifier, not
// a chat model) and `@cf/meta/llama-3.2-11b-vision-instruct` (403s until the
// user accepts a separate Meta license). Embeddings / image / audio models
// never belonged in a chat picker. Workers AI uses the `@cf/<vendor>/<model>`
// id form on both /ai/run and the OpenAI-compat /ai/v1 endpoint.
const CLOUDFLARE_WORKERS_AI_MODELS: &[ModelSpec] = &[
    // ── Flagship instruct models ──
    ModelSpec {
        id: "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
        label: "Llama 3.3 70B (fast)",
        context_window: Some("24K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/meta/llama-4-scout-17b-16e-instruct",
        label: "Llama 4 Scout 17B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/openai/gpt-oss-120b",
        label: "GPT-OSS 120B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/openai/gpt-oss-20b",
        label: "GPT-OSS 20B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/qwen/qwen3-30b-a3b-fp8",
        label: "Qwen3 30B A3B",
        context_window: Some("32K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/mistralai/mistral-small-3.1-24b-instruct",
        label: "Mistral Small 3.1 24B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/nvidia/nemotron-3-120b-a12b",
        label: "Nemotron 3 120B",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/moonshotai/kimi-k2.6",
        label: "Kimi K2.6",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/zai-org/glm-4.7-flash",
        label: "GLM 4.7 Flash",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/google/gemma-4-26b-a4b-it",
        label: "Gemma 4 26B",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/ibm-granite/granite-4.0-h-micro",
        label: "Granite 4.0 Micro",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    // ── Reasoning / coding specialists ──
    ModelSpec {
        id: "@cf/deepseek-ai/deepseek-r1-distill-qwen-32b",
        label: "DeepSeek R1 Distill 32B",
        context_window: Some("80K"),
        note: Some("Reasoning"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/qwen/qwq-32b",
        label: "QwQ 32B",
        context_window: Some("24K"),
        note: Some("Reasoning"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/qwen/qwen2.5-coder-32b-instruct",
        label: "Qwen2.5 Coder 32B",
        context_window: Some("32K"),
        note: Some("Coding"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    // ── Fast / small general-purpose ──
    ModelSpec {
        id: "@cf/meta/llama-3.2-3b-instruct",
        label: "Llama 3.2 3B",
        context_window: Some("80K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/meta/llama-3.2-1b-instruct",
        label: "Llama 3.2 1B",
        context_window: Some("60K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/meta/llama-3.1-8b-instruct-fp8",
        label: "Llama 3.1 8B",
        context_window: Some("32K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "@cf/aisingapore/gemma-sea-lion-v4-27b-it",
        label: "Gemma SEA-LION v4 27B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// Curated FALLBACK for Ollama Cloud. The live list comes from
// `GET https://ollama.com/api/tags` (see routers::providers::discover_ollama_cloud_models);
// this only paints the picker before discovery resolves. Bare names — direct
// cloud API uses the un-suffixed form. Cloud models retire on a schedule, so
// never treat this as canonical.
const OLLAMA_CLOUD_MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "glm-5.2",
        label: "GLM 5.2",
        context_window: Some("976K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "deepseek-v4-pro",
        label: "DeepSeek V4 Pro",
        context_window: Some("1M"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "deepseek-v4-flash",
        label: "DeepSeek V4 Flash",
        context_window: Some("1M"),
        note: Some("Preview"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gemini-3-flash-preview",
        label: "Gemini 3 Flash",
        context_window: Some("1M"),
        note: Some("Preview"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "minimax-m3",
        label: "MiniMax M3",
        context_window: Some("512K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "glm-5",
        label: "GLM 5",
        context_window: Some("198K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "glm-5.1",
        label: "GLM 5.1",
        context_window: Some("198K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "glm-4.7",
        label: "GLM 4.7",
        context_window: Some("198K"),
        note: Some("Coding"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "kimi-k2.7-code",
        label: "Kimi K2.7 Code",
        context_window: Some("256K"),
        note: Some("Coding"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "kimi-k2.6",
        label: "Kimi K2.6",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "kimi-k2.5",
        label: "Kimi K2.5",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "qwen3.5:397b",
        label: "Qwen 3.5",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "qwen3-coder:480b",
        label: "Qwen3 Coder 480B",
        context_window: Some("256K"),
        note: Some("Coding"),
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gemma4:31b",
        label: "Gemma 4",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "nemotron-3-ultra",
        label: "Nemotron 3 Ultra",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "nemotron-3-super",
        label: "Nemotron 3 Super",
        context_window: Some("256K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "minimax-m2.7",
        label: "MiniMax M2.7",
        context_window: Some("200K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "minimax-m2.5",
        label: "MiniMax M2.5",
        context_window: Some("198K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "minimax-m2.1",
        label: "MiniMax M2.1",
        context_window: Some("200K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
    ModelSpec {
        id: "gpt-oss:120b",
        label: "GPT-OSS 120B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: true,
    },
    ModelSpec {
        id: "gpt-oss:20b",
        label: "GPT-OSS 20B",
        context_window: Some("128K"),
        note: None,
        group: None,
        endpoint: None,
        supports_effort: false,
    },
];

// ─── Catalog ─────────────────────────────────────────────────────────────

pub static CATALOG: &[ProviderSpec] = &[
    // ── API providers ────
    ProviderSpec {
        id: "openai",
        display_name: "OpenAI",
        kind: ProviderKind::Api,
        default_base_url: "https://api.openai.com/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("OPENAI_API_KEY"),
        },
        default_models: OPENAI_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        // Anthropic's OpenAI-compatible endpoint — reuses OpenAICompatToolAdapter
        // (Bearer auth, /v1/chat/completions, streaming + tools). DISTINCT from
        // the "claude" CLI agent: this is the direct Claude API, used when Claude
        // Code isn't connected (incl. Auto's Anthropic-API fallback route).
        // Compat-layer caveats: no prompt caching / extended-thinking output /
        // strict tool schemas (native Messages API would be needed for those).
        id: "anthropic",
        display_name: "Anthropic (Claude API)",
        kind: ProviderKind::Api,
        default_base_url: "https://api.anthropic.com/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("ANTHROPIC_API_KEY"),
        },
        default_models: ANTHROPIC_API_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "deepseek",
        display_name: "DeepSeek",
        kind: ProviderKind::Api,
        default_base_url: "https://api.deepseek.com",
        auth: AuthSpec::Bearer {
            env_hint: Some("DEEPSEEK_API_KEY"),
        },
        default_models: DEEPSEEK_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "grok",
        display_name: "Grok (xAI)",
        kind: ProviderKind::Api,
        default_base_url: "https://api.x.ai/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("XAI_API_KEY"),
        },
        default_models: GROK_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "nvidia-nim",
        display_name: "NVIDIA NIM",
        kind: ProviderKind::Api,
        default_base_url: "https://integrate.api.nvidia.com",
        auth: AuthSpec::Bearer {
            env_hint: Some("NVIDIA_API_KEY"),
        },
        default_models: NVIDIA_NIM_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "kimi-api",
        display_name: "Kimi (Moonshot)",
        kind: ProviderKind::Api,
        default_base_url: "https://api.moonshot.ai/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("MOONSHOT_API_KEY"),
        },
        default_models: KIMI_API_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "gemini-api",
        display_name: "Gemini (Google API)",
        kind: ProviderKind::Api,
        // OpenAI-compat shim for Google's Generative Language API.
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        auth: AuthSpec::Bearer {
            env_hint: Some("GEMINI_API_KEY"),
        },
        default_models: GEMINI_API_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "perplexity",
        display_name: "Perplexity",
        kind: ProviderKind::Api,
        default_base_url: "https://api.perplexity.ai",
        auth: AuthSpec::Bearer {
            env_hint: Some("PERPLEXITY_API_KEY"),
        },
        default_models: PERPLEXITY_MODELS,
        extras: ProviderExtras {
            citations: true,
            search_results: true,
            supports_streaming: true,
            dynamic_models: false,
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "openrouter",
        display_name: "OpenRouter",
        kind: ProviderKind::Api,
        // OpenAI-compatible aggregator. The "/v1" suffix means the shared
        // `openai_compat` bridge's URL builder appends "/chat/completions"
        // directly (no extra "/v1" injected), giving the correct
        // https://openrouter.ai/api/v1/chat/completions.
        default_base_url: "https://openrouter.ai/api/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("OPENROUTER_API_KEY"),
        },
        // Curated fallback only — the live picker discovers the full
        // catalog via routers::providers::list_provider_models.
        default_models: OPENROUTER_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        // Cloudflare Workers AI via its OpenAI-compatible endpoint
        // (`/accounts/{account_id}/ai/v1`). The base URL is a TEMPLATE —
        // `{account_id}` is substituted at dispatch from
        // `ProvidersConfig.cloudflare_account_id` (see routers/chat.rs
        // `cloudflare_base_url_from_cfg`, added in a later task), mirroring
        // the Ollama base-URL override. Auth is a guided broad API token
        // (Workers AI + AI Gateway + Workers Scripts), stored in the OS
        // keychain.
        id: "cloudflare-workers-ai",
        display_name: "Cloudflare Workers AI",
        kind: ProviderKind::Api,
        default_base_url: "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1",
        auth: AuthSpec::Bearer {
            env_hint: Some("CLOUDFLARE_API_TOKEN"),
        },
        default_models: CLOUDFLARE_WORKERS_AI_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    ProviderSpec {
        id: "ollama",
        display_name: "Ollama",
        kind: ProviderKind::LocalHttp,
        default_base_url: "http://localhost:11434",
        auth: AuthSpec::None,
        // Models are fetched live via `/api/tags`; the empty curated list
        // tells the renderer to skip the checkbox grid.
        default_models: &[],
        extras: ProviderExtras {
            dynamic_models: true,
            supports_streaming: true,
            citations: false,
            search_results: false,
        },
        bin: "ollama",
        auth_indicators: OLLAMA_CLI_INDICATORS,
        install_hint: "Install Ollama from https://ollama.com/download",
        install_hints: Some(InstallHints {
            windows: "winget install Ollama.Ollama",
            macos: "brew install --cask ollama",
            linux: "curl -fsSL https://ollama.com/install.sh | sh",
        }),
        login_hint: "",
    },
    ProviderSpec {
        // Ollama Cloud — hosted Ollama at https://ollama.com, same /api/* surface
        // as a local daemon but auth-gated. Sibling to `ollama` (local), mirroring
        // the catalog's anthropic/claude-code, kimi-api/kimi access-method split.
        // Models are listed live via GET /api/tags (see discover_ollama_cloud_models).
        id: "ollama-cloud",
        display_name: "Ollama Cloud",
        kind: ProviderKind::Api,
        default_base_url: "https://ollama.com",
        auth: AuthSpec::Bearer {
            env_hint: Some("OLLAMA_API_KEY"),
        },
        default_models: OLLAMA_CLOUD_MODELS,
        extras: ProviderExtras {
            dynamic_models: true,
            supports_streaming: true,
            citations: false,
            search_results: false,
        },
        bin: "",
        auth_indicators: &[],
        install_hint: "",
        install_hints: None,
        login_hint: "",
    },
    // ── CLI agents ────
    ProviderSpec {
        // Provider id is "claude-code"; the spawned binary stays "claude"
        // (see `bin` below) — the npm package `@anthropic-ai/claude-code`
        // installs the executable as `claude`.
        id: "claude-code",
        display_name: "Claude Code",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "claude",
        auth_indicators: CLAUDE_INDICATORS,
        install_hint: "npm install -g @anthropic-ai/claude-code",
        install_hints: None,
        // `claude login` is not a command: it starts a session with the
        // prompt "login" (verified on Claude Code 2.1).
        login_hint: "claude auth login",
    },
    ProviderSpec {
        id: "codex-cli",
        display_name: "Codex CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "codex",
        auth_indicators: CODEX_INDICATORS,
        install_hint: "npm install -g @openai/codex",
        install_hints: None,
        login_hint: "codex login",
    },
    ProviderSpec {
        id: "kimi-code",
        display_name: "Kimi Code",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "kimi",
        auth_indicators: KIMI_CLI_INDICATORS,
        install_hint: "npm install -g @moonshot-ai/kimi-code",
        install_hints: None,
        login_hint: "kimi login",
    },
    // OpenCode — driven over ACP (`opencode acp`). Models are sourced live
    // from the ACP session (no curated catalog list), so `default_models` is
    // empty like the other CLI agents.
    ProviderSpec {
        id: "opencode",
        display_name: "OpenCode",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "opencode",
        auth_indicators: OPENCODE_CLI_INDICATORS,
        install_hint: "npm install -g opencode-ai",
        install_hints: None,
        login_hint: "opencode auth login",
    },
    ProviderSpec {
        id: "github-copilot",
        display_name: "GitHub Copilot CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: GITHUB_COPILOT_MODELS,
        extras: ProviderExtras::DEFAULT,
        bin: "copilot",
        auth_indicators: GITHUB_COPILOT_INDICATORS,
        // `@github/copilot` ships on npm and installs the same way on every
        // OS — the cross-platform `npm install -g` is what the onboarding /
        // Settings Install button runs (see shell_install_provider), so we
        // leave `install_hints` None and let the single hint apply everywhere.
        install_hint: "npm install -g @github/copilot",
        install_hints: None,
        login_hint: "copilot login",
    },
    // Cursor — driven over ACP (`cursor-agent acp`). Models are sourced live
    // from the ACP session (same as OpenCode), so `default_models` is empty.
    // The installer ships a shell script (no npm) and writes the binary
    // off-PATH on Windows, so install uses per-OS `install_hints` and detection
    // uses the custom `ScanProbe::CursorCli` (see routers/providers.rs).
    ProviderSpec {
        id: "cursor-cli",
        display_name: "Cursor CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "cursor-agent",
        auth_indicators: CURSOR_CLI_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "irm 'https://cursor.com/install?win32=true' | iex",
            macos: "curl https://cursor.com/install -fsS | bash",
            linux: "curl https://cursor.com/install -fsS | bash",
        }),
        login_hint: "cursor-agent login",
    },
    // Grok Build — xAI's ACP agent (`grok`). Auth is out-of-band: the bridge
    // injects `XAI_API_KEY` into the subprocess env (so `AuthSpec::None` here,
    // with an `EnvVar` auth indicator). Reuses the curated `GROK_MODELS` list
    // (shared with the Grok HTTP provider) so the picker isn't empty.
    ProviderSpec {
        id: "grok-build",
        display_name: "Grok Build",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: GROK_MODELS,
        extras: ProviderExtras::DEFAULT,
        bin: "grok",
        auth_indicators: GROK_CLI_INDICATORS,
        install_hint: "curl -fsSL https://x.ai/cli/install.sh | bash",
        install_hints: Some(InstallHints {
            windows: "irm https://x.ai/cli/install.ps1 | iex",
            macos: "curl -fsSL https://x.ai/cli/install.sh | bash",
            linux: "curl -fsSL https://x.ai/cli/install.sh | bash",
        }),
        // The actual login command (device-OAuth flow). Must be a tokenizable
        // command, not prose: the Settings login PTY and the in-chat
        // login-recovery flow both spawn `login_hint` verbatim.
        login_hint: "grok login",
    },
    // Hermes Agent — Nous Research's self-improving agent, driven over ACP
    // (`hermes acp`). A meta-provider: the model is whatever the user
    // configured inside Hermes (`hermes model`), so no key is stored and the
    // model list is sourced live from the ACP session (like OpenCode/Cursor).
    ProviderSpec {
        id: "hermes-agent",
        display_name: "Hermes Agent",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "hermes",
        auth_indicators: HERMES_CLI_INDICATORS,
        // Official installers per hermes-agent.nousresearch.com/docs (the
        // short branded URLs redirect to the current scripts). `curl|bash`
        // on Unix, `irm|iex` on Windows — same per-OS shape the Install
        // button runs in shell_install_provider.
        install_hint: "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
        install_hints: Some(InstallHints {
            windows: "iex (irm https://hermes-agent.nousresearch.com/install.ps1)",
            macos: "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
            linux: "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
        }),
        login_hint: "hermes model",
    },
    // Antigravity ships a Go binary outside npm (curl/irm installer), so
    // `install_hint` stays empty and the per-OS `install_hints` carry the
    // real commands. The shell IPC layer branches on this when wiring the
    // Install button.
    ProviderSpec {
        id: "antigravity-cli",
        display_name: "Antigravity CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "agy",
        auth_indicators: AGY_CLI_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "irm https://antigravity.google/cli/install.ps1 | iex",
            macos: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            linux: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        }),
        login_hint: "agy",
    },
    // Antigravity SDK — second face of the same engine, driven from a
    // Python sidecar that wraps `google-antigravity`. Same kind (`Cli`)
    // as the agy CLI so it lands in Settings → Agents next to its
    // sibling, but `bin: "python3"` because the actual binary we spawn
    // is a Python interpreter that loads the SDK; and `auth: ApiKey`
    // because the SDK requires `GEMINI_API_KEY` (no OAuth). The
    // renderer special-cases this id to render a key-input panel inside
    // the AgentCard.
    ProviderSpec {
        id: "antigravity-sdk",
        display_name: "Antigravity SDK",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::ApiKey {
            header: "x-goog-api-key",
            env_hint: Some("GEMINI_API_KEY"),
        },
        // Curated model lineup driven by the SDK's `LocalAgentConfig(
        // model=...)` parameter. Each picker entry maps 1:1 to the
        // base model id the SDK accepts; the `-medium`/`-high`/etc
        // suffix encodes the thinking level (stripped server-side by
        // the sidecar before construction).
        default_models: ANTIGRAVITY_SDK_MODELS,
        extras: ProviderExtras {
            supports_streaming: true,
            ..ProviderExtras::DEFAULT
        },
        bin: "python3",
        auth_indicators: ANTIGRAVITY_SDK_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "pip install google-antigravity",
            macos: "pip3 install google-antigravity",
            linux: "pip3 install google-antigravity",
        }),
        login_hint: "Set GEMINI_API_KEY (Google AI Studio → Get API key)",
    },
    // ─── Agents added 2026-11-30 ─────────────────────────────────────
    // Each speaks ACP, driven by the generic `bridges::acp_agent` (Pi by its
    // own RPC driver, `bridges::pi`). Models come live from the agent.
    ProviderSpec {
        id: "kilo-cli",
        display_name: "Kilo CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "kilo",
        auth_indicators: KILO_CLI_INDICATORS,
        install_hint: "npm install -g @kilocode/cli",
        install_hints: None,
        login_hint: "kilo auth login",
    },
    ProviderSpec {
        id: "cline-cli",
        display_name: "Cline",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "cline",
        auth_indicators: CLINE_CLI_INDICATORS,
        install_hint: "npm install -g cline",
        install_hints: None,
        login_hint: "cline auth",
    },
    // Qwen Code needs Node 22 from npm; its own installer brings a runtime.
    ProviderSpec {
        id: "qwen-code",
        display_name: "Qwen Code",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "qwen",
        auth_indicators: QWEN_CODE_INDICATORS,
        install_hint: "npm install -g @qwen-code/qwen-code@latest",
        install_hints: None,
        login_hint: "qwen",
    },
    // `CONFIGURE=false` keeps Goose's installer from opening `goose
    // configure` in a terminal Fleetify can't show.
    ProviderSpec {
        id: "goose",
        display_name: "Goose",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "goose",
        auth_indicators: GOOSE_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "$env:CONFIGURE='false'; irm https://raw.githubusercontent.com/aaif-goose/goose/main/download_cli.ps1 | iex",
            macos: "curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | CONFIGURE=false bash",
            linux: "curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | CONFIGURE=false bash",
        }),
        login_hint: "goose configure",
    },
    ProviderSpec {
        id: "kiro-cli",
        display_name: "Kiro CLI",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "kiro-cli",
        auth_indicators: KIRO_CLI_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "irm 'https://cli.kiro.dev/install.ps1' | iex",
            macos: "curl -fsSL https://cli.kiro.dev/install | bash",
            linux: "curl -fsSL https://cli.kiro.dev/install | bash",
        }),
        login_hint: "kiro-cli login",
    },
    ProviderSpec {
        id: "oh-my-pi",
        display_name: "oh-my-pi",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "omp",
        auth_indicators: OH_MY_PI_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "irm https://omp.sh/install.ps1 | iex",
            macos: "curl -fsSL https://omp.sh/install | sh",
            linux: "curl -fsSL https://omp.sh/install | sh",
        }),
        login_hint: "omp login",
    },
    // Pi installs from npm (Node 22.19+); `--ignore-scripts` is its documented
    // form. Its own installer asks questions on the terminal.
    ProviderSpec {
        id: "pi-agent",
        display_name: "Pi",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "pi",
        auth_indicators: PI_AGENT_INDICATORS,
        install_hint: "npm install -g --ignore-scripts @earendil-works/pi-coding-agent",
        install_hints: None,
        login_hint: "pi",
    },
    // OpenClaw is a self-hosted assistant gateway; its ACP mode talks to the
    // Gateway daemon that `openclaw onboard --install-daemon` sets up. It
    // needs Node 24.16+ (or 26.1+): on macOS/Linux the rootless
    // `install-cli.sh` puts a private Node and the CLI under `~/.openclaw`
    // (no sudo, no onboarding), where `install.sh` would upgrade the system
    // Node through sudo, which an unattended install can't answer.
    ProviderSpec {
        id: "openclaw",
        display_name: "OpenClaw",
        kind: ProviderKind::Cli,
        default_base_url: "",
        auth: AuthSpec::None,
        default_models: &[],
        extras: ProviderExtras::DEFAULT,
        bin: "openclaw",
        auth_indicators: OPENCLAW_INDICATORS,
        install_hint: "",
        install_hints: Some(InstallHints {
            windows: "& ([scriptblock]::Create((iwr -useb https://openclaw.ai/install.ps1))) -NoOnboard",
            macos: "curl -fsSL --proto '=https' --tlsv1.2 https://openclaw.ai/install-cli.sh | bash",
            linux: "curl -fsSL --proto '=https' --tlsv1.2 https://openclaw.ai/install-cli.sh | bash",
        }),
        login_hint: "openclaw onboard --install-daemon",
    },
];

impl ProviderExtras {
    /// Default extras with every flag off. Used as `..ProviderExtras::DEFAULT`
    /// in struct expressions so a single line can flip one capability without
    /// re-listing the others.
    pub const DEFAULT: ProviderExtras = ProviderExtras {
        citations: false,
        search_results: false,
        dynamic_models: false,
        supports_streaming: false,
    };
}

/// Parse a human context-window label ("1M", "200K", "128K", "256K") into a
/// token count. Returns None for an unparseable label.
pub fn parse_context_window(label: &str) -> Option<u32> {
    let s = label.trim();
    let (num, mult): (&str, u64) = if let Some(n) = s.strip_suffix(['M', 'm']) {
        (n, 1_000_000)
    } else if let Some(n) = s.strip_suffix(['K', 'k']) {
        (n, 1_000)
    } else {
        (s, 1)
    };
    let v: f64 = num.trim().parse().ok()?;
    if v < 0.0 {
        return None;
    }
    u32::try_from((v * mult as f64) as u64).ok()
}

/// Numeric context window (tokens) for a model id, resolved from the catalog's
/// display labels. The CLI providers carry empty `default_models`, but their
/// model ids match entries in the API providers' arrays, so a flat scan across
/// every provider's models resolves them. None when the id isn't cataloged.
pub fn context_window_tokens(model_id: &str) -> Option<u32> {
    CATALOG
        .iter()
        .flat_map(|p| p.default_models.iter())
        .find(|m| m.id == model_id)
        .and_then(|m| m.context_window)
        .and_then(parse_context_window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_context_window_handles_k_and_m() {
        assert_eq!(parse_context_window("1M"), Some(1_000_000));
        assert_eq!(parse_context_window("200K"), Some(200_000));
        assert_eq!(parse_context_window("128K"), Some(128_000));
        assert_eq!(parse_context_window("400K"), Some(400_000));
        assert_eq!(parse_context_window(" 1M "), Some(1_000_000));
        assert_eq!(parse_context_window("nonsense"), None);
    }

    #[test]
    fn context_window_tokens_resolves_known_models() {
        // A cataloged model resolves to a positive window (claude-opus-4-8 is
        // "200K" today); claude-sonnet-4-6 exercises the "1M" parse path; a
        // fake id resolves to None.
        assert!(context_window_tokens("claude-opus-4-8").is_some_and(|w| w > 0));
        assert_eq!(context_window_tokens("claude-sonnet-4-6"), Some(1_000_000));
        assert!(context_window_tokens("does-not-exist-xyz-000").is_none());
    }

    #[test]
    fn catalog_ids_are_unique() {
        let mut ids: Vec<&str> = CATALOG.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        let count_before = ids.len();
        ids.dedup();
        assert_eq!(
            ids.len(),
            count_before,
            "duplicate provider id in CATALOG (after dedup: {ids:?})",
        );
    }

    #[test]
    fn catalog_has_expected_split() {
        let api = CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::Api))
            .count();
        let local = CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::LocalHttp))
            .count();
        let cli = CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::Cli))
            .count();
        // 11 cloud HTTP providers (OpenAI, Anthropic, DeepSeek, Grok, NVIDIA NIM,
        // Kimi, Gemini API, Perplexity, OpenRouter, Cloudflare Workers AI, Ollama
        // Cloud) + 1 local (ollama) + 18 CLI agents (Claude, Codex, Kimi, OpenCode,
        // GitHub Copilot, Cursor, Grok Build, Antigravity CLI, Antigravity SDK,
        // Hermes, Kilo, Cline, Qwen Code, Goose, Kiro, oh-my-pi, Pi, OpenClaw).
        // If you intentionally added/removed a provider, update these constants
        // with the catalog.
        assert_eq!(api, 11, "expected 11 Api providers, got {api}");
        assert_eq!(local, 1, "expected 1 LocalHttp provider, got {local}");
        assert_eq!(cli, 18, "expected 18 Cli agents, got {cli}");
    }

    #[test]
    fn ollama_cloud_in_catalog_is_api_bearer() {
        let p = CATALOG
            .iter()
            .find(|p| p.id == "ollama-cloud")
            .expect("ollama-cloud present");
        assert_eq!(p.display_name, "Ollama Cloud");
        assert!(matches!(p.kind, ProviderKind::Api));
        assert!(matches!(
            p.auth,
            AuthSpec::Bearer {
                env_hint: Some("OLLAMA_API_KEY")
            }
        ));
        assert_eq!(p.default_base_url, "https://ollama.com");
        assert!(p.extras.dynamic_models, "cloud list is fetched live");
        assert!(p.extras.supports_streaming);
    }

    #[test]
    fn ollama_and_cloud_are_distinct_ids() {
        let ids: Vec<_> = CATALOG.iter().map(|p| p.id).collect();
        assert!(ids.contains(&"ollama"));
        assert!(ids.contains(&"ollama-cloud"));
    }

    #[test]
    fn ollama_cloud_models_are_current_and_bare() {
        let p = CATALOG
            .iter()
            .find(|p| p.id == "ollama-cloud")
            .expect("ollama-cloud present");
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // Bare ids only. The website tags pages show a ":cloud" / "-cloud"
        // suffix, but the direct cloud API ({base}/v1/chat/completions) takes
        // the un-suffixed form — a suffixed id would 404. Guard against a
        // copy-paste of the website tag.
        for m in p.default_models {
            assert!(
                !m.id.contains(":cloud") && !m.id.ends_with("-cloud"),
                "ollama-cloud model id must be bare (no :cloud/-cloud), got {}",
                m.id
            );
        }
        // Representative sample of the current grid (ollama.com/search?c=cloud).
        for id in [
            "glm-5.2",
            "deepseek-v4-pro",
            "gemini-3-flash-preview",
            "minimax-m3",
            "gpt-oss:120b",
            "qwen3-coder:480b",
        ] {
            assert!(ids.contains(&id), "expected current cloud model {id}");
        }
        // Stale entries from the old curated list must be gone.
        assert!(
            !ids.contains(&"deepseek-v3.1:671b"),
            "stale cloud model deepseek-v3.1:671b should be removed"
        );
    }

    #[test]
    fn cursor_is_registered_cli_agent() {
        let c = CATALOG
            .iter()
            .find(|p| p.id == "cursor-cli")
            .expect("cursor in catalog");
        assert!(matches!(c.kind, ProviderKind::Cli));
        assert!(matches!(c.auth, AuthSpec::None));
        assert_eq!(c.bin, "cursor-agent");
        // Models are sourced live from the ACP session (like OpenCode).
        assert!(c.default_models.is_empty());
        // Sign-in detection (token expiry, not the cached `authInfo` profile)
        // is covered by the cursor tests in `cli_auth`.
        // Shell-installer agent: per-OS hints, empty universal hint.
        assert!(c.install_hint.is_empty() && c.install_hints.is_some());
    }

    #[test]
    fn cli_agents_carry_bin_and_install_hint() {
        for p in CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::Cli))
        {
            assert!(!p.bin.is_empty(), "{} has empty bin", p.id);
            // Either the universal `install_hint` (npm CLIs) or the per-OS
            // `install_hints` (shell-installer CLIs like agy) must be set —
            // the renderer needs at least one path to render the Install
            // button.
            assert!(
                !p.install_hint.is_empty() || p.install_hints.is_some(),
                "{} has no install_hint and no install_hints",
                p.id
            );
        }
    }

    #[test]
    fn api_providers_have_non_empty_curated_models() {
        // LocalHttp (ollama) is explicitly dynamic; all cloud Api providers
        // must ship a curated list so the picker has something to show at
        // first connect.
        for p in CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::Api))
        {
            assert!(
                !p.default_models.is_empty(),
                "{} has no default_models",
                p.id
            );
        }
    }

    #[test]
    fn antigravity_cli_and_sdk_are_distinct_siblings() {
        // Two halves of the same engine; same display family ("Antigravity"),
        // separate ids/auth/dispatch. The CLI keeps the picker collapsed to
        // "Auto" (server-side model pin); the SDK exposes a real picker
        // (per-turn LocalAgentConfig(model=...)).
        let cli = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
        let sdk = CATALOG.iter().find(|p| p.id == "antigravity-sdk").unwrap();
        assert!(matches!(cli.auth, AuthSpec::None));
        assert!(matches!(sdk.auth, AuthSpec::ApiKey { .. }));
        assert!(cli.default_models.is_empty());
        assert!(!sdk.default_models.is_empty());
        assert_eq!(cli.bin, "agy");
        assert_eq!(sdk.bin, "python3");
    }

    #[test]
    fn perplexity_has_citation_extras() {
        let perplexity = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        assert!(perplexity.extras.citations);
        assert!(perplexity.extras.search_results);
    }

    #[test]
    fn ollama_has_dynamic_models_flag() {
        let ollama = CATALOG.iter().find(|p| p.id == "ollama").unwrap();
        assert!(ollama.extras.dynamic_models);
        assert!(ollama.default_models.is_empty());
    }

    #[test]
    fn catalog_serializes_to_json_round_trip() {
        // The renderer reads this via `GET /providers/catalog` — make sure
        // the static catalog can actually be JSON-serialized without panic.
        let s = serde_json::to_string(CATALOG).expect("serialize");
        assert!(s.contains("\"openai\""));
        assert!(s.contains("\"perplexity\""));
        assert!(s.contains("\"claude-code\""));
    }

    #[test]
    fn perplexity_has_two_groups() {
        let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        let groups: std::collections::HashSet<&str> =
            p.default_models.iter().filter_map(|m| m.group).collect();
        assert_eq!(groups.len(), 2);
        assert!(groups.contains("Sonar API"));
        assert!(groups.contains("Agent API"));
        // Every Perplexity model must carry a group label — no flat fallback.
        assert!(p.default_models.iter().all(|m| m.group.is_some()));
    }

    #[test]
    fn perplexity_agent_models_carry_endpoint() {
        let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        for m in p.default_models.iter() {
            match m.group {
                Some("Agent API") => {
                    let ep = m.endpoint.expect("Agent API model needs an endpoint");
                    assert!(
                        ep.ends_with("/v1/agent"),
                        "Agent endpoint should point at /v1/agent, got {ep}",
                    );
                }
                Some("Sonar API") => {
                    assert!(
                        m.endpoint.is_none(),
                        "Sonar models fall back to default_base_url",
                    );
                }
                _ => panic!("unexpected group: {:?}", m.group),
            }
        }
    }

    #[test]
    fn perplexity_exposes_anthropic_and_google_via_agent_group() {
        let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        let agent_ids: Vec<&str> = p
            .default_models
            .iter()
            .filter(|m| m.group == Some("Agent API"))
            .map(|m| m.id)
            .collect();
        // Spot-check that the marketplace is wired up.
        assert!(agent_ids
            .iter()
            .any(|id| id.starts_with("anthropic/claude-")));
        assert!(agent_ids.iter().any(|id| id.starts_with("google/gemini-")));
        assert!(agent_ids.iter().any(|id| id.starts_with("xai/grok-")));
        assert!(agent_ids.iter().any(|id| id.starts_with("openai/gpt-")));
    }

    #[test]
    fn provider_spec_carries_optional_install_hints() {
        let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
        // OpenAI is HTTP-only; no install command applies. Keep None.
        assert!(p.install_hints.is_none());
    }

    #[test]
    fn openai_lineup_is_2026_flagship_only() {
        let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // Retired / fabricated ids must never appear.
        for retired in [
            "gpt-3.5-turbo",
            "gpt-4-turbo",
            "gpt-4o",
            "gpt-4o-mini",
            "o3",
            "o3-mini",
            "o4-mini",
            "gpt-5.5-pro",   // not in live docs
            "gpt-5.3-codex", // not in live docs
            "gpt-5-nano",    // not confirmed
        ] {
            assert!(
                !ids.contains(&retired),
                "retired/fabricated model still in catalog: {retired}"
            );
        }
        // Verified 2026 lineup (developers.openai.com 2026-05-25).
        for current in [
            "gpt-5.5",
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5",
            "gpt-5-mini",
            "gpt-4.1",
        ] {
            assert!(ids.contains(&current), "missing 2026 model: {current}");
        }
    }

    /// OpenRouter's baked list is only the offline fallback, but a session
    /// with no model heals to its first entry, so every entry must be one
    /// OpenRouter still serves.
    #[test]
    fn openrouter_fallback_drops_models_openrouter_no_longer_serves() {
        let p = CATALOG.iter().find(|p| p.id == "openrouter").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // Gone from openrouter.ai/api/v1/models on 2026-12-01: a turn on
        // anthropic/claude-sonnet-4 got 404 "no provider serves this model".
        for retired in [
            "anthropic/claude-sonnet-4",
            "anthropic/claude-opus-4",
            "openai/o1",
            "deepseek/deepseek-r1",
        ] {
            assert!(
                !ids.contains(&retired),
                "OpenRouter no longer serves {retired}"
            );
        }
        assert_eq!(ids.first(), Some(&"anthropic/claude-sonnet-4.6"));
    }

    #[test]
    fn deepseek_lineup_drops_chat_and_reasoner_for_v4() {
        let p = CATALOG.iter().find(|p| p.id == "deepseek").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // api-docs.deepseek.com/quick_start/pricing (2026-05-25): exactly 2 models.
        for retired in [
            "deepseek-chat",
            "deepseek-reasoner",
            "deepseek-coder",
            "deepseek-v3.1", // never appeared in live docs
            "deepseek-r1",   // deprecated — use deepseek-v4-flash thinking mode
        ] {
            assert!(!ids.contains(&retired), "retired DeepSeek model: {retired}");
        }
        assert!(ids.contains(&"deepseek-v4-pro"));
        assert!(ids.contains(&"deepseek-v4-flash"));
        assert_eq!(ids.len(), 2, "DeepSeek docs list exactly 2 models");
    }

    #[test]
    fn grok_lineup_current() {
        let p = CATALOG.iter().find(|p| p.id == "grok").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // Stale / alias ids must not appear (grok-3* retired; grok-4.1-fast is an
        // alias of grok-4.3; grok-code-fast-1 retired → grok-build-0.1).
        for stale in ["grok-3", "grok-3-mini", "grok-4.1-fast", "grok-code-fast-1"] {
            assert!(
                !ids.contains(&stale),
                "stale/alias Grok id in catalog: {stale}"
            );
        }
        // Current baked fallback lineup (live /v1/models + remote catalog override this).
        for cur in [
            "grok-4.3",
            "grok-4.20-0309-reasoning",
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-multi-agent-0309",
            "grok-build-0.1",
        ] {
            assert!(ids.contains(&cur), "missing Grok model: {cur}");
        }
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn kimi_api_lineup_is_k2_6_and_k2_5() {
        let p = CATALOG.iter().find(|p| p.id == "kimi-api").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // platform.kimi.ai/docs/models (2026-05-25): Multi-modal table = k2.6, k2.5.
        // kimi-k2.6-thinking / kimi-k2.6-agent are NOT valid model IDs.
        for invalid in [
            "moonshot-v1-128k",
            "moonshot-v1-32k",
            "kimi-k2-0905",
            "kimi-k2.6-thinking", // thinking is a mode, not a model id
            "kimi-k2.6-agent",    // agent is a capability, not a model id
        ] {
            assert!(
                !ids.contains(&invalid),
                "invalid/stale Kimi model id: {invalid}"
            );
        }
        assert!(ids.contains(&"kimi-k2.6"));
        assert!(ids.contains(&"kimi-k2.5"));
    }

    #[test]
    fn gemini_api_lineup_contains_verified_ids() {
        let p = CATALOG.iter().find(|p| p.id == "gemini-api").unwrap();
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        // IDs that were speculative/fake and must not be present.
        for removed in ["gemini-3.1-pro", "gemini-3-flash", "gemini-omni"] {
            assert!(
                !ids.contains(&removed),
                "stale/fake Gemini model id: {removed}"
            );
        }
        // IDs verified against ai.google.dev/gemini-api/docs/models (2026-05-25).
        assert!(ids.contains(&"gemini-3.5-flash"));
        assert!(ids.contains(&"gemini-3.1-pro-preview"));
        assert!(ids.contains(&"gemini-3-flash-preview"));
        assert!(ids.contains(&"gemini-3.1-flash-lite"));
        assert!(ids.contains(&"gemini-2.5-pro"));
        assert!(ids.contains(&"gemini-2.5-flash"));
        assert!(ids.contains(&"gemini-2.5-flash-lite"));
    }

    #[test]
    fn no_model_carries_legacy_note() {
        // The "Legacy" badge is gone — every entry kept in the 2026 catalog
        // is current.
        for p in CATALOG.iter() {
            for m in p.default_models.iter() {
                assert_ne!(
                    m.note,
                    Some("Legacy"),
                    "model {} on provider {} still flagged Legacy",
                    m.id,
                    p.id
                );
            }
        }
    }

    #[test]
    fn ollama_has_per_os_install_hints() {
        let p = CATALOG.iter().find(|p| p.id == "ollama").unwrap();
        let h = p
            .install_hints
            .as_ref()
            .expect("ollama needs install_hints");
        assert!(h.windows.contains("winget") || h.windows.contains("Ollama"));
        assert!(h.macos.contains("brew") || h.macos.contains("ollama"));
        assert!(h.linux.contains("curl") && h.linux.contains("install.sh"));
    }

    #[test]
    fn npm_cli_agents_have_no_per_os_overrides() {
        // `npm install -g` is portable, so CLIs that ship as npm packages
        // leave `install_hints` None and rely on the single `install_hint`.
        // Antigravity is the exception — its installer is a per-OS shell
        // script (curl/irm), so it populates `install_hints` instead. See
        // `agy_has_per_os_install_hints` below for that side of the contract.
        const NPM_CLI_IDS: &[&str] = &[
            "claude-code",
            "codex-cli",
            "kimi-code",
            "kilo-cli",
            "cline-cli",
            "qwen-code",
            "pi-agent",
        ];
        for p in CATALOG
            .iter()
            .filter(|p| matches!(p.kind, ProviderKind::Cli))
            .filter(|p| NPM_CLI_IDS.contains(&p.id))
        {
            assert!(
                p.install_hints.is_none(),
                "{} (npm-installed) should leave install_hints None",
                p.id,
            );
        }
    }

    #[test]
    fn antigravity_sdk_has_api_key_auth_and_pip_install_hints() {
        let p = CATALOG.iter().find(|p| p.id == "antigravity-sdk").unwrap();
        // SDK lives in Settings → Agents (kind: Cli) but auths via API
        // key — distinct from the agy CLI sibling which uses OAuth.
        assert!(matches!(p.kind, ProviderKind::Cli));
        assert!(
            matches!(
                p.auth,
                AuthSpec::ApiKey {
                    env_hint: Some("GEMINI_API_KEY"),
                    ..
                }
            ),
            "SDK must declare GEMINI_API_KEY as the env_hint for its ApiKey auth",
        );
        let h = p
            .install_hints
            .as_ref()
            .expect("antigravity-sdk needs per-OS install_hints");
        // Pip command on every platform — only the binary name (pip vs
        // pip3) differs between Windows and macOS/Linux.
        assert!(h.windows.contains("pip install google-antigravity"));
        assert!(h.macos.contains("pip3 install google-antigravity"));
        assert!(h.linux.contains("pip3 install google-antigravity"));
        // SDK ships a real curated picker list — unlike the agy CLI
        // which collapses to a single "Auto" entry because print mode
        // can't accept a model override.
        assert!(
            !p.default_models.is_empty(),
            "SDK picker should expose per-(model × effort) entries"
        );
        assert!(
            p.default_models.iter().any(|m| m.id.starts_with("gemini-")),
            "SDK lineup includes Gemini variants"
        );
        assert!(
            p.default_models.iter().any(|m| m.id.starts_with("claude-")),
            "SDK lineup includes Claude variants"
        );
    }

    #[test]
    fn agy_has_per_os_install_hints() {
        let p = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
        let h = p
            .install_hints
            .as_ref()
            .expect("agy needs per-OS install_hints");
        assert!(h.windows.contains("irm") && h.windows.contains("antigravity.google"));
        assert!(h.macos.contains("curl") && h.macos.contains("install.sh"));
        assert!(h.linux.contains("curl") && h.linux.contains("install.sh"));
        // `install_hint` stays empty so the install IPC doesn't fall
        // back to an npm command for agy.
        assert!(p.install_hint.is_empty());
    }

    #[test]
    fn every_model_declares_supports_effort_flag() {
        // Schema check: the field must exist and be set on every catalog
        // entry. Per-provider value tables are asserted in Task 2.
        for provider in CATALOG {
            for model in provider.default_models {
                let _ = model.supports_effort;
            }
        }
    }

    #[test]
    fn openai_reasoning_models_support_effort() {
        let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // All GPT-5.x and GPT-5 variants carry a reasoning lever per docs.
        for id in [
            "gpt-5.5",
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5",
            "gpt-5-mini",
        ] {
            assert!(by_id(id).supports_effort, "{id} should support effort");
        }
        // gpt-4.1 is explicitly non-reasoning per docs ("Smartest non-reasoning model").
        assert!(!by_id("gpt-4.1").supports_effort);
    }

    #[test]
    fn deepseek_reasoning_models_support_effort() {
        let p = CATALOG.iter().find(|p| p.id == "deepseek").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // Both V4 models support thinking (non-thinking + thinking modes per docs).
        for id in ["deepseek-v4-pro", "deepseek-v4-flash"] {
            assert!(by_id(id).supports_effort, "{id} should support effort");
        }
    }

    #[test]
    fn grok_reasoning_models_support_effort() {
        let p = CATALOG.iter().find(|p| p.id == "grok").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        assert!(by_id("grok-4.3").supports_effort);
        assert!(by_id("grok-4.20-0309-reasoning").supports_effort);
        assert!(by_id("grok-4.20-multi-agent-0309").supports_effort);
        assert!(!by_id("grok-4.20-0309-non-reasoning").supports_effort);
        assert!(!by_id("grok-build-0.1").supports_effort);
    }

    #[test]
    fn gemini_api_reasoning_models_support_effort() {
        let p = CATALOG.iter().find(|p| p.id == "gemini-api").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // All Gemini 3.x + 2.5 Pro/Flash support Thinking per docs.
        for id in [
            "gemini-3.5-flash",
            "gemini-3.1-pro-preview",
            "gemini-3-flash-preview",
            "gemini-3.1-flash-lite",
            "gemini-2.5-pro",
            "gemini-2.5-flash",
        ] {
            assert!(by_id(id).supports_effort, "{id} should support effort");
        }
        // Flash-Lite 2.5 is the budget tier — no reasoning lever exposed.
        assert!(!by_id("gemini-2.5-flash-lite").supports_effort);
    }

    #[test]
    fn kimi_api_models_support_effort() {
        let p = CATALOG.iter().find(|p| p.id == "kimi-api").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // Both kimi-k2.6 and kimi-k2.5 support thinking + non-thinking modes.
        assert!(by_id("kimi-k2.6").supports_effort);
        assert!(by_id("kimi-k2.5").supports_effort);
    }

    #[test]
    fn perplexity_sonar_reasoning_supports_effort() {
        let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        assert!(by_id("sonar-reasoning-pro").supports_effort);
        assert!(by_id("sonar-deep-research").supports_effort);
        assert!(!by_id("sonar").supports_effort);
        assert!(!by_id("sonar-pro").supports_effort);
    }

    #[test]
    fn perplexity_agent_marketplace_inherits_effort_support() {
        let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // Verified against docs.perplexity.ai/docs/agent-api/models (2026-05-25).
        // Reasoning-capable Agent API entries:
        for id in [
            "anthropic/claude-opus-4-7",
            "anthropic/claude-opus-4-6",
            "anthropic/claude-opus-4-5",
            "anthropic/claude-sonnet-4-6",
            "anthropic/claude-sonnet-4-5",
            "openai/gpt-5.5",
            "openai/gpt-5.4",
            "openai/gpt-5.4-mini",
            "openai/gpt-5",
            "google/gemini-3.5-flash",
            "google/gemini-3.1-pro-preview",
            "xai/grok-4.3",
            "xai/grok-4.20-reasoning",
        ] {
            assert!(
                by_id(id).supports_effort,
                "{id} (Agent API) should support effort"
            );
        }
        // Non-reasoning Agent API entries:
        for id in [
            "anthropic/claude-haiku-4-5",
            "google/gemini-3.1-flash-lite",
            "google/gemini-3-flash-preview",
        ] {
            assert!(
                !by_id(id).supports_effort,
                "{id} (Agent API) should NOT support effort"
            );
        }
    }

    #[test]
    fn nvidia_nim_reasoning_subset_supports_effort() {
        let p = CATALOG.iter().find(|p| p.id == "nvidia-nim").unwrap();
        let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
        // Verified against build.nvidia.com (2026-05-25).
        // Reasoning-capable NIM entries:
        for id in [
            "moonshotai/kimi-k2.6",
            "openai/gpt-oss-120b",
            "nvidia/nemotron-3-super-120b-a12b",
        ] {
            assert!(by_id(id).supports_effort, "{id} should support effort");
        }
        // Non-reasoning entries (Llama 4 Maverick / GLM / MiniMax / Mistral / OSS-20B) stay false.
        for id in [
            "meta/llama-4-maverick-17b-128e-instruct",
            "z-ai/glm-5.1",
            "minimaxai/minimax-m2.7",
            "mistralai/mistral-nemotron",
            "openai/gpt-oss-20b",
        ] {
            assert!(!by_id(id).supports_effort, "{id} should NOT support effort");
        }
        // Stale ids must not be present.
        let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
        for gone in [
            "meta/llama-4-405b-instruct", // 404 on build.nvidia.com
            "meta/llama-4-70b-instruct",  // 404 on build.nvidia.com
            "qwen/qwen3.5-coder-480b",    // 404 on build.nvidia.com
        ] {
            assert!(
                !ids.contains(&gone),
                "stale NIM model still in catalog: {gone}"
            );
        }
    }

    /// Exhaustive verified-id allowlist across every Api-kind slice.
    /// When you add or rename a model id, add it here AND update the research doc.
    /// Fails fast in CI so stale/fabricated ids are caught before release.
    #[test]
    fn no_stale_model_ids() {
        #[rustfmt::skip]
        const KNOWN_GOOD: &[&str] = &[
            // ── OpenAI (developers.openai.com 2026-05-25) ──────────────────
            "gpt-5.5",
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5",
            "gpt-5-mini",
            "gpt-4.1",
            // ── Anthropic Claude API (platform.claude.com OpenAI-compat 2026-05-30) ──
            "claude-opus-5-5", // Claude API model list + fleetifydev/models fb580a2, 2026-11-21
            "claude-opus-4-8",
            "claude-sonnet-4-6",
            "claude-haiku-4-5",
            // ── DeepSeek (api-docs.deepseek.com 2026-05-25) ────────────────
            "deepseek-v4-pro",
            "deepseek-v4-flash",
            // ── xAI Grok (docs.x.ai + live /v1/models, 2026-06-19) ─────────
            "grok-4.3",
            "grok-4.20-0309-reasoning",
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-multi-agent-0309",
            "grok-build-0.1",
            // ── NVIDIA NIM (build.nvidia.com 2026-05-25) ───────────────────
            "deepseek-ai/deepseek-v4-pro",
            "deepseek-ai/deepseek-v4-flash",
            "moonshotai/kimi-k2.6",
            "openai/gpt-oss-120b",
            "openai/gpt-oss-20b",
            "nvidia/nemotron-3-super-120b-a12b",
            "meta/llama-4-maverick-17b-128e-instruct",
            "z-ai/glm-5.1",
            "minimaxai/minimax-m2.7",
            "mistralai/mistral-nemotron",
            // ── Kimi (platform.kimi.ai 2026-05-25) ────────────────────────
            "kimi-k2.6",
            "kimi-k2.5",
            // ── Gemini API (ai.google.dev 2026-05-25) ─────────────────────
            "gemini-3.5-flash",
            "gemini-3.1-pro-preview",
            "gemini-3-flash-preview",
            "gemini-3.1-flash-lite",
            "gemini-2.5-pro",
            "gemini-2.5-flash",
            "gemini-2.5-flash-lite",
            // ── Perplexity Sonar (docs.perplexity.ai 2026-05-25) ──────────
            "sonar",
            "sonar-pro",
            "sonar-reasoning-pro",
            "sonar-deep-research",
            // ── Perplexity Agent (docs.perplexity.ai/docs/agent-api 2026-05-25)
            "anthropic/claude-opus-4-7",
            "anthropic/claude-opus-4-6",
            "anthropic/claude-opus-4-5",
            "anthropic/claude-sonnet-4-6",
            "anthropic/claude-sonnet-4-5",
            "anthropic/claude-haiku-4-5",
            "openai/gpt-5.5",
            "openai/gpt-5.4",
            "openai/gpt-5.4-mini",
            "openai/gpt-5",
            "google/gemini-3.5-flash",
            "google/gemini-3.1-pro-preview",
            "google/gemini-3.1-flash-lite",
            "google/gemini-3-flash-preview",
            "xai/grok-4.3",
            "xai/grok-4.20-reasoning",
            // ── Cloudflare Workers AI (verified live against /ai/v1, 2026-06-01) ──
            "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
            "@cf/meta/llama-4-scout-17b-16e-instruct",
            "@cf/openai/gpt-oss-120b",
            "@cf/openai/gpt-oss-20b",
            "@cf/qwen/qwen3-30b-a3b-fp8",
            "@cf/mistralai/mistral-small-3.1-24b-instruct",
            "@cf/nvidia/nemotron-3-120b-a12b",
            "@cf/moonshotai/kimi-k2.6",
            "@cf/zai-org/glm-4.7-flash",
            "@cf/google/gemma-4-26b-a4b-it",
            "@cf/ibm-granite/granite-4.0-h-micro",
            "@cf/deepseek-ai/deepseek-r1-distill-qwen-32b",
            "@cf/qwen/qwq-32b",
            "@cf/qwen/qwen2.5-coder-32b-instruct",
            "@cf/meta/llama-3.2-3b-instruct",
            "@cf/meta/llama-3.2-1b-instruct",
            "@cf/meta/llama-3.1-8b-instruct-fp8",
            "@cf/aisingapore/gemma-sea-lion-v4-27b-it",
        ];
        let catalog_ids: Vec<&str> = CATALOG
            .iter()
            .filter(|s| matches!(s.kind, ProviderKind::Api))
            // OpenRouter and Ollama Cloud are live aggregators: their real catalogs
            // are discovered at runtime (routers::providers::list_provider_models /
            // discover_ollama_cloud_models) and the static default_models are only a
            // loose pre-discovery fallback — so they're intentionally exempt from this
            // doc-pinned known-good check.
            .filter(|s| s.id != "openrouter" && s.id != "ollama-cloud")
            .flat_map(|s| s.default_models.iter().map(|m| m.id))
            .collect();
        for id in catalog_ids {
            assert!(
                KNOWN_GOOD.contains(&id),
                "catalog ships {id} but it's not in the verified known-good list — \
                 refresh research docs + this test together"
            );
        }
    }

    #[test]
    fn agy_display_name_says_cli() {
        let p = CATALOG
            .iter()
            .find(|p| p.id == "antigravity-cli")
            .expect("agy in catalog");
        assert_eq!(
            p.display_name, "Antigravity CLI",
            "tile must say 'Antigravity CLI' so users can distinguish from the SDK sibling"
        );
    }

    #[test]
    fn auth_indicator_config_file_serde() {
        let v = AuthIndicator::ConfigFile {
            env: "CODEX_HOME",
            env_subdir: "",
            home_dir: ".codex",
            file: "auth.json",
            field: Some("tokens"),
        };
        let j = serde_json::to_value(v).unwrap();
        assert_eq!(j["kind"], "config_file");
        assert_eq!(j["env"], "CODEX_HOME");
        assert_eq!(j["home_dir"], ".codex");
        assert_eq!(j["file"], "auth.json");
        assert_eq!(j["field"], "tokens");
    }

    /// Usage artifacts are not logins: a signed-out `claude -p` run creates
    /// `projects/` and `sessions/`, and the old indicators read that as
    /// "signed in".
    #[test]
    fn claude_indicators_are_credentials_not_usage_artifacts() {
        let c = CATALOG.iter().find(|p| p.id == "claude-code").unwrap();
        for ind in c.auth_indicators {
            if let AuthIndicator::HomeDir { path } = ind {
                panic!("claude-code must not treat {path} as a login");
            }
        }
        assert_eq!(c.login_hint, "claude auth login");
    }

    /// The Antigravity CLI's access token expires hourly and is refreshed, so
    /// the indicators must not depend on an expiry date.
    #[test]
    fn agy_auth_reads_the_os_credential_store() {
        let a = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
        assert!(a.auth_indicators.iter().any(|i| matches!(
            i,
            AuthIndicator::OsCredential {
                service: "gemini",
                user: "antigravity"
            }
        )));
    }
}
