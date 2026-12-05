//! The catalog itself: one entry per API provider and CLI agent.

use super::indicators::*;
use super::models::*;
use super::types::*;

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
