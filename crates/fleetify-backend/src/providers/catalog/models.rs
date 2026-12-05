//! The model lists the catalog entries point at: the HTTP providers' and
//! those of the agents with a fixed lineup.

use super::types::ModelSpec;

// ─── HTTP providers ──────────────────────────────────────────────────────

// Verified against developers.openai.com/api/docs/models (2026-05-25).
// gpt-5.5 / gpt-5.4 / gpt-5.4-mini confirmed on models page with context windows.
// gpt-5.4-nano referenced in docs text + Perplexity Agent pricing table.
// gpt-5 / gpt-5-mini confirmed via Perplexity Agent docs (openai.com hrefs).
// Dropped: gpt-5.5-pro, gpt-5.3-codex (not in any live docs), gpt-5-nano (not confirmed).
pub(super) const OPENAI_MODELS: &[ModelSpec] = &[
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
// that Auto routing dispatches a Not Diamond pick on, so Auto's Anthropic-API
// fallback runs the exact model it routed.
pub(super) const ANTHROPIC_API_MODELS: &[ModelSpec] = &[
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
pub(super) const DEEPSEEK_MODELS: &[ModelSpec] = &[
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
pub(super) const GROK_MODELS: &[ModelSpec] = &[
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
pub(super) const NVIDIA_NIM_MODELS: &[ModelSpec] = &[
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
pub(super) const KIMI_API_MODELS: &[ModelSpec] = &[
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
pub(super) const ANTIGRAVITY_SDK_MODELS: &[ModelSpec] = &[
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

pub(super) const GEMINI_API_MODELS: &[ModelSpec] = &[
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

pub(super) const PERPLEXITY_AGENT_EP: &str = "https://api.perplexity.ai/v1/agent";

// Verified against docs.perplexity.ai/docs/sonar/models and
// docs.perplexity.ai/docs/agent-api/models (2026-05-25).
// Sonar 4-model lineup unchanged.
// Agent API: added claude-opus-4-5, claude-sonnet-4-5, openai/gpt-5.4,
//   google/gemini-3.1-flash-lite, google/gemini-3-flash-preview.
pub(super) const PERPLEXITY_MODELS: &[ModelSpec] = &[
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

pub(super) const GITHUB_COPILOT_MODELS: &[ModelSpec] = &[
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
pub(super) const OPENROUTER_MODELS: &[ModelSpec] = &[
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
pub(super) const CLOUDFLARE_WORKERS_AI_MODELS: &[ModelSpec] = &[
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
pub(super) const OLLAMA_CLOUD_MODELS: &[ModelSpec] = &[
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
