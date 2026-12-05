//! The catalog's types: what a provider, a model and a sign-in look like.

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
