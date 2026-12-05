//! Signing in: the login commands Fleetify runs for the user, and saving
//! a Hermes provider key.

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
/// interactive menu, and its non-interactive `hermes auth add <provider>
/// --api-key <key>` takes the key on its command line, so Fleetify writes
/// the key to Hermes' `.env` itself ([`save_hermes_key`]); the argv here
/// only names the program. Every browser login here opens the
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

/// The variable Hermes reads `provider`'s key from, for the providers in
/// [`HERMES_KEY_PROVIDERS`]: the first name Hermes checks for each (the
/// catalog's `HERMES_PROVIDER_KEYS` lists every name it accepts).
pub fn hermes_key_var(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "openrouter" => "OPENROUTER_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        "openai-api" => "OPENAI_API_KEY",
        "deepseek" => "DEEPSEEK_API_KEY",
        "xai" => "XAI_API_KEY",
        "zai" => "GLM_API_KEY",
        "kimi-coding" => "KIMI_API_KEY",
        "nvidia" => "NVIDIA_API_KEY",
        "huggingface" => "HF_TOKEN",
        _ => return None,
    })
}

/// Why [`save_hermes_key`] didn't save a key.
#[derive(Debug, PartialEq, Eq)]
pub enum HermesKeyError {
    /// Not a provider Fleetify offers, or no key.
    BadProvider,
    /// The key has a character outside ASCII letters, digits and
    /// `. _ ~ + / = : -`.
    BadKey,
    /// Hermes' `.env` couldn't be read or written.
    Io(String),
}

/// Save `key` for Hermes provider `provider` in Hermes' `.env`, the file
/// `hermes model` keeps keys in and Hermes loads them from (under
/// `$HERMES_HOME`, else Hermes' home dir in `ctx`'s home): the file the
/// sign-in check reads. The variable's line is replaced, or added; every
/// other line stays. The file is this user's only (0600) and replaced in
/// one step. Only keys made of ASCII letters, digits and `. _ ~ + / = : -`
/// are written. Returns the file.
///
/// Hermes' own non-interactive form, `hermes auth add <provider> --api-key
/// <key>`, takes the key on its command line, which every local user can
/// read while it runs; whether it would read the key from stdin or the
/// environment instead couldn't be checked. Writing the file Hermes reads
/// keeps the key off every command line.
pub fn save_hermes_key(
    ctx: &AuthCtx,
    provider: &str,
    key: &str,
) -> Result<PathBuf, HermesKeyError> {
    let key = key.trim();
    let var = hermes_key_var(provider).ok_or(HermesKeyError::BadProvider)?;
    if key.is_empty() {
        return Err(HermesKeyError::BadProvider);
    }
    if !key.chars().all(is_key_char) {
        return Err(HermesKeyError::BadKey);
    }
    let path = hermes_env_file(ctx)
        .ok_or_else(|| HermesKeyError::Io("Hermes' key file isn't known".into()))?;
    let io = |e: std::io::Error| HermesKeyError::Io(e.to_string());
    if let Some(dir) = path.parent() {
        create_private_dir(dir).map_err(io)?;
    }
    let existing = crate::services::fs::atomic_file::read_existing(&path).map_err(io)?;
    let body = set_dotenv_var(existing.as_deref().unwrap_or(""), var, key);
    crate::services::fs::atomic_file::write(
        &path,
        body.as_bytes(),
        crate::services::fs::atomic_file::Access::Private,
    )
    .map_err(io)?;
    Ok(path)
}

/// What a provider key is made of: ASCII letters and digits and
/// `. _ ~ + / = : -`. Nothing a `.env` line would read differently (quotes,
/// `#`, `$`, spaces, backslashes) or that a key never holds.
fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '=' | ':' | '-')
}

/// Hermes' `.env` for `ctx`: the file its provider-key indicator reads.
fn hermes_env_file(ctx: &AuthCtx) -> Option<PathBuf> {
    crate::providers::find_agent("hermes-agent")?
        .auth_indicators
        .iter()
        .find_map(|ind| match ind {
            AuthIndicator::ProviderKey { .. } => super::refusals::indicator_file(ctx, ind),
            _ => None,
        })
}

/// `dir` and its missing parents, new ones this user's only (0700 on Unix).
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// `text` (a `.env` file) with `name` set to `value`: each line assigning
/// `name` (`export` or not) replaced, or one appended. Ends in a newline.
fn set_dotenv_var(text: &str, name: &str, value: &str) -> String {
    let assigns = |line: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim() == name)
    };
    let assignment = format!("{name}={value}");
    let mut found = false;
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines() {
        if assigns(line) {
            found = true;
            out.push(&assignment);
        } else {
            out.push(line);
        }
    }
    if !found {
        out.push(&assignment);
    }
    let mut body = out.join("\n");
    body.push('\n');
    body
}
