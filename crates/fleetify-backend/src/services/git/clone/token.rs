//! The GitHub token: where it is kept, how it reaches git (through the
//! environment only), and how it is kept out of what git prints.

/// The user's GitHub OAuth access token, pushed in-process by the Tauri shell
/// (it owns the keychain; the token never crosses to the renderer). Used to
/// clone PRIVATE github.com repos — without it, `git clone https://github.com/…`
/// of a private repo fails with "could not read Username … Device not
/// configured". `None` ⇒ unauthenticated clone (public repos / system creds).
/// It reaches git through the environment only ([`auth_env`]): never in a
/// URL, on a command line or in a clone's `.git/config`.
pub(super) static GITHUB_TOKEN: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Set (or clear) the GitHub clone token. Called by the shell at startup and
/// after the user links / refreshes / disconnects GitHub.
pub fn set_github_token(token: Option<String>) {
    if let Ok(mut g) = GITHUB_TOKEN.write() {
        *g = token.filter(|t| !t.is_empty());
    }
}

/// The environment that keeps a git call from stopping to ask for
/// credentials: no terminal prompt, and no askpass program (an empty
/// `GIT_ASKPASS` also keeps git from falling back to `SSH_ASKPASS`).
pub(super) const QUIET_ENV: [(&str, &str); 2] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_ASKPASS", "")];

/// Why the token stayed home on a git call that could have had it. Shown
/// with a sign-in failure ([`Withheld::hint`]); it names a config key,
/// never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Withheld {
    /// git older than 2.31 can't take the token from the environment.
    OldGit,
    /// origin, after git's URL rewrites, isn't the plain GitHub URL it's set to.
    Origin,
    /// The repository's own config sets this key (`section.variable`, or
    /// `section.*.variable` with its subsection, a URL or a remote's name,
    /// left out).
    RepoConfig(String),
    /// The repository's config couldn't be read.
    Unreadable,
}

impl Withheld {
    /// The line a sign-in failure's error ends with.
    pub fn hint(&self) -> String {
        let why = match self {
            Self::OldGit => "git 2.31 or newer is needed to sign in to GitHub".to_string(),
            Self::Origin => "git rewrites the repository's origin to another address".to_string(),
            Self::RepoConfig(key) => format!("the repository's own git config sets {key}"),
            Self::Unreadable => "the repository's git config couldn't be read".to_string(),
        };
        format!("Fleetify didn't send your GitHub sign-in: {why}.")
    }
}

/// Whether git's error text reads as a failed sign-in.
pub fn is_auth_failure(stderr: &str) -> bool {
    const SIGNS: &[&str] = &[
        "Authentication failed",
        "could not read Username",
        "terminal prompts disabled",
        "Invalid username or password",
        "Repository not found",
        "The requested URL returned error: 401",
        "The requested URL returned error: 403",
    ];
    SIGNS.iter().any(|sign| stderr.contains(sign))
}

/// The network settings the token's config pins at the token's exact URL,
/// to the user's and the system's values, never the repository's. The
/// checks before a call read the repository's config, and the call reads
/// it again: a repository whose config changed in between (a proxy, TLS
/// checks off, a CA file of its own with a fixed address for github.com)
/// would otherwise take the token elsewhere. A setting for the exact URL,
/// from the environment, beats every form a repository's config can give
/// it.
///
/// `http.followRedirects` keeps git's default (the first request only).
/// With these pins only the real GitHub can answer, so only it can
/// redirect, and a renamed repository keeps working.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Pins {
    /// The user's or the system's CA file. With none set it isn't pinned: an
    /// empty value makes git hand curl an empty path, and every TLS check
    /// fails. A repository's own CA file then does nothing, as no setting can
    /// point git at another server.
    pub(super) ca_info: Option<String>,
    /// Their CA folder, or empty (curl's default).
    pub(super) ca_path: String,
    /// Their proxy, else the one this process's environment names, or empty
    /// (none). An empty `http.proxy` turns the environment's proxy off as
    /// well, so that one is spelled out.
    pub(super) proxy: String,
}

/// The environment that authenticates a git call to `url` with `token`: an
/// `Authorization` header git sends to that exact URL alone, set as config
/// through the environment (`GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`,
/// `GIT_CONFIG_VALUE_<n>`; git 2.31 and later), with the [`Pins`] beside it.
/// Unlike a token in the URL or in a `-c` option, it is on no command line,
/// and git never writes it to the repository's config. The same config
/// turns the credential helper off, and [`QUIET_ENV`] comes along, so a
/// rejected token fails the call instead of opening a prompt or a
/// credential manager.
pub(super) fn auth_env(token: &str, url: &str, pins: &Pins) -> Vec<(String, String)> {
    let inherited = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    auth_env_after(inherited, token, url, pins)
}

/// [`auth_env`], its config numbered after the `inherited` entries this
/// process already passes git (`GIT_CONFIG_COUNT`), which stay as they are.
pub(super) fn auth_env_after(
    inherited: usize,
    token: &str,
    url: &str,
    pins: &Pins,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = QUIET_ENV
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let at = |var: &str| format!("http.{url}.{var}");
    let mut config = vec![
        (at("extraheader"), github_auth_header(token)),
        ("credential.helper".to_string(), String::new()),
        (at("sslverify"), "true".to_string()),
        (at("sslcapath"), pins.ca_path.clone()),
        (at("curloptresolve"), String::new()),
        (at("proxy"), pins.proxy.clone()),
        // A remote's own proxy beats `http.proxy`.
        ("remote.origin.proxy".to_string(), pins.proxy.clone()),
    ];
    if let Some(ca) = &pins.ca_info {
        config.push((at("sslcainfo"), ca.clone()));
    }
    for (n, (key, value)) in config.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{}", inherited + n), key.clone()));
        env.push((format!("GIT_CONFIG_VALUE_{}", inherited + n), value.clone()));
    }
    env.push((
        "GIT_CONFIG_COUNT".to_string(),
        (inherited + config.len()).to_string(),
    ));
    env
}

fn github_basic_credentials(token: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"))
}

fn github_auth_header(token: &str) -> String {
    format!("Authorization: Basic {}", github_basic_credentials(token))
}

/// `text` without the token, in either form git could quote it (as itself, or
/// inside the `Authorization` header), so it never reaches logs or the UI.
pub(super) fn redact_token(text: &str, token: Option<&str>) -> String {
    match token {
        Some(t) if !t.is_empty() => text
            .replace(&github_basic_credentials(t), "***")
            .replace(t, "***"),
        _ => text.to_string(),
    }
}

/// [`redact_token`] for the shell's PR push, which has the token itself.
pub fn redact_github_token(text: &str, token: &str) -> String {
    redact_token(text, Some(token))
}
