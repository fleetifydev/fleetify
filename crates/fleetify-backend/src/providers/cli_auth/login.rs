//! Signing in: the login commands Fleetify runs for the user, and the
//! Hermes key-saving argv.

use super::*;

/// How Fleetify signs an agent in. Nothing here shows a terminal: the
/// login runs out of sight and the provider's card shows what the user
/// needs (a link, a device code, a field for a pasted code, a key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    /// The agent's own login command. It opens the browser itself and
    /// finishes on its own (a localhost callback or a device code); its
    /// output carries the sign-in URL, a device code, or a prompt for a code
    /// the browser hands back, which the card answers through stdin.
    Browser,
    /// The user pastes an API key (the Antigravity SDK's Gemini key).
    ApiKey,
    /// The user picks one of the agent's providers and pastes its key
    /// (Hermes: `hermes auth add <provider> --api-key <key>`, see
    /// [`HERMES_KEY_PROVIDERS`]).
    ProviderKey,
    /// The agent signs in only inside its own full-screen terminal UI (Qwen
    /// Code's `/auth`, `goose configure`, `openclaw onboard`, Pi's and
    /// oh-my-pi's `/login`), which Fleetify can't drive out of sight: the
    /// card shows the command to run in a terminal and checks again when
    /// the window regains focus.
    Command,
}

/// The command Fleetify runs to sign an agent in. `argv[0]` is the agent's
/// own binary name, which [`resolve_bin`] turns into a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginSpec {
    pub kind: LoginKind,
    pub argv: &'static [&'static str],
    /// Run it in a hidden pseudo-terminal: the agent prints its sign-in
    /// prompt only to a terminal (agy writes nothing to a pipe).
    pub tty: bool,
}

/// How to sign `id` in; `None` when it needs no sign-in (OpenCode runs its
/// free models without one). Verified against each CLI (2026-11-28/29):
/// `claude login` is not a command (`claude auth login` is); Grok's device
/// flow prints a URL and code; `agy` has no login subcommand, but a print
/// run prints its Google sign-in URL, waits 60 s for the browser callback,
/// and otherwise asks for the authorization code ("Or, paste the
/// authorization code here and press Enter:"); Hermes' `hermes model` is an
/// interactive menu, while `hermes auth add <provider> --api-key` is its
/// documented non-interactive path. Every browser login here opens the
/// sign-in page itself (agy too, in its terminal; checked 2026-11-29).
pub fn login_spec(id: &str) -> Option<LoginSpec> {
    let (kind, argv, tty): (LoginKind, &'static [&'static str], bool) = match id {
        "claude-code" => (LoginKind::Browser, &["claude", "auth", "login"], false),
        "codex-cli" => (LoginKind::Browser, &["codex", "login"], false),
        "kimi-code" => (LoginKind::Browser, &["kimi", "login"], false),
        "github-copilot" => (LoginKind::Browser, &["copilot", "login"], false),
        "cursor-cli" => (LoginKind::Browser, &["cursor-agent", "login"], false),
        "grok-build" => (
            LoginKind::Browser,
            &["grok", "login", "--device-auth"],
            false,
        ),
        // Signed in, the prompt would run; the card stops the process as
        // soon as the login lands, so it never gets that far.
        "antigravity-cli" => (
            LoginKind::Browser,
            &[
                "agy",
                "-p",
                "Reply with the single word OK.",
                "--print-timeout",
                "3m",
            ],
            true,
        ),
        "hermes-agent" => (LoginKind::ProviderKey, &["hermes", "auth", "add"], false),
        "antigravity-sdk" => (LoginKind::ApiKey, &[], false),
        // Kilo's device flow: prints "Go to: <url>" and "enter code: <code>",
        // opens the browser, polls. Optional — Kilo runs free models without.
        "kilo-cli" => (
            LoginKind::Browser,
            &["kilo", "auth", "login", "--provider", "kilo"],
            false,
        ),
        // A Cline account: browser OAuth back to a 127.0.0.1 callback.
        "cline-cli" => (LoginKind::Browser, &["cline", "auth", "cline"], false),
        // Kiro's sign-in portal (app.kiro.dev) lets the user pick Builder ID,
        // Google, GitHub or Identity Center in the browser.
        "kiro-cli" => (LoginKind::Browser, &["kiro-cli", "login"], false),
        // These sign in only inside their own terminal UI (see
        // `LoginKind::Command`); the card shows the command.
        "qwen-code" => (LoginKind::Command, &["qwen"], false),
        "goose" => (LoginKind::Command, &["goose", "configure"], false),
        "oh-my-pi" => (LoginKind::Command, &["omp", "login"], false),
        "pi-agent" => (LoginKind::Command, &["pi"], false),
        "openclaw" => (
            LoginKind::Command,
            &["openclaw", "onboard", "--install-daemon"],
            false,
        ),
        _ => return None,
    };
    Some(LoginSpec { kind, argv, tty })
}

/// The Hermes providers Fleetify adds a key for (`id`, label): ids from
/// Hermes' provider registry (`hermes_cli/auth.py`, 2026-11-28) for
/// key-based providers. OAuth providers stay with `hermes model`.
pub const HERMES_KEY_PROVIDERS: &[(&str, &str)] = &[
    ("openrouter", "OpenRouter"),
    ("anthropic", "Anthropic"),
    ("openai-api", "OpenAI"),
    ("deepseek", "DeepSeek"),
    ("xai", "xAI"),
    ("zai", "Z.AI / GLM"),
    ("kimi-coding", "Kimi / Moonshot"),
    ("nvidia", "NVIDIA NIM"),
    ("huggingface", "Hugging Face"),
];

/// The argv that adds `key` for Hermes provider `provider`, or `None` when
/// the provider isn't one we offer. `hermes auth add` takes the key as an
/// argument (its documented non-interactive form); the process lives for
/// a moment and is never logged.
pub fn hermes_key_argv(provider: &str, key: &str) -> Option<Vec<String>> {
    let key = key.trim();
    if key.is_empty() || !HERMES_KEY_PROVIDERS.iter().any(|(id, _)| *id == provider) {
        return None;
    }
    Some(vec![
        "auth".into(),
        "add".into(),
        provider.into(),
        "--api-key".into(),
        key.into(),
    ])
}
