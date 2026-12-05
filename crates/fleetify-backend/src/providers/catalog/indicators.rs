//! What each CLI agent signs in with, as the catalog's `auth_indicators`.

use super::types::AuthIndicator;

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
pub(super) const CLAUDE_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const CODEX_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const KIMI_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const OPENCODE_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const HERMES_HOME_DIR: &str = ".hermes";
#[cfg(windows)]
pub(super) const HERMES_HOME_DIR: &str = "AppData/Local/hermes";

/// The provider keys Hermes resolves a model with (its `hermes_cli/auth.py`
/// registry, 2026-11-28). Tool keys such as `FIRECRAWL_API_KEY` are left out:
/// they don't configure a model.
pub(super) const HERMES_PROVIDER_KEYS: &[&str] = &[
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
pub(super) const HERMES_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const CURSOR_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const CURSOR_TOKEN_MIN_TTL_SECS: u64 = 300;

#[cfg(windows)]
pub(super) const CURSOR_TOKENS: AuthIndicator = AuthIndicator::JwtInFile {
    env: "APPDATA",
    env_subdir: "Cursor",
    home_dir: "AppData/Roaming/Cursor",
    file: "auth.json",
    field: "accessToken",
    with: &["refreshToken"],
    min_ttl_secs: CURSOR_TOKEN_MIN_TTL_SECS,
};

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) const CURSOR_TOKENS: AuthIndicator = AuthIndicator::JwtInFile {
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
pub(super) const CURSOR_TOKENS: AuthIndicator = AuthIndicator::OsCredential {
    service: "cursor-access-token",
    user: "cursor-user",
};

// Grok Build: `grok login` (browser or device OAuth) stores the session in
// `$GROK_HOME` (else `~/.grok`) `/auth.json`, and `grok logout` clears it. An
// xAI API key also works: from the environment, or the key the user saved in
// Fleetify, which the bridge injects as `XAI_API_KEY`.
pub(super) const GROK_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const AGY_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const ANTIGRAVITY_SDK_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const OLLAMA_CLI_INDICATORS: &[AuthIndicator] = &[];

// ─── GitHub Copilot CLI ──────────────────────────────────────────────────

// Copilot looks for credentials in this order: `COPILOT_GITHUB_TOKEN`,
// `GH_TOKEN`, `GITHUB_TOKEN`, the token `copilot login` stored (OS keychain,
// service `copilot-cli`, or plaintext), then the GitHub CLI's login. A stored
// login is listed in `config.json` (`$COPILOT_HOME`, else `~/.copilot`), which
// logout empties; the file itself exists after any run. Current builds write
// `loggedInUsers` under a `//` comment header, older ones `logged_in_users`.
// The GitHub CLI fallback is `gh`'s `hosts.yml` (`cli_auth` checks it).
pub(super) const GITHUB_COPILOT_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const KILO_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const CLINE_CLI_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const QWEN_CODE_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ConfigFile {
    env: "QWEN_HOME",
    env_subdir: "",
    home_dir: ".qwen",
    file: "settings.json",
    field: Some("security.auth.selectedType"),
}];

/// Goose's config dir when `GOOSE_PATH_ROOT` isn't set.
#[cfg(not(windows))]
pub(super) const GOOSE_CONFIG_DIR: &str = ".config/goose";
#[cfg(windows)]
pub(super) const GOOSE_CONFIG_DIR: &str = "AppData/Roaming/Block/goose/config";

// Goose is set up once `goose configure` picks a provider: `active_provider`
// in `config.yaml` (older builds: `GOOSE_PROVIDER`), or `GOOSE_PROVIDER` in
// the environment. Its keys live in the OS keyring, which isn't read.
pub(super) const GOOSE_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const KIRO_CLI_INDICATORS: &[AuthIndicator] = &[AuthIndicator::EnvVar {
    name: "KIRO_API_KEY",
}];

/// Provider keys the multi-provider agents (Pi, oh-my-pi, OpenClaw) read from
/// the environment.
pub(super) const COMMON_PROVIDER_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "OPENROUTER_API_KEY",
];

// oh-my-pi answers `omp models --json` (`cli_auth::status_probe_for`): the
// models it can use. Its store is an (optionally encrypted) SQLite file, so
// the fallback is a provider key in the environment or its `.env`.
pub(super) const OH_MY_PI_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ProviderKey {
    env: "",
    home_dir: ".omp/agent",
    file: ".env",
    names: COMMON_PROVIDER_KEYS,
}];

// Pi keeps its logins and saved keys in `auth.json` (`$PI_CODING_AGENT_DIR`,
// else `~/.pi/agent`); provider keys in the environment work too.
pub(super) const PI_AGENT_INDICATORS: &[AuthIndicator] = &[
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
pub(super) const OPENCLAW_INDICATORS: &[AuthIndicator] = &[AuthIndicator::ProviderKey {
    env: "OPENCLAW_STATE_DIR",
    home_dir: ".openclaw",
    file: ".env",
    names: COMMON_PROVIDER_KEYS,
}];
