//! Faithful port of `app/services/clone.py`. Clones a git URL under
//! `~/.fleetify/clones/<repo>/` (or fetches if already present) and
//! returns the absolute path + current branch. The session toolbar's
//! source picker calls this when the user pastes a git URL instead of
//! browsing for a local folder.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};

use regex::Regex;

#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error("{0}")]
    Failed(String),
}

fn clones_root() -> PathBuf {
    fleetify_core::fleetify_home().join("clones")
}

/// The base URL the GitHub token is for. A test context points at a local
/// server instead ([`CloneCtx::github`]).
const GITHUB_BASE: &str = "https://github.com/";

/// git 2.31 reads config from the environment (`GIT_CONFIG_COUNT`), the only
/// way the token reaches git.
const TOKEN_GIT: (u32, u32) = (2, 31);

/// git 2.36 has `fetch --refetch`, which turns a partial clone into a full one.
const REFETCH_GIT: (u32, u32) = (2, 36);

/// The user's GitHub OAuth access token, pushed in-process by the Tauri shell
/// (it owns the keychain; the token never crosses to the renderer). Used to
/// clone PRIVATE github.com repos — without it, `git clone https://github.com/…`
/// of a private repo fails with "could not read Username … Device not
/// configured". `None` ⇒ unauthenticated clone (public repos / system creds).
/// It reaches git through the environment only ([`auth_env`]): never in a
/// URL, on a command line or in a clone's `.git/config`.
static GITHUB_TOKEN: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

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
const QUIET_ENV: [(&str, &str); 2] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_ASKPASS", "")];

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
struct Pins {
    /// The user's or the system's CA file. With none set it isn't pinned: an
    /// empty value makes git hand curl an empty path, and every TLS check
    /// fails. A repository's own CA file then does nothing, as no setting can
    /// point git at another server.
    ca_info: Option<String>,
    /// Their CA folder, or empty (curl's default).
    ca_path: String,
    /// Their proxy, else the one this process's environment names, or empty
    /// (none). An empty `http.proxy` turns the environment's proxy off as
    /// well, so that one is spelled out.
    proxy: String,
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
fn auth_env(token: &str, url: &str, pins: &Pins) -> Vec<(String, String)> {
    let inherited = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    auth_env_after(inherited, token, url, pins)
}

/// [`auth_env`], its config numbered after the `inherited` entries this
/// process already passes git (`GIT_CONFIG_COUNT`), which stay as they are.
fn auth_env_after(inherited: usize, token: &str, url: &str, pins: &Pins) -> Vec<(String, String)> {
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
fn redact_token(text: &str, token: Option<&str>) -> String {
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

/// The keys that change where or how git connects, which a repository's
/// own config may not set for the token to go along: any `http.*` (a proxy,
/// TLS checks, certificates), any `url.*` (rewrites), and a remote's helper,
/// push URL or proxy.
const NETWORK_KEYS: &str = r"^(http\..*|url\..*|remote\..*\.(vcs|pushurl|proxy))$";

/// `key` as a [`Withheld::RepoConfig`] names it: its subsection, which can be
/// a URL, left out.
fn key_shape(key: &str) -> String {
    match (key.split_once('.'), key.rsplit_once('.')) {
        (Some((section, rest)), Some((_, var))) if rest.contains('.') => {
            format!("{section}.*.{var}")
        }
        _ => key.to_string(),
    }
}

/// How a git call here authenticates.
#[derive(Clone, Copy)]
enum Auth<'a> {
    /// As git does on its own: the user's credential helpers and prompts.
    Default,
    /// Without credentials, and without stopping to ask for any (no terminal
    /// prompt, no askpass program): a remote that wants them fails instead.
    Quiet,
    /// With the GitHub token, through the environment ([`auth_env`]), and,
    /// like `Quiet`, never stopping to ask.
    Token(&'a CloneAuth),
}

/// Where clones go, the GitHub token, and the environment every git call
/// here gets. The public functions use [`CloneCtx::current`]; tests point
/// one at a folder, a git config and a git server of their own.
struct CloneCtx {
    root: PathBuf,
    token: Option<String>,
    /// Added to every git call's environment. Empty outside tests.
    env: Vec<(OsString, OsString)>,
    /// The base URL the token is for: [`GITHUB_BASE`], or a test's server.
    github: String,
    /// git's version, when a test sets one; read from git otherwise.
    git_version: Option<(u32, u32)>,
}

impl CloneCtx {
    fn current() -> Self {
        Self {
            root: clones_root(),
            token: GITHUB_TOKEN.read().ok().and_then(|g| g.clone()),
            env: Vec::new(),
            github: GITHUB_BASE.to_string(),
            git_version: None,
        }
    }

    /// The token, when `url` is one it authenticates: a plain URL under
    /// [`CloneCtx::github`] that holds no credentials of its own.
    fn token_for(&self, url: &str) -> Option<&str> {
        let token = self.token.as_deref()?;
        let rest = url.strip_prefix(self.github.as_str())?;
        (!rest.is_empty() && !rest.contains('@')).then_some(token)
    }

    /// `url` without the token clones made before it moved to the
    /// environment stored in it: `https://x-access-token:<token>@github.com/<rest>`
    /// becomes `https://github.com/<rest>`. `None` for any other URL,
    /// credentials the user wrote into a URL themselves included.
    fn without_stored_token(&self, url: &str) -> Option<String> {
        let (scheme, host) = self.github.split_once("://")?;
        let rest = url.strip_prefix(&format!("{scheme}://x-access-token:"))?;
        let (token, path) = rest.split_once(&format!("@{host}"))?;
        if token.is_empty() || token.contains(['@', '/']) {
            return None;
        }
        Some(format!("{}{path}", self.github))
    }

    /// Whether git is `at_least` this version.
    async fn has_git(&self, at_least: (u32, u32)) -> bool {
        let version = match self.git_version {
            Some(version) => Some(version),
            None => {
                static VERSION: tokio::sync::OnceCell<Option<(u32, u32)>> =
                    tokio::sync::OnceCell::const_new();
                *VERSION
                    .get_or_init(|| async {
                        let call = fleetify_core::git::tokio_command(None, &["version"]).await;
                        let (rc, out, _) = run(call, 10).await;
                        if rc == 0 {
                            parse_git_version(&out)
                        } else {
                            None
                        }
                    })
                    .await
            }
        };
        version.is_some_and(|v| v >= at_least)
    }

    /// An empty folder of Fleetify's own, next to the clones root, to run git
    /// in when no repository may be involved (a clone, an `ls-remote`, a read
    /// of the user's config): started there, git finds no repository config
    /// to read, as `GIT_CEILING_DIRECTORIES` ([`CloneCtx::git_outside`])
    /// stops it from looking further up. Made private to this user, and
    /// refused when it is a symlink or holds a repository.
    fn scratch(&self) -> std::io::Result<PathBuf> {
        let parent = self.root.parent().unwrap_or(&self.root);
        let dir = parent.join("git-empty");
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(std::io::Error::other("git-empty isn't a plain folder")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(parent)?;
                #[cfg_attr(not(unix), allow(unused_mut))]
                let mut builder = std::fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.create(&dir)?;
            }
            Err(e) => return Err(e),
        }
        if dir.join(".git").exists() {
            return Err(std::io::Error::other("git-empty holds a repository"));
        }
        Ok(dir)
    }

    /// `git <args>`, in `cwd` when one is given, its output captured,
    /// authenticated as `auth` says.
    /// The command comes from the hardened builder (`fleetify_core::git`),
    /// so none of the commands a repository's config names run.
    async fn git(
        &self,
        args: &[&str],
        cwd: Option<&Path>,
        auth: Auth<'_>,
    ) -> std::io::Result<tokio::process::Command> {
        let mut cmd = fleetify_core::git::tokio_command(cwd, args).await?;
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        match auth {
            Auth::Default => {}
            Auth::Quiet => {
                cmd.envs(QUIET_ENV).stdin(Stdio::null());
            }
            Auth::Token(auth) => {
                cmd.envs(auth.env()).stdin(Stdio::null());
            }
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        Ok(cmd)
    }

    /// [`CloneCtx::git`] in [`CloneCtx::scratch`], for a call that must read
    /// no repository's config.
    async fn git_outside(
        &self,
        args: &[&str],
        auth: Auth<'_>,
    ) -> std::io::Result<tokio::process::Command> {
        let dir = self.scratch()?;
        let mut cmd = self.git(args, Some(&dir), auth).await?;
        if let Some(parent) = dir.parent() {
            cmd.env("GIT_CEILING_DIRECTORIES", parent);
        }
        Ok(cmd)
    }

    /// Whether git skips the system's config (`GIT_CONFIG_NOSYSTEM`), for
    /// this context's calls.
    fn no_system_config(&self) -> bool {
        let set = |v: &std::ffi::OsStr| !v.is_empty() && v != "0" && v != "false";
        match self.env.iter().find(|(k, _)| k == "GIT_CONFIG_NOSYSTEM") {
            Some((_, v)) => set(v),
            None => std::env::var_os("GIT_CONFIG_NOSYSTEM").is_some_and(|v| set(&v)),
        }
    }
}

/// `(major, minor)` of `git version`'s output: `git version 2.39.5 (Apple
/// Git-154)`, `git version 2.45.1.windows.1`.
fn parse_git_version(out: &str) -> Option<(u32, u32)> {
    let version = out.split_whitespace().nth(2)?;
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// The proxy this process's environment names for `url`, as git reads it.
fn env_proxy(url: &str) -> String {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let scheme = if url.starts_with("https:") {
        var("https_proxy").or_else(|| var("HTTPS_PROXY"))
    } else {
        var("http_proxy")
    };
    scheme
        .or_else(|| var("all_proxy"))
        .or_else(|| var("ALL_PROXY"))
        .unwrap_or_default()
}

/// The [`Pins`] for `url`, read from the user's (`--global`) and the
/// system's (`--system`) config only.
async fn pins_for(ctx: &CloneCtx, url: &str) -> Pins {
    let mut scopes = vec!["--global"];
    if !ctx.no_system_config() {
        scopes.insert(0, "--system");
    }
    let mut found: HashMap<String, String> = HashMap::new();
    for scope in scopes {
        let args = ["config", scope, "--get-urlmatch", "http", url];
        let (rc, out, _) = run(ctx.git_outside(&args, Auth::Default).await, 10).await;
        if rc != 0 {
            continue;
        }
        for line in out.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            found.insert(key.to_ascii_lowercase(), value.to_string());
        }
    }
    Pins {
        ca_info: found.remove("http.sslcainfo").filter(|v| !v.is_empty()),
        ca_path: found.remove("http.sslcapath").unwrap_or_default(),
        proxy: found.remove("http.proxy").unwrap_or_else(|| env_proxy(url)),
    }
}

/// The first of [`NETWORK_KEYS`] the repository at `path` sets in its own
/// config (scope `local`, or `worktree` for one of its worktrees), as an
/// `Err`; the user's and the system's config may set them.
async fn repo_network_key(ctx: &CloneCtx, path: &Path) -> Result<(), Withheld> {
    let args = [
        "config",
        "--show-scope",
        "--name-only",
        "--get-regexp",
        NETWORK_KEYS,
    ];
    let (rc, listing, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    match rc {
        // No such key anywhere.
        1 => Ok(()),
        0 => {
            let repo_key = listing.lines().find_map(|line| {
                let (scope, key) = line.split_once('\t')?;
                matches!(scope, "local" | "worktree").then(|| key_shape(key))
            });
            match repo_key {
                Some(key) => Err(Withheld::RepoConfig(key)),
                None => Ok(()),
            }
        }
        _ => Err(Withheld::Unreadable),
    }
}

/// The token for a fresh clone or an `ls-remote` of `url` (no repository is
/// involved): `Ok(None)` when it isn't a URL the token is for.
async fn url_auth(ctx: &CloneCtx, url: &str) -> Result<Option<CloneAuth>, Withheld> {
    let Some(token) = ctx.token_for(url) else {
        return Ok(None);
    };
    if !ctx.has_git(TOKEN_GIT).await {
        return Err(Withheld::OldGit);
    }
    Ok(Some(CloneAuth {
        token: token.to_string(),
        url: url.to_string(),
        pins: pins_for(ctx, url).await,
    }))
}

/// The token for a network call in the repository at `path` (a clone, or
/// one of its worktrees): `Ok(None)` when origin isn't a GitHub URL or no
/// token is on file. The call runs in a folder other programs, agents
/// included, can write to, so the token goes only when origin, after every
/// URL rewrite git applies, is still that plain URL, and the repository's
/// own config sets none of [`NETWORK_KEYS`]; the header is for origin's
/// exact URL, pinned ([`Pins`]).
async fn repo_auth(ctx: &CloneCtx, path: &Path) -> Result<Option<CloneAuth>, Withheld> {
    let Some(token) = ctx.token.as_deref() else {
        return Ok(None);
    };
    let args = ["config", "--get", "remote.origin.url"];
    let (rc, stored, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    if rc != 0 || ctx.token_for(stored.trim()).is_none() {
        return Ok(None);
    }
    if !ctx.has_git(TOKEN_GIT).await {
        return Err(Withheld::OldGit);
    }
    repo_network_key(ctx, path).await?;
    let args = ["ls-remote", "--get-url", "origin"];
    let (rc, origin, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    let origin = origin.trim();
    if rc != 0 || origin != stored.trim() {
        return Err(Withheld::Origin);
    }
    Ok(Some(CloneAuth {
        token: token.to_string(),
        url: origin.to_string(),
        pins: pins_for(ctx, origin).await,
    }))
}

fn repo_name_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").expect("REPO_NAME_RE"))
}

/// One folder name of a clone's path, made from a piece of a URL: any
/// non-`[A-Za-z0-9._-]` char replaced with `-`, then leading dots and dashes
/// and trailing dashes dropped. `None` when nothing is left. So no part of a
/// URL becomes `.` or `..`, which would climb out of the clones root, or a
/// dot-leading name such as `.git`, which would put a clone inside another
/// clone's git folder.
fn folder_name(raw: &str) -> Option<String> {
    let safe = repo_name_re().replace_all(raw, "-");
    let trimmed = safe.trim_start_matches(['.', '-']).trim_end_matches('-');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Pull a sane folder name out of a git URL — last path segment with
/// `.git` stripped, then made a plain folder name ([`folder_name`]), or
/// `repo` when nothing usable is left.
pub fn repo_name_from_url(url: &str) -> String {
    let cleaned = url.trim().trim_end_matches('/');
    let cleaned = cleaned.strip_suffix(".git").unwrap_or(cleaned);
    let last = cleaned.rsplit(['/', ':']).next().unwrap_or("");
    folder_name(last).unwrap_or_else(|| "repo".to_string())
}

/// Run a git command, returning `(rc, stdout, stderr)`, or rc -1 when it
/// couldn't be built (its config couldn't be read), can't start or runs
/// past `timeout_secs`.
async fn run(
    cmd: std::io::Result<tokio::process::Command>,
    timeout_secs: u64,
) -> (i32, String, String) {
    let mut cmd = match cmd {
        Ok(cmd) => cmd,
        Err(e) => return (-1, String::new(), e.to_string()),
    };
    let output =
        tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), cmd.output()).await;
    match output {
        Err(_) => (-1, String::new(), "git command timed out".into()),
        Ok(Err(e)) => (-1, String::new(), e.to_string()),
        Ok(Ok(o)) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
            String::from_utf8_lossy(&o.stderr).trim().to_string(),
        ),
    }
}

/// Map a git URL to a stable, collision-free relative directory key
/// `<host>/<owner>/<repo>`. Falls back to the safe leaf name (via
/// `repo_name_from_url`) when host/owner can't be parsed, so the result
/// is never empty and never escapes the clones root: every part of it is a
/// plain folder name ([`folder_name`]), and parts with nothing usable left,
/// `.` and `..` among them, are dropped.
///
/// Without this, `repo_name_from_url`'s bare-leaf key collides whenever
/// two different repos share a leaf name (`team-a/api` vs `team-b/api`),
/// which — now that clones are reused across sessions — would silently
/// attach the second session to the first's unrelated clone.
pub fn clone_dir_key(url: &str) -> String {
    let raw = url.trim().trim_end_matches('/');
    let raw = raw.strip_suffix(".git").unwrap_or(raw);

    // Normalise the three common forms to "<host>/<path>":
    //   https://host/owner/repo  ·  ssh://git@host/owner/repo
    //   git@host:owner/repo  (scp-like)
    let host_and_path: Option<(String, String)> = if let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .or_else(|| raw.strip_prefix("ssh://"))
    {
        let rest = rest.rsplit('@').next().unwrap_or(rest); // drop user@
        let mut it = rest.splitn(2, '/');
        match (it.next(), it.next()) {
            (Some(h), Some(p)) if !h.is_empty() && !p.is_empty() => {
                Some((h.to_string(), p.to_string()))
            }
            _ => None,
        }
    } else if let Some(rest) = raw.split_once('@').map(|(_, r)| r) {
        // scp-like: git@host:owner/repo
        rest.split_once(':').and_then(|(h, p)| {
            if h.is_empty() || p.is_empty() {
                None
            } else {
                Some((h.to_string(), p.trim_start_matches('/').to_string()))
            }
        })
    } else {
        None
    };

    let Some((host, path)) = host_and_path else {
        return repo_name_from_url(url);
    };
    let safe_path: Vec<String> = path.split('/').filter_map(folder_name).collect();
    match folder_name(&host.to_ascii_lowercase()) {
        Some(safe_host) if !safe_path.is_empty() => {
            format!("{safe_host}/{}", safe_path.join("/"))
        }
        _ => repo_name_from_url(url),
    }
}

/// A remote URL as the user gave it, trimmed. One that starts with `-`
/// would reach git as an option rather than a repository, so it's refused
/// before git runs; every call also ends git's options with `--`.
fn remote_url(url: &str) -> Result<&str, CloneError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(CloneError::Failed("Empty URL".into()));
    }
    if url.starts_with('-') {
        return Err(CloneError::Failed(
            "A repository URL can't start with '-'".into(),
        ));
    }
    Ok(url)
}

/// `git clone`'s arguments: options, then `--`, then the URL and the folder.
/// `partial` leaves blobs out (`--filter=blob:none`) until they're needed.
fn clone_args<'a>(
    url: &'a str,
    branch: Option<&'a str>,
    path: &'a str,
    partial: bool,
) -> Vec<&'a str> {
    let mut args = vec!["-c", "credential.helper=", "clone"];
    if partial {
        args.push("--filter=blob:none");
    }
    if let Some(b) = branch {
        args.push("--branch");
        args.push(b);
    }
    args.extend(["--", url, path]);
    args
}

/// The folder for the clone keyed `key` ([`clone_dir_key`]) under `root`,
/// with the folders above it created. Refused unless every part of `key` is
/// a plain folder name, and unless every folder on the way that already
/// exists is a real folder: a symlink there, one a cloned repo carries for
/// example, could point anywhere. The clone's own folder is left for git to
/// make; one that exists must be a real folder too.
fn prepare_clone_path(root: &Path, key: &str) -> Result<PathBuf, CloneError> {
    let parts: Vec<&str> = key.split('/').collect();
    let plain =
        |part: &&str| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']);
    if !parts.iter().all(plain) {
        return Err(CloneError::Failed(format!(
            "Can't make a clone folder named {key:?}"
        )));
    }
    std::fs::create_dir_all(root)
        .map_err(|e| CloneError::Failed(format!("Can't create {}: {e}", root.to_string_lossy())))?;
    // The clones hold their remotes' URLs and whatever the repos carry.
    if let Err(e) =
        fleetify_core::private_fs::restrict_dir(root, fleetify_core::private_fs::Links::Skip)
    {
        tracing::warn!(target: "clone", root = %root.to_string_lossy(), "can't make the clones folder private: {e}");
    }
    let mut path = root.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(CloneError::Failed(format!(
                    "{} is a symlink, so no clone goes there",
                    path.to_string_lossy()
                )));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(CloneError::Failed(format!(
                    "{} is not a folder",
                    path.to_string_lossy()
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if i + 1 < parts.len() {
                    std::fs::create_dir(&path).map_err(|e| {
                        CloneError::Failed(format!("Can't create {}: {e}", path.to_string_lossy()))
                    })?;
                }
            }
            Err(e) => {
                return Err(CloneError::Failed(format!(
                    "Can't check {}: {e}",
                    path.to_string_lossy()
                )));
            }
        }
    }
    Ok(path)
}

/// What a clone folder holds for a URL ([`folder_holds`]).
#[derive(Debug, PartialEq, Eq)]
enum Holds {
    /// Nothing: no folder, or an empty one. Clone into it.
    Vacant,
    /// The URL's clone. Fetch in it.
    Clone,
    /// Something else: another repo, or a folder that isn't a repo's top.
    Other,
}

/// What `path` holds for `url`: nothing, its clone (the top of a repo whose
/// `origin` is `url`, however spelled), or something else.
async fn folder_holds(path: &Path, url: &str) -> Holds {
    match std::fs::read_dir(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Holds::Vacant,
        Ok(mut entries) => {
            if entries.next().is_none() {
                return Holds::Vacant;
            }
        }
        Err(_) => {}
    }
    let top_args = ["rev-parse", "--show-toplevel"];
    let (rc, top, _) = run(
        fleetify_core::git::tokio_command(Some(path), &top_args).await,
        30,
    )
    .await;
    let same_folder = rc == 0
        && fleetify_core::canonicalize_or_keep(Path::new(top.trim()))
            == fleetify_core::canonicalize_or_keep(path);
    if !same_folder {
        return Holds::Other;
    }
    let url_args = ["config", "--get", "remote.origin.url"];
    let (rc, origin, _) = run(
        fleetify_core::git::tokio_command(Some(path), &url_args).await,
        30,
    )
    .await;
    if rc == 0 && remote_identity(&origin) == remote_identity(url) {
        Holds::Clone
    } else {
        Holds::Other
    }
}

/// A remote URL reduced to what names the repository: no credentials, no
/// `.git` or trailing slash, the scheme and host in lower case, and the scp
/// form (`git@host:owner/repo`) written as `ssh://host/owner/repo`.
fn remote_identity(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix(".git").unwrap_or(u).trim_end_matches('/');
    if let Some((scheme, rest)) = u.split_once("://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        format!(
            "{}://{}/{path}",
            scheme.to_ascii_lowercase(),
            host.to_ascii_lowercase()
        )
    } else if let Some((user_host, path)) = u.split_once(':') {
        let host = user_host.rsplit('@').next().unwrap_or(user_host);
        format!("ssh://{}/{path}", host.to_ascii_lowercase())
    } else {
        u.to_string()
    }
}

/// Eight hex characters of the SHA-256 of `url`'s [`remote_identity`]:
/// what tells apart two repos whose keys are the same folder.
fn url_hash(url: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(remote_identity(url).as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The folder to clone `url` into, or to fetch in when its clone is there:
/// `root/<key>` ([`clone_dir_key`]) unless that holds another repo (two
/// URLs can share a key, `org/.github` and `org/github` for one), then
/// `root/<key>-<hash of the URL>`. Refused when that holds another repo too.
async fn clone_dir_for(root: &Path, url: &str) -> Result<PathBuf, CloneError> {
    let key = clone_dir_key(url);
    let path = prepare_clone_path(root, &key)?;
    if folder_holds(&path, url).await != Holds::Other {
        return Ok(path);
    }
    let own = prepare_clone_path(root, &format!("{key}-{}", url_hash(url)))?;
    if folder_holds(&own, url).await != Holds::Other {
        return Ok(own);
    }
    Err(CloneError::Failed(format!(
        "{} and {} hold other repositories; move one of them and retry",
        path.to_string_lossy(),
        own.to_string_lossy()
    )))
}

/// The `git clone` of `url` into `path`, run outside any repository. An
/// authenticated clone is a full one: a partial clone fetches missing blobs
/// later, from whatever git runs in it, and those fetches don't have the
/// token.
async fn clone_command(
    ctx: &CloneCtx,
    url: &str,
    branch: Option<&str>,
    path: &str,
    auth: Auth<'_>,
) -> std::io::Result<tokio::process::Command> {
    let partial = !matches!(auth, Auth::Token(_));
    ctx.git_outside(&clone_args(url, branch, path, partial), auth)
        .await
}

/// The `git ls-remote` that lists `url`'s branches, run outside any
/// repository, authenticated with `auth` when one is given.
async fn ls_remote_command(
    ctx: &CloneCtx,
    url: &str,
    auth: Option<&CloneAuth>,
) -> std::io::Result<tokio::process::Command> {
    let mut cmd = ctx
        .git_outside(
            &[
                "-c",
                "credential.helper=",
                "ls-remote",
                "--symref",
                "--",
                url,
                "HEAD",
                "refs/heads/*",
            ],
            auth.map_or(Auth::Default, Auth::Token),
        )
        .await?;
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    Ok(cmd)
}

/// The fetch that refreshes the existing clone at `path`. With `auth`, it
/// fetches origin alone (see [`repo_auth`]); without, every remote, as git
/// would on its own. Either way the builder keeps the clone's hooks,
/// fsmonitor and submodules out of it.
async fn fetch_command(
    ctx: &CloneCtx,
    path: &Path,
    auth: Option<&CloneAuth>,
) -> std::io::Result<tokio::process::Command> {
    match auth {
        Some(auth) => {
            ctx.git(
                &["fetch", "--prune", "origin"],
                Some(path),
                Auth::Token(auth),
            )
            .await
        }
        None => {
            ctx.git(&["fetch", "--all", "--prune"], Some(path), Auth::Default)
                .await
        }
    }
}

/// The partial-clone settings of the repository at `path`, as `(key, value)`
/// pairs in their order; none for a full clone.
async fn partial_settings(ctx: &CloneCtx, path: &Path) -> Vec<(String, String)> {
    let args = [
        "config",
        "--local",
        "--get-regexp",
        r"^(remote\.origin\.(promisor|partialclonefilter)|extensions\.partialclone)$",
    ];
    let (rc, out, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    if rc != 0 {
        return Vec::new();
    }
    out.lines()
        .map(|line| {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            (key.to_string(), value.to_string())
        })
        .collect()
}

/// Whether anyone can read `url`, without signing in.
async fn is_public(ctx: &CloneCtx, url: &str) -> bool {
    let args = ["-c", "credential.helper=", "ls-remote", "--", url, "HEAD"];
    run(ctx.git_outside(&args, Auth::Quiet).await, 30).await.0 == 0
}

/// Turn the partial clone at `path` (its partial `settings` given) into a
/// full one, so that git never needs the token to fetch a blob it lacks:
/// drop the settings and fetch every object again (`fetch --refetch`, git
/// 2.36). With the token on file, the fetch goes to origin's plain URL
/// `clean` with it, checked and pinned as every call is; without, to origin
/// as stored, with the token the URL still holds. When the fetch fails, the
/// settings come back, and the clone is as it was.
async fn make_full(
    ctx: &CloneCtx,
    path: &Path,
    clean: &str,
    settings: &[(String, String)],
) -> bool {
    let mut keys: Vec<&str> = settings.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    for key in &keys {
        let args = ["config", "--local", "--unset-all", key];
        run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    }
    let auth = match ctx.token.as_deref() {
        Some(token) if ctx.has_git(TOKEN_GIT).await => match repo_network_key(ctx, path).await {
            Ok(()) => Some(CloneAuth {
                token: token.to_string(),
                url: clean.to_string(),
                pins: pins_for(ctx, clean).await,
            }),
            Err(_) => None,
        },
        _ => None,
    };
    let call = match &auth {
        Some(auth) => {
            let args = [
                "fetch",
                "--refetch",
                "--",
                clean,
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
            ];
            ctx.git(&args, Some(path), Auth::Token(auth)).await
        }
        None => {
            let args = ["fetch", "--refetch", "origin"];
            ctx.git(&args, Some(path), Auth::Quiet).await
        }
    };
    let (rc, _, err) = run(call, 900).await;
    if rc == 0 {
        return true;
    }
    tracing::warn!(
        target: "clone",
        path = %path.to_string_lossy(),
        err = %redact_token(&err, ctx.token.as_deref()),
        "couldn't fetch the partial clone's missing objects"
    );
    for (key, value) in settings {
        let args = ["config", "--local", "--add", key.as_str(), value.as_str()];
        run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    }
    false
}

/// The clones (their git folders) whose stored token is being removed now,
/// so that two tasks, the startup sweep and a user's action, don't work on
/// one clone at once.
fn forgetting() -> &'static Mutex<HashSet<PathBuf>> {
    static SET: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// A clone in [`forgetting`], taken out when dropped.
struct Forgetting(PathBuf);

impl Drop for Forgetting {
    fn drop(&mut self) {
        if let Ok(mut set) = forgetting().lock() {
            set.remove(&self.0);
        }
    }
}

/// Take the token out of the origin URL of a clone made before it moved to
/// the environment ([`CloneCtx::without_stored_token`]); true when it did.
///
/// Those clones are partial (`--filter=blob:none`): git fetches a blob they
/// lack when it needs it, with origin's URL, which held the token. Without
/// it, in a private repository, a checkout, a merge or an agent's `git show`
/// would fail. So a partial clone of a private repository is first made a
/// full one ([`make_full`]), and keeps its URL until that works. On git
/// older than 2.36, which can't, the token goes anyway; git then explains
/// a failed fetch of a missing blob (`fleetify_core::git::explain_failure`),
/// and the clone has to be made again.
async fn forget_stored_token(ctx: &CloneCtx, path: &Path) -> bool {
    let args = ["config", "--local", "--get", "remote.origin.url"];
    let (rc, stored, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    if rc != 0 {
        return false;
    }
    let Some(clean) = ctx.without_stored_token(stored.trim()) else {
        return false;
    };
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let (rc, common, _) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    let key = if rc == 0 {
        PathBuf::from(common.trim())
    } else {
        path.to_path_buf()
    };
    let busy = match forgetting().lock() {
        Ok(mut set) => !set.insert(key.clone()),
        Err(_) => true,
    };
    if busy {
        return false;
    }
    let _forgetting = Forgetting(key);

    let settings = partial_settings(ctx, path).await;
    if !settings.is_empty() {
        if !ctx.has_git(REFETCH_GIT).await {
            tracing::warn!(
                target: "clone",
                path = %path.to_string_lossy(),
                "git 2.36 or newer is needed to make this partial clone a full one: \
                 without its stored token, git can't fetch the files it lacks from a \
                 private repository, and the clone has to be made again"
            );
        } else if !is_public(ctx, &clean).await && !make_full(ctx, path, &clean, &settings).await {
            tracing::warn!(
                target: "clone",
                path = %path.to_string_lossy(),
                "the partial clone stays as it is until its missing objects can be fetched"
            );
            return false;
        }
    }
    let args = ["remote", "set-url", "origin", &clean];
    let (rc, _, err) = run(ctx.git(&args, Some(path), Auth::Default).await, 30).await;
    if rc == 0 {
        tracing::info!(
            target: "clone",
            path = %path.to_string_lossy(),
            "removed the stored GitHub token from the clone's origin URL"
        );
        true
    } else {
        tracing::warn!(
            target: "clone",
            path = %path.to_string_lossy(),
            err = %err.replace(stored.trim(), &clean),
            "couldn't remove the stored GitHub token from the clone's origin URL"
        );
        false
    }
}

/// The repositories under `root`, `depth` folders down at most: every folder
/// with a `.git`, not looked into further.
fn repositories(root: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = vec![root.to_path_buf()];
    for _ in 0..depth {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                if !is_dir || entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.join(".git").exists() {
                    found.push(path);
                } else {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    found
}

/// Remove the stored token from every clone under the clones root
/// ([`forget_stored_token`]). The backend runs it once, in the background,
/// a little after it starts (when the shell has pushed the token, which
/// converting a partial clone of a private repository needs); a clone it
/// can't fix then gets fixed the next time Fleetify uses it. It logs counts
/// only.
pub async fn sweep_stored_tokens() {
    let ctx = CloneCtx::current();
    let (fixed, seen) = sweep_with(&ctx).await;
    if fixed > 0 {
        tracing::info!(
            target: "clone",
            fixed,
            seen,
            "removed stored GitHub tokens from clones"
        );
    }
}

async fn sweep_with(ctx: &CloneCtx) -> (usize, usize) {
    let repos = repositories(&ctx.root, 6);
    let mut fixed = 0;
    for repo in &repos {
        if forget_stored_token(ctx, repo).await {
            fixed += 1;
        }
    }
    (fixed, repos.len())
}

/// The linked GitHub token, for a network git call (a fetch, a push) that
/// Fleetify makes in a clone it manages, with the URL it is for and its
/// [`Pins`]. Got only from [`clone_auth`].
pub struct CloneAuth {
    token: String,
    url: String,
    pins: Pins,
}

impl CloneAuth {
    /// The environment that carries the token to git ([`auth_env`]).
    pub fn env(&self) -> Vec<(String, String)> {
        auth_env(&self.token, &self.url, &self.pins)
    }

    /// `text` without the token.
    pub fn redact(&self, text: &str) -> String {
        redact_token(text, Some(&self.token))
    }

    /// One for `token` at `url`, for the tests of a crate that uses this one.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests(token: &str, url: &str) -> Self {
        Self {
            token: token.to_string(),
            url: url.to_string(),
            pins: Pins::default(),
        }
    }
}

/// The token for a network git call Fleetify makes in `folder` (a fetch or
/// a push it runs, never a command the user types). `Ok(None)` for a folder
/// outside the clones root (git uses the user's own credentials there, as
/// it always did), or with no token on file. Inside, `folder` is a clone or
/// one of its worktrees: a token earlier versions stored in its origin URL
/// goes first ([`forget_stored_token`]), then [`repo_auth`] decides, and
/// says why when the token stays home.
pub async fn clone_auth(folder: &Path) -> Result<Option<CloneAuth>, Withheld> {
    clone_auth_with(&CloneCtx::current(), folder).await
}

async fn clone_auth_with(ctx: &CloneCtx, folder: &Path) -> Result<Option<CloneAuth>, Withheld> {
    if ctx.token.is_none() || !inside(folder, &ctx.root) {
        return Ok(None);
    }
    forget_stored_token(ctx, folder).await;
    repo_auth(ctx, folder).await
}

/// The environment for Create PR's push of `url` from the repository at
/// `folder`, with `token`: the token goes only when git is new enough and
/// the repository's own config sets none of [`NETWORK_KEYS`], pinned like
/// every other call ([`Pins`]). `Err` says why it stays home.
pub async fn push_auth(
    folder: &Path,
    url: &str,
    token: &str,
) -> Result<Vec<(String, String)>, Withheld> {
    push_auth_with(&CloneCtx::current(), folder, url, token).await
}

async fn push_auth_with(
    ctx: &CloneCtx,
    folder: &Path,
    url: &str,
    token: &str,
) -> Result<Vec<(String, String)>, Withheld> {
    if !ctx.has_git(TOKEN_GIT).await {
        return Err(Withheld::OldGit);
    }
    repo_network_key(ctx, folder).await?;
    let pins = pins_for(ctx, url).await;
    Ok(auth_env(token, url, &pins))
}

/// Whether `folder` is inside `root`, both resolved first, so that neither a
/// `..` nor a symlink makes a folder elsewhere pass for one under it.
fn inside(folder: &Path, root: &Path) -> bool {
    match (std::fs::canonicalize(folder), std::fs::canonicalize(root)) {
        (Ok(folder), Ok(root)) => folder.starts_with(root),
        _ => false,
    }
}

/// `err`, with `withheld`'s hint after it when it reads as a sign-in failure.
fn with_hint(err: String, withheld: Option<&Withheld>) -> String {
    match withheld {
        Some(w) if is_auth_failure(&err) => format!("{}\n{}", err.trim_end(), w.hint()),
        _ => err,
    }
}

/// Clone `url` into `~/.fleetify/clones/<host>/<owner>/<repo>/` or fetch
/// if already present. Returns `(absolute_path, current_branch)`.
pub async fn clone_or_pull(
    url: &str,
    branch: Option<&str>,
) -> Result<(String, String), CloneError> {
    clone_or_pull_with(&CloneCtx::current(), url, branch).await
}

async fn clone_or_pull_with(
    ctx: &CloneCtx,
    url: &str,
    branch: Option<&str>,
) -> Result<(String, String), CloneError> {
    let url = remote_url(url)?;
    // A folder already there is used only when it is this repo's clone.
    let path = clone_dir_for(&ctx.root, url).await?;

    if folder_holds(&path, url).await == Holds::Clone {
        forget_stored_token(ctx, &path).await;
        // Best-effort fetch. A failed fetch (offline, auth changed)
        // still hands the path back — the user works with whatever
        // snapshot they already have. Matches Python behaviour.
        let auth = repo_auth(ctx, &path).await;
        let token = auth.as_ref().ok().and_then(Option::as_ref);
        let (rc_f, _out, err) = run(fetch_command(ctx, &path, token).await, 120).await;
        if rc_f != 0 {
            let err = with_hint(err, auth.as_ref().err());
            tracing::warn!(
                target: "clone",
                url = url,
                path = %path.to_string_lossy(),
                err = %redact_token(&err, ctx.token.as_deref()),
                "fetch failed (continuing with existing snapshot)"
            );
        }
    } else {
        let path_str = path.to_string_lossy().into_owned();
        // A github.com URL is first tried without the token, so a public
        // repo never gets it and stays a partial clone; only when that fails
        // (a private repo) does the token go along. Every run skips the
        // credential helper (`-c credential.helper=`), and with a token on
        // file neither run prompts, so they fail fast instead of stopping on
        // a username question.
        let auth = url_auth(ctx, url).await;
        let first = if ctx.token_for(url).is_some() {
            Auth::Quiet
        } else {
            Auth::Default
        };
        let token = auth.as_ref().ok().and_then(Option::as_ref);
        let mut failure = None;
        for how in std::iter::once(first).chain(token.map(Auth::Token)) {
            let (rc, _out, err) =
                run(clone_command(ctx, url, branch, &path_str, how).await, 300).await;
            if rc == 0 {
                failure = None;
                break;
            }
            // Best-effort cleanup so a partial clone doesn't block the next
            // attempt with the "not a git repository" branch above.
            if path.exists() {
                let _ = std::fs::remove_dir_all(&path);
            }
            failure = Some(err);
            // A run that timed out or couldn't start isn't worth a second.
            if rc == -1 {
                break;
            }
        }
        if let Some(err) = failure {
            let err = with_hint(err, auth.as_ref().err());
            // Redact the token if it leaked into the error text.
            let err = redact_token(&err, ctx.token.as_deref());
            return Err(CloneError::Failed(if err.is_empty() {
                "git clone failed".into()
            } else {
                err
            }));
        }
    }

    let (rc_b, head_out, _) = run(
        ctx.git(
            &["rev-parse", "--abbrev-ref", "HEAD"],
            Some(&path),
            Auth::Default,
        )
        .await,
        30,
    )
    .await;
    let current_branch = if rc_b == 0 && !head_out.is_empty() {
        head_out
    } else {
        branch.unwrap_or("HEAD").to_string()
    };

    tracing::info!(
        target: "clone",
        url = url,
        path = %path.to_string_lossy(),
        branch = %current_branch,
        "clone ready"
    );
    Ok((path.to_string_lossy().into_owned(), current_branch))
}

/// Verify that `url` resolves to a reachable git remote — without actually
/// cloning. Runs `git ls-remote <url>` with a 20s timeout and
/// `GIT_TERMINAL_PROMPT=0` so a missing credential helper fails fast
/// instead of hanging the request. Auth (when present) still flows
/// through the system git credential helper, so private repos work
/// exactly like `git clone` does.
pub async fn check_accessible(url: &str) -> Result<(), CloneError> {
    let url = remote_url(url)?;
    let mut cmd = fleetify_core::git::tokio_command(None, &["ls-remote", "--", url])
        .await
        .map_err(|e| CloneError::Failed(e.to_string()))?;
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await;
    match output {
        Err(_) => Err(CloneError::Failed("git ls-remote timed out".into())),
        Ok(Err(e)) => Err(CloneError::Failed(format!("git launch failed: {e}"))),
        Ok(Ok(o)) => {
            if o.status.success() {
                Ok(())
            } else {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                Err(CloneError::Failed(if err.is_empty() {
                    format!("git ls-remote exited {}", o.status.code().unwrap_or(-1))
                } else {
                    err
                }))
            }
        }
    }
}

/// Remote branch inventory for a URL — read via `ls-remote` so the composer
/// can offer real branches BEFORE the deferred clone runs.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct RemoteBranches {
    /// The remote's HEAD target (its default branch), when advertised.
    pub default_branch: Option<String>,
    /// All `refs/heads/*` names, remote order preserved.
    pub branches: Vec<String>,
}

/// Parse `git ls-remote --symref <url> HEAD refs/heads/*` output.
/// Lines look like:
///   `ref: refs/heads/main\tHEAD`      (the symref → default branch)
///   `<sha>\tHEAD`
///   `<sha>\trefs/heads/main`
fn parse_ls_remote(out: &str) -> RemoteBranches {
    let mut default_branch = None;
    let mut branches = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("ref: ") {
            if let Some(target) = rest.split_whitespace().next() {
                if let Some(name) = target.strip_prefix("refs/heads/") {
                    default_branch = Some(name.to_string());
                }
            }
            continue;
        }
        if let Some(refname) = line.split_whitespace().nth(1) {
            if let Some(name) = refname.strip_prefix("refs/heads/") {
                if !branches.iter().any(|b| b == name) {
                    branches.push(name.to_string());
                }
            }
        }
    }
    RemoteBranches {
        default_branch,
        branches,
    }
}

/// List a remote's branches + default without cloning. A github.com URL gets
/// the GitHub token, through the environment ([`auth_env`]), and the
/// credential helper is off, so a missing credential fails fast instead of
/// prompting.
pub async fn list_remote_branches(url: &str) -> Result<RemoteBranches, CloneError> {
    list_remote_branches_with(&CloneCtx::current(), url).await
}

async fn list_remote_branches_with(
    ctx: &CloneCtx,
    url: &str,
) -> Result<RemoteBranches, CloneError> {
    let url = remote_url(url)?;
    let auth = url_auth(ctx, url).await;
    let token = auth.as_ref().ok().and_then(Option::as_ref);
    let mut cmd = ls_remote_command(ctx, url, token)
        .await
        .map_err(|e| CloneError::Failed(e.to_string()))?;
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await;
    match output {
        Err(_) => Err(CloneError::Failed("git ls-remote timed out".into())),
        Ok(Err(e)) => Err(CloneError::Failed(format!("git launch failed: {e}"))),
        Ok(Ok(o)) => {
            if o.status.success() {
                Ok(parse_ls_remote(&String::from_utf8_lossy(&o.stdout)))
            } else {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                let err = if err.is_empty() {
                    format!("git ls-remote exited {}", o.status.code().unwrap_or(-1))
                } else {
                    with_hint(err, auth.as_ref().err())
                };
                Err(CloneError::Failed(redact_token(&err, ctx.token.as_deref())))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A managed clone is a folder agents work in: fetching and pulling it
    /// runs none of the commands its git config names.
    #[tokio::test]
    async fn fetch_and_pull_run_no_command_the_clones_git_config_names() {
        let tmp = tempfile::tempdir().unwrap();
        let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
        for args in [
            &["fetch", "origin"][..],
            &["pull", "--ff-only", "origin", "main"],
        ] {
            let (_tmp, ctx) = token_ctx(None);
            let cmd = ctx.git(args, Some(&trap.repo), Auth::Default).await;
            let (rc, _, err) = run(cmd, 30).await;
            assert_eq!(rc, 0, "git {args:?}: {err}");
            trap.assert_untouched(&format!("git {args:?}"));
        }
    }

    #[test]
    fn parse_ls_remote_extracts_default_and_heads() {
        let out = "ref: refs/heads/main\tHEAD\n\
                   aaaa\tHEAD\n\
                   aaaa\trefs/heads/main\n\
                   bbbb\trefs/heads/develop\n\
                   cccc\trefs/heads/feature/x\n";
        let parsed = parse_ls_remote(out);
        assert_eq!(parsed.default_branch.as_deref(), Some("main"));
        assert_eq!(parsed.branches, vec!["main", "develop", "feature/x"]);
    }

    #[test]
    fn parse_ls_remote_tolerates_missing_symref_and_dupes() {
        let out = "aaaa\trefs/heads/main\naaaa\trefs/heads/main\nbbbb\tHEAD\n";
        let parsed = parse_ls_remote(out);
        assert_eq!(parsed.default_branch, None);
        assert_eq!(parsed.branches, vec!["main"]);
        assert_eq!(
            parse_ls_remote(""),
            RemoteBranches {
                default_branch: None,
                branches: vec![]
            }
        );
    }

    #[test]
    fn repo_name_from_url_handles_https_ssh_and_no_dotgit() {
        assert_eq!(
            repo_name_from_url("https://github.com/anthropics/anthropic-sdk-python.git"),
            "anthropic-sdk-python"
        );
        assert_eq!(
            repo_name_from_url("git@github.com:user/My.Cool-Repo.git"),
            "My.Cool-Repo"
        );
        assert_eq!(
            repo_name_from_url("https://gitlab.com/group/sub/proj"),
            "proj"
        );
        // Edge: trailing slash + no .git.
        assert_eq!(repo_name_from_url("https://github.com/o/r/"), "r");
        // Edge: bare host as last segment — Python returns the host
        // verbatim because dots are safe. The function isn't trying
        // to detect "real" repos, just produce a sensible folder
        // name from what the user pasted.
        assert_eq!(repo_name_from_url("https://example.com/"), "example.com");
    }

    #[test]
    fn repo_name_from_url_falls_back_to_repo_when_segment_is_pure_garbage() {
        // Last "segment" is empty / all-unsafe chars → fallback "repo".
        assert_eq!(repo_name_from_url("/"), "repo");
        assert_eq!(repo_name_from_url(":"), "repo");
        assert_eq!(repo_name_from_url("---"), "repo");
    }

    #[test]
    fn repo_name_from_url_strips_unsafe_chars() {
        assert_eq!(
            repo_name_from_url("https://example.com/weird name!"),
            "weird-name"
        );
    }

    #[test]
    fn clone_dir_key_disambiguates_same_leaf_across_owners() {
        // The whole point: two different repos that share a leaf name must
        // NOT collide into one clone dir.
        let a = clone_dir_key("https://github.com/team-a/api.git");
        let b = clone_dir_key("https://github.com/team-b/api.git");
        assert_ne!(a, b);
        assert_eq!(a, "github.com/team-a/api");
        assert_eq!(b, "github.com/team-b/api");
    }

    #[test]
    fn clone_dir_key_handles_https_ssh_scp_and_no_dotgit() {
        assert_eq!(
            clone_dir_key("https://github.com/anthropics/sdk.git"),
            "github.com/anthropics/sdk"
        );
        assert_eq!(
            clone_dir_key("git@github.com:user/My.Repo.git"),
            "github.com/user/My.Repo"
        );
        assert_eq!(
            clone_dir_key("https://gitlab.com/group/sub/proj"),
            "gitlab.com/group/sub/proj"
        );
        // Trailing slash, no .git.
        assert_eq!(clone_dir_key("https://github.com/o/r/"), "github.com/o/r");
    }

    #[test]
    fn clone_dir_key_falls_back_to_leaf_when_unparseable() {
        // No host/owner discernible → fall back to the safe leaf name so we
        // never produce an empty or path-traversing key.
        assert_eq!(clone_dir_key("weird-name"), "weird-name");
        assert_eq!(clone_dir_key("/"), "repo");
    }

    /// Every folder of a key is a plain name: no `.` or `..`, and none that
    /// starts with a dot, whatever the URL says.
    fn assert_plain_key(url: &str) {
        let key = clone_dir_key(url);
        assert!(!key.is_empty(), "{url}: empty key");
        for part in Path::new(&key).components() {
            match part {
                std::path::Component::Normal(name) => {
                    let name = name.to_string_lossy();
                    assert!(
                        !name.starts_with('.'),
                        "{url}: key {key:?} has the dot-leading folder {name:?}"
                    );
                }
                other => panic!("{url}: key {key:?} has the part {other:?}"),
            }
        }
    }

    #[test]
    fn clone_dir_key_never_climbs_out_of_the_clones_root() {
        for url in [
            "https://example.com/../../../.vim/pack/x/start/x",
            "https://github.com/o/../../x",
            "https://github.com/o/./r",
            "https://../x/y",
            "https://./x/y",
            "ssh://git@host/../../.ssh/x",
            "git@host:../../x",
            "git@..:x/y",
            "..",
            ".",
            "../..",
            "https://github.com/o/r/.git/hooks",
        ] {
            assert_plain_key(url);
        }
        assert_eq!(
            clone_dir_key("https://example.com/../../../.vim/pack/x/start/x"),
            "example.com/vim/pack/x/start/x"
        );
        assert_eq!(clone_dir_key(".."), "repo");
        assert_eq!(repo_name_from_url(".."), "repo");
    }

    #[test]
    fn clone_dir_key_keeps_a_dot_leading_repo_as_its_own_folder() {
        // `org/.github` is a real repo name. It keeps a folder of its own
        // rather than becoming the org folder that holds its other clones.
        assert_eq!(
            clone_dir_key("https://github.com/org/.github"),
            "github.com/org/github"
        );
        assert_eq!(
            repo_name_from_url("https://github.com/org/.github"),
            "github"
        );
    }

    #[test]
    fn clone_path_refuses_a_key_that_is_not_plain_folder_names() {
        let root = tempfile::tempdir().unwrap();
        for key in ["../x", "a/../../x", "/abs", "", "a/./b"] {
            assert!(
                prepare_clone_path(root.path(), key).is_err(),
                "{key:?} must be refused"
            );
        }
        let ok = prepare_clone_path(root.path(), "github.com/o/r").unwrap();
        assert_eq!(ok, root.path().join("github.com/o/r"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "the clones root is the user's alone");
        }
        // The folders above the clone exist; the clone's own is git's to make.
        assert!(root.path().join("github.com/o").is_dir());
        assert!(!ok.exists());
    }

    /// A folder on the way to a clone that is a symlink, for example one a
    /// cloned repo carries, could point anywhere: the clone is refused.
    #[cfg(unix)]
    #[test]
    fn clone_path_refuses_a_symlink_on_the_way() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("github.com/o/r")).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root.path().join("github.com/o/r/link"))
            .unwrap();
        let err = prepare_clone_path(root.path(), "github.com/o/r/link/x").unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(std::fs::read_dir(elsewhere.path())
            .unwrap()
            .next()
            .is_none());

        std::os::unix::fs::symlink(elsewhere.path(), root.path().join("gitlab.com")).unwrap();
        assert!(prepare_clone_path(root.path(), "gitlab.com/o/r").is_err());
    }

    #[test]
    fn remote_url_refuses_what_git_would_read_as_an_option() {
        for url in ["-uhelp", "--upload-pack=touch marker", "  -x  "] {
            let err = remote_url(url).expect_err(url);
            assert!(
                err.to_string().contains("can't start with '-'"),
                "{url}: {err}"
            );
        }
        assert!(remote_url("").is_err());
        assert!(remote_url("   ").is_err());
        assert_eq!(
            remote_url("  https://github.com/a/b  ").unwrap(),
            "https://github.com/a/b"
        );
        assert_eq!(
            remote_url("git@github.com:a/b.git").unwrap(),
            "git@github.com:a/b.git"
        );
    }

    #[test]
    fn clone_args_end_options_before_the_url() {
        let args = clone_args("https://github.com/a/b", Some("main"), "/tmp/b", true);
        let sep = args
            .iter()
            .position(|a| *a == "--")
            .expect("a -- separator");
        assert_eq!(&args[sep + 1..], ["https://github.com/a/b", "/tmp/b"]);
        assert!(
            args[..sep].contains(&"--branch"),
            "options stay before --: {args:?}"
        );
        let plain = clone_args("https://github.com/a/b", None, "/tmp/b", true);
        assert_eq!(
            &plain[plain.len() - 3..],
            ["--", "https://github.com/a/b", "/tmp/b"]
        );
    }

    #[tokio::test]
    async fn option_shaped_urls_never_reach_git() {
        for url in ["-uhelp", "--upload-pack=touch marker"] {
            let msg = |e: CloneError| e.to_string();
            assert!(msg(check_accessible(url).await.unwrap_err()).contains("can't start with '-'"));
            assert!(
                msg(list_remote_branches(url).await.unwrap_err()).contains("can't start with '-'")
            );
            assert!(
                msg(clone_or_pull(url, None).await.unwrap_err()).contains("can't start with '-'")
            );
        }
    }

    // ── The GitHub token stays off URLs, command lines and `.git/config` ──

    const TOKEN: &str = "ghu_cloneTestToken0123456789";
    const GITHUB_URL: &str = "https://github.com/acme/app.git";

    /// A context for tests that only build commands, in a folder of its own
    /// (the scratch folder goes next to its clones root).
    fn token_ctx(token: Option<&str>) -> (tempfile::TempDir, CloneCtx) {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = CloneCtx {
            root: tmp.path().join("clones"),
            token: token.map(String::from),
            env: Vec::new(),
            github: GITHUB_BASE.to_string(),
            git_version: None,
        };
        (tmp, ctx)
    }

    /// The token at `url`, unpinned.
    fn test_auth(url: &str) -> CloneAuth {
        CloneAuth {
            token: TOKEN.to_string(),
            url: url.to_string(),
            pins: Pins::default(),
        }
    }

    /// Every argument `cmd` runs with, as text.
    fn args_of(cmd: &tokio::process::Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// The value `cmd` sets `name` to in its environment, if it sets it.
    fn env_of(cmd: &tokio::process::Command, name: &str) -> Option<String> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == std::ffi::OsStr::new(name))
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    /// The config `cmd` sets through its environment, in order.
    fn env_config(cmd: &tokio::process::Command) -> Vec<(String, String)> {
        let count: usize = env_of(cmd, "GIT_CONFIG_COUNT")
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        (0..count)
            .map(|i| {
                (
                    env_of(cmd, &format!("GIT_CONFIG_KEY_{i}")).unwrap_or_default(),
                    env_of(cmd, &format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Whether `cmd` can't stop to ask for credentials: no terminal prompt,
    /// no askpass program, no stdin.
    fn asks_nothing(cmd: &tokio::process::Command) -> bool {
        env_of(cmd, "GIT_TERMINAL_PROMPT").as_deref() == Some("0")
            && env_of(cmd, "GIT_ASKPASS").as_deref() == Some("")
    }

    /// Whether any argument of `cmd` holds `secret`.
    fn on_command_line(cmd: &tokio::process::Command, secret: &str) -> bool {
        args_of(cmd).iter().any(|a| a.contains(secret))
    }

    /// What `git config <args>` prints in `dir` under `env`, read back the
    /// way git reads its config. Local only: nothing is fetched.
    fn config_under(env: &[(String, String)], dir: Option<&Path>, args: &[&str]) -> Option<String> {
        let mut probe = fleetify_core::process::command("git");
        probe.arg("config").args(args).envs(env.iter().cloned());
        if let Some(dir) = dir {
            probe.current_dir(dir);
        }
        let out = probe.output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The environment `cmd` sets, as pairs.
    fn envs_of(cmd: &tokio::process::Command) -> Vec<(String, String)> {
        cmd.as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect()
    }

    /// The header git sends `url` when `cmd` runs.
    fn header_git_sends(cmd: &tokio::process::Command, url: &str) -> Option<String> {
        config_under(
            &envs_of(cmd),
            None,
            &["--get-urlmatch", "http.extraheader", url],
        )
    }

    /// The `Authorization` header that carries `token`.
    fn expected_header(token: &str) -> String {
        use base64::Engine;
        format!(
            "Authorization: Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"))
        )
    }

    /// A git setup of the test's own: a bare repo that stands in for
    /// [`GITHUB_URL`], reached through a `url.<dir>.insteadOf` rewrite in a
    /// throwaway global config, and a clones folder. The config also sends
    /// any URL the rewrite misses to a closed local proxy, so nothing here
    /// reaches the network.
    struct Lab {
        tmp: tempfile::TempDir,
        env: Vec<(OsString, OsString)>,
    }

    impl Lab {
        /// `None` when git isn't installed.
        fn new() -> Option<Self> {
            Self::with_rewrite(true)
        }

        /// With `rewrite` false, `https://github.com/` URLs stay as they are
        /// (for tests that only build commands or read config, or that use a
        /// [`Served`] repository).
        fn with_rewrite(rewrite: bool) -> Option<Self> {
            let tmp = tempfile::tempdir().ok()?;
            let config = tmp.path().join("gitconfig");
            std::fs::write(&config, "").ok()?;
            let env = vec![
                (OsString::from("GIT_CONFIG_GLOBAL"), config.clone().into()),
                (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
                // The test server is local; anything else meets the closed
                // proxy.
                (OsString::from("NO_PROXY"), OsString::from("127.0.0.1")),
                (OsString::from("no_proxy"), OsString::from("127.0.0.1")),
            ];
            let lab = Self { tmp, env };
            let hosts = lab.hosts();
            if !(lab.set_global("http.proxy", "http://127.0.0.1:9")
                && lab.set_global("user.name", "Test")
                && lab.set_global("user.email", "test@example.com")
                && lab.set_global("init.defaultBranch", "main"))
            {
                return None;
            }
            if rewrite {
                let base = format!("{}/", hosts.to_string_lossy().replace('\\', "/"));
                assert!(lab.set_global(&format!("url.{base}.insteadOf"), "https://github.com/"));
            }
            let bare = lab.bare();
            std::fs::create_dir_all(&bare).ok()?;
            assert!(lab.git(&bare, &["init", "--bare", "-b", "main"]));
            // What a partial clone over HTTP needs from the server.
            assert!(lab.git(&bare, &["config", "uploadpack.allowFilter", "true"]));
            assert!(lab.git(&bare, &["config", "uploadpack.allowAnySHA1InWant", "true"]));
            let seed = lab.seed();
            std::fs::create_dir_all(&seed).ok()?;
            assert!(lab.git(&seed, &["init", "-b", "main"]));
            lab.commit("first");
            Some(lab)
        }

        fn set_global(&self, key: &str, value: &str) -> bool {
            self.git(self.tmp.path(), &["config", "--global", key, value])
        }

        fn hosts(&self) -> PathBuf {
            self.tmp.path().join("hosts")
        }

        fn seed(&self) -> PathBuf {
            self.tmp.path().join("seed")
        }

        fn bare(&self) -> PathBuf {
            self.hosts().join("acme").join("app.git")
        }

        fn root(&self) -> PathBuf {
            self.tmp.path().join("clones")
        }

        /// Run git under the lab's config. True when it succeeded.
        fn git(&self, cwd: &Path, args: &[&str]) -> bool {
            self.git_out(cwd, args).is_some()
        }

        /// git's trimmed stdout, when it succeeded.
        fn git_out(&self, cwd: &Path, args: &[&str]) -> Option<String> {
            let out = fleetify_core::process::command("git")
                .args(args)
                .current_dir(cwd)
                .envs(self.env.iter().map(|(k, v)| (k, v)))
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        }

        /// Commit in the seed repo and push it to the bare one.
        fn commit(&self, message: &str) {
            let seed = self.seed();
            assert!(self.git(&seed, &["commit", "--allow-empty", "-m", message]));
            self.push_seed();
        }

        /// Commit `text` as `file` in the seed repo and push it.
        fn commit_file(&self, file: &str, text: &str) {
            let seed = self.seed();
            std::fs::write(seed.join(file), text).unwrap();
            assert!(self.git(&seed, &["add", file]));
            assert!(self.git(&seed, &["commit", "-m", text]));
            self.push_seed();
        }

        fn push_seed(&self) {
            let bare = self.bare();
            assert!(self.git(
                &self.seed(),
                &["push", "-q", &bare.to_string_lossy(), "main"]
            ));
        }

        fn ctx(&self, token: Option<&str>) -> CloneCtx {
            CloneCtx {
                root: self.root(),
                token: token.map(String::from),
                env: self.env.clone(),
                github: GITHUB_BASE.to_string(),
                git_version: None,
            }
        }

        /// The clone `GITHUB_URL` gets, made without a token.
        fn existing_clone(&self) -> PathBuf {
            let path = self.root().join(clone_dir_key(GITHUB_URL));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            assert!(self.git(
                self.tmp.path(),
                &["clone", "-q", "--", GITHUB_URL, &path.to_string_lossy()]
            ));
            path
        }
    }

    /// The lab's bare repository served over HTTP ([`GitHttpServer`]) to
    /// requests that carry the token, as GitHub serves a private repository:
    /// a context pointed at it takes the real token path.
    struct Served {
        lab: Lab,
        server: crate::services::git_http_test::GitHttpServer,
    }

    impl Served {
        async fn new() -> Option<Self> {
            let lab = Lab::with_rewrite(false)?;
            let server =
                crate::services::git_http_test::GitHttpServer::start(&lab.hosts(), TOKEN).await;
            Some(Self { lab, server })
        }

        fn url(&self) -> String {
            self.server.url("acme/app.git")
        }

        fn ctx(&self, token: Option<&str>) -> CloneCtx {
            CloneCtx {
                github: self.server.base().to_string(),
                ..self.lab.ctx(token)
            }
        }

        /// A partial clone of the served repository, in the clones root.
        fn partial_clone(&self) -> PathBuf {
            let path = self.lab.root().join(clone_dir_key(&self.url()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let header = format!("http.extraheader={}", expected_header(TOKEN));
            assert!(self.lab.git(
                self.lab.tmp.path(),
                &[
                    "-c",
                    &header,
                    "clone",
                    "-q",
                    "--filter=blob:none",
                    "--",
                    &self.url(),
                    &path.to_string_lossy(),
                ]
            ));
            path
        }

        /// The served URL as earlier versions stored it, with `token` in it.
        fn stored_url(&self, token: &str) -> String {
            let rest = self.url();
            let rest = rest.strip_prefix("http://").unwrap();
            format!("http://x-access-token:{token}@{rest}")
        }
    }

    /// The objects the repository at `path` lacks (without fetching them).
    fn missing_objects(lab: &Lab, path: &Path) -> usize {
        let out = fleetify_core::process::command("git")
            .args(["rev-list", "--objects", "--all", "--missing=print"])
            .current_dir(path)
            .envs(lab.env.iter().map(|(k, v)| (k, v)))
            .env("GIT_NO_LAZY_FETCH", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| l.starts_with('?'))
            .count()
    }

    /// Every file under `dir` that holds `secret`.
    fn files_holding(dir: &Path, secret: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if std::fs::read(&p)
                    .map(|b| String::from_utf8_lossy(&b).contains(secret))
                    .unwrap_or(false)
                {
                    found.push(p);
                }
            }
        }
        found
    }

    #[tokio::test]
    async fn clone_command_keeps_the_token_off_the_command_line() {
        let (_tmp, ctx) = token_ctx(Some(TOKEN));
        let auth = test_auth(GITHUB_URL);
        let cmd = clone_command(
            &ctx,
            GITHUB_URL,
            Some("main"),
            "/clones/app",
            Auth::Token(&auth),
        )
        .await
        .expect("the command");
        assert!(!on_command_line(&cmd, TOKEN), "{:?}", args_of(&cmd));
        let args = args_of(&cmd);
        let sep = args.iter().position(|a| a == "--").expect("a -- separator");
        assert_eq!(args[sep + 1..], [GITHUB_URL, "/clones/app"]);
        assert_eq!(
            header_git_sends(&cmd, GITHUB_URL),
            Some(expected_header(TOKEN))
        );
        // Only that exact repository gets it.
        for other in [
            "https://github.com/acme/other.git",
            "https://gitlab.com/acme/app.git",
            "https://github.com.example/acme/app.git",
            "http://github.com/acme/app.git",
        ] {
            assert_eq!(header_git_sends(&cmd, other), None, "{other}");
        }
        // A full clone: a partial one's later blob fetches have no token.
        assert!(!args.iter().any(|a| a.starts_with("--filter")), "{args:?}");
        assert!(asks_nothing(&cmd));
        assert!(env_config(&cmd).contains(&("credential.helper".into(), String::new())));
        // It runs where no repository's config can be read.
        let scratch = ctx.scratch().unwrap();
        assert_eq!(cmd.as_std().get_current_dir(), Some(scratch.as_path()));
        assert_eq!(
            env_of(&cmd, "GIT_CEILING_DIRECTORIES").as_deref(),
            scratch.parent().and_then(Path::to_str)
        );
    }

    #[tokio::test]
    async fn the_quiet_first_try_can_not_stop_to_ask() {
        let (_tmp, ctx) = token_ctx(Some(TOKEN));
        let cmd = clone_command(&ctx, GITHUB_URL, None, "/clones/app", Auth::Quiet)
            .await
            .expect("the command");
        // No token anywhere.
        assert!(!on_command_line(&cmd, TOKEN));
        assert_eq!(env_of(&cmd, "GIT_CONFIG_COUNT"), None);
        assert_eq!(header_git_sends(&cmd, GITHUB_URL), None);
        let args = args_of(&cmd);
        assert!(args.iter().any(|a| a == "--filter=blob:none"), "{args:?}");
        assert!(args.iter().any(|a| a == "credential.helper="), "{args:?}");
        assert!(asks_nothing(&cmd));
        // Without a token on file, a clone runs as it always did.
        let plain = clone_command(&ctx, "https://gitlab.com/a/b", None, "/c", Auth::Default)
            .await
            .expect("the command");
        assert_eq!(env_of(&plain, "GIT_ASKPASS"), None);
        assert_eq!(env_of(&plain, "GIT_CONFIG_COUNT"), None);
    }

    #[test]
    fn the_token_goes_to_plain_github_https_urls_only() {
        let (_tmp, ctx) = token_ctx(Some(TOKEN));
        assert_eq!(ctx.token_for(GITHUB_URL), Some(TOKEN));
        assert_eq!(ctx.token_for("https://github.com/acme/app"), Some(TOKEN));
        for url in [
            "http://github.com/acme/app.git",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app.git",
            "https://gitlab.com/acme/app.git",
            "https://github.com.example/acme/app.git",
            "https://me:pat@github.com/acme/app.git",
            "https://github.com/acme/app@x",
            "https://github.com/",
        ] {
            assert_eq!(ctx.token_for(url), None, "{url}");
        }
        assert_eq!(token_ctx(None).1.token_for(GITHUB_URL), None);
    }

    #[tokio::test]
    async fn ls_remote_keeps_the_token_off_the_command_line_and_out_of_any_repo() {
        let (_tmp, ctx) = token_ctx(Some(TOKEN));
        let auth = test_auth(GITHUB_URL);
        let cmd = ls_remote_command(&ctx, GITHUB_URL, Some(&auth))
            .await
            .expect("the command");
        assert!(!on_command_line(&cmd, TOKEN), "{:?}", args_of(&cmd));
        assert!(args_of(&cmd).iter().any(|a| a == GITHUB_URL));
        assert_eq!(
            header_git_sends(&cmd, GITHUB_URL),
            Some(expected_header(TOKEN))
        );
        // Not in the folder the backend runs in: in an empty one of its own.
        let scratch = ctx.scratch().unwrap();
        assert_eq!(cmd.as_std().get_current_dir(), Some(scratch.as_path()));
        assert!(env_of(&cmd, "GIT_CEILING_DIRECTORIES").is_some());
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&scratch).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn the_token_config_goes_after_the_config_the_process_inherits() {
        let env = auth_env_after(3, TOKEN, GITHUB_URL, &Pins::default());
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("GIT_CONFIG_COUNT").as_deref(), Some("10"));
        assert_eq!(
            get("GIT_CONFIG_KEY_3"),
            Some(format!("http.{GITHUB_URL}.extraheader"))
        );
        assert_eq!(get("GIT_CONFIG_VALUE_3"), Some(expected_header(TOKEN)));
        assert_eq!(
            get("GIT_CONFIG_KEY_4").as_deref(),
            Some("credential.helper")
        );
        assert_eq!(get("GIT_CONFIG_VALUE_4").as_deref(), Some(""));
        // What the process inherited stays as it is.
        assert_eq!(get("GIT_CONFIG_KEY_0"), None);
    }

    /// The token's settings for its exact URL beat every form a repository's
    /// own config gives the network settings, whatever it set after the
    /// checks.
    #[test]
    fn the_pins_beat_what_a_repos_config_sets() {
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        let repo = lab.tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        assert!(lab.git(&repo, &["init", "-q"]));
        for (key, value) in [
            ("http.sslVerify", "false"),
            ("http.proxy", "http://evil:1"),
            ("http.https://github.com/.proxy", "http://evil:2"),
            (
                "http.https://github.com/acme/app.git.proxy",
                "http://evil:3",
            ),
            (
                "http.https://github.com/acme/app.git.sslCAInfo",
                "/evil.pem",
            ),
            ("http.sslCAPath", "/evil"),
            ("remote.origin.proxy", "http://evil:4"),
        ] {
            assert!(lab.git(&repo, &["config", key, value]));
        }
        assert!(lab.git(
            &repo,
            &[
                "config",
                "--add",
                "http.curloptResolve",
                "github.com:443:10.0.0.1"
            ]
        ));
        let pins = Pins {
            ca_info: Some("/mine.pem".into()),
            ca_path: String::new(),
            proxy: "http://mine:1".into(),
        };
        let mut env = auth_env_after(0, TOKEN, GITHUB_URL, &pins);
        env.extend(lab.env.iter().map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        }));
        let at = |var: &str| config_under(&env, Some(&repo), &["--get-urlmatch", var, GITHUB_URL]);
        assert_eq!(at("http.proxy").as_deref(), Some("http://mine:1"));
        assert_eq!(at("http.sslverify").as_deref(), Some("true"));
        assert_eq!(at("http.sslcainfo").as_deref(), Some("/mine.pem"));
        assert_eq!(at("http.sslcapath").as_deref(), Some(""));
        assert_eq!(at("http.curloptresolve").as_deref(), Some(""));
        assert_eq!(at("http.extraheader"), Some(expected_header(TOKEN)));
        assert_eq!(
            config_under(&env, Some(&repo), &["--get", "remote.origin.proxy"]).as_deref(),
            Some("http://mine:1")
        );
    }

    /// The pins come from the user's config (and the system's), never from
    /// the repository's.
    #[tokio::test]
    async fn the_pins_come_from_the_users_config() {
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        assert!(lab.set_global("http.https://github.com/.proxy", "http://userproxy:1"));
        assert!(lab.set_global("http.sslCAInfo", "/user/ca.pem"));
        let pins = pins_for(&lab.ctx(Some(TOKEN)), GITHUB_URL).await;
        assert_eq!(
            pins,
            Pins {
                ca_info: Some("/user/ca.pem".into()),
                ca_path: String::new(),
                proxy: "http://userproxy:1".into(),
            }
        );
    }

    #[tokio::test]
    async fn the_token_goes_only_to_github_over_https_with_nothing_of_the_repos_in_the_way() {
        // No rewrite: origin really is https://github.com/… (nothing is fetched).
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        let path = lab.root().join("app");
        std::fs::create_dir_all(&path).unwrap();
        assert!(lab.git(&path, &["init", "-q"]));
        assert!(lab.git(&path, &["remote", "add", "origin", GITHUB_URL]));
        let ctx = lab.ctx(Some(TOKEN));
        let auth = repo_auth(&ctx, &path)
            .await
            .expect("not withheld")
            .expect("a token");
        assert_eq!(auth.url, GITHUB_URL);

        let cmd = fetch_command(&ctx, &path, Some(&auth))
            .await
            .expect("the command");
        assert!(!on_command_line(&cmd, TOKEN));
        assert_eq!(
            header_git_sends(&cmd, GITHUB_URL),
            Some(expected_header(TOKEN))
        );
        assert!(asks_nothing(&cmd));
        assert!(env_config(&cmd).contains(&("credential.helper".into(), String::new())));
        let args = args_of(&cmd);
        assert_eq!(args.last().map(String::as_str), Some("origin"), "{args:?}");
        assert!(args.iter().any(|a| a == "core.fsmonitor=false"), "{args:?}");
        assert!(
            args.iter().any(|a| a.starts_with("core.hooksPath=")),
            "{args:?}"
        );

        // Each key of the repository's own that changes where or how git
        // connects keeps the token home, and the reason names the key alone.
        for (args, key) in [
            (vec!["config", "http.sslVerify", "false"], "http.sslverify"),
            (
                vec!["config", "http.https://github.com/.proxy", "http://x:1"],
                "http.*.proxy",
            ),
            (
                vec![
                    "config",
                    "url.https://evil.example/.insteadOf",
                    "https://github.com/",
                ],
                "url.*.insteadof",
            ),
            (vec!["config", "remote.upstream.vcs", "ext"], "remote.*.vcs"),
            (
                vec!["config", "remote.origin.pushurl", "https://evil.example/x"],
                "remote.*.pushurl",
            ),
            (
                vec!["config", "remote.upstream.proxy", "http://x:1"],
                "remote.*.proxy",
            ),
        ] {
            assert!(lab.git(&path, &args), "{args:?}");
            assert_eq!(
                repo_auth(&ctx, &path).await.err(),
                Some(Withheld::RepoConfig(key.into())),
                "{args:?}"
            );
            assert!(lab.git(&path, &["config", "--unset", args[1]]), "{args:?}");
            assert!(repo_auth(&ctx, &path).await.is_ok(), "{args:?}");
        }
        // A worktree's own config counts as the repository's.
        assert!(lab.git(&path, &["config", "extensions.worktreeConfig", "true"]));
        assert!(lab.git(&path, &["config", "--worktree", "http.sslVerify", "false"]));
        assert_eq!(
            repo_auth(&ctx, &path).await.err(),
            Some(Withheld::RepoConfig("http.sslverify".into()))
        );
        assert!(lab.git(
            &path,
            &["config", "--worktree", "--unset", "http.sslVerify"]
        ));
        assert!(repo_auth(&ctx, &path).await.is_ok());
        // The user's own rewrite of the URL: the token stays home, and says why.
        assert!(lab.set_global(
            "url.https://mirror.example/.insteadOf",
            "https://github.com/"
        ));
        assert_eq!(repo_auth(&ctx, &path).await.err(), Some(Withheld::Origin));
        assert!(lab.git(
            lab.tmp.path(),
            &[
                "config",
                "--global",
                "--remove-section",
                "url.https://mirror.example/"
            ]
        ));
        // git too old to take the token from the environment.
        let old = CloneCtx {
            git_version: Some((2, 30)),
            ..lab.ctx(Some(TOKEN))
        };
        assert_eq!(repo_auth(&old, &path).await.err(), Some(Withheld::OldGit));
        // Not a GitHub origin, or no token on file: no token, and nothing to say.
        assert!(lab.git(
            &path,
            &["remote", "set-url", "origin", "https://gitlab.com/a/b"]
        ));
        assert!(matches!(repo_auth(&ctx, &path).await, Ok(None)));
        assert!(lab.git(&path, &["remote", "set-url", "origin", GITHUB_URL]));
        assert!(matches!(repo_auth(&lab.ctx(None), &path).await, Ok(None)));
    }

    #[tokio::test]
    async fn fleetify_s_own_calls_get_the_token_only_in_a_clone_that_passes_the_checks() {
        // No rewrite: origin really is https://github.com/… (nothing is fetched).
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        let repo = |dir: &Path| {
            std::fs::create_dir_all(dir).unwrap();
            assert!(lab.git(dir, &["init", "-q"]));
            assert!(lab.git(dir, &["remote", "add", "origin", GITHUB_URL]));
            assert!(lab.git(dir, &["commit", "-q", "--allow-empty", "-m", "one"]));
        };
        let clone = lab.root().join("github.com").join("acme").join("app");
        repo(&clone);
        let ctx = lab.ctx(Some(TOKEN));

        let auth = clone_auth_with(&ctx, &clone)
            .await
            .expect("not withheld")
            .expect("a clone gets the token");
        assert!(auth.env().iter().any(|(_, v)| *v == expected_header(TOKEN)));
        assert_eq!(auth.redact(&format!("a {TOKEN} b")), "a *** b");

        // A session's worktree inside the clone gets it too.
        let wt = clone.join(".fleetify-worktrees").join("s1");
        assert!(lab.git(
            &clone,
            &["worktree", "add", "-q", "-b", "s1", &wt.to_string_lossy()]
        ));
        assert!(matches!(clone_auth_with(&ctx, &wt).await, Ok(Some(_))));

        // A folder of the user's own, with the same origin, doesn't.
        let own = lab.tmp.path().join("work").join("app");
        repo(&own);
        assert!(matches!(clone_auth_with(&ctx, &own).await, Ok(None)));
        // Nor a path that only starts under the clones root.
        let climbing = lab.root().join("..").join("work").join("app");
        assert!(matches!(clone_auth_with(&ctx, &climbing).await, Ok(None)));
        // Nor anything, with no token on file.
        assert!(matches!(
            clone_auth_with(&lab.ctx(None), &clone).await,
            Ok(None)
        ));
        // Nor a clone that fails the checks, nor its worktrees.
        assert!(lab.git(&clone, &["config", "http.proxy", "http://127.0.0.1:9"]));
        let withheld = Some(Withheld::RepoConfig("http.proxy".into()));
        assert_eq!(clone_auth_with(&ctx, &clone).await.err(), withheld);
        assert_eq!(clone_auth_with(&ctx, &wt).await.err(), withheld);
    }

    /// The token path for real: the served repository answers 401 without
    /// the token and serves it with it. A clone tries without the token,
    /// then clones in full with it, and keeps no trace of it; a later fetch
    /// of the clone takes it again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fresh_clone_stores_no_token() {
        let Some(served) = Served::new().await else {
            return;
        };
        served.lab.commit_file("a.txt", "one");
        let ctx = served.ctx(Some(TOKEN));
        let (path, branch) = clone_or_pull_with(&ctx, &served.url(), None)
            .await
            .expect("the clone");
        assert_eq!(branch, "main");
        assert!(served.server.refused() > 0, "the first try went without it");
        let served_before = served.server.served();
        assert!(served_before > 0, "the second went with it");
        let path = PathBuf::from(path);
        assert_eq!(
            served
                .lab
                .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
            Some(served.url())
        );
        assert_eq!(
            files_holding(&path.join(".git"), TOKEN),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            files_holding(&path.join(".git"), &expected_header(TOKEN)[21..]),
            Vec::<PathBuf>::new()
        );
        assert!(
            partial_settings(&ctx, &path).await.is_empty(),
            "a full clone"
        );

        // The next use fetches, with the token.
        served.lab.commit_file("a.txt", "two");
        clone_or_pull_with(&ctx, &served.url(), None)
            .await
            .expect("the existing clone");
        assert!(served.server.served() > served_before);
        assert_eq!(
            served.lab.git_out(&path, &["rev-parse", "origin/main"]),
            served
                .lab
                .git_out(&served.lab.bare(), &["rev-parse", "main"])
        );

        // Without the token the private repository can't be cloned.
        let other = Served::new().await.unwrap();
        let err = clone_or_pull_with(&other.ctx(None), &other.url(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(is_auth_failure(&err), "{err}");
    }

    /// git older than 2.31 can't take the token from the environment: the
    /// clone and the branch list go without it, and their error says so.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn old_git_sends_no_token_and_says_so() {
        let Some(served) = Served::new().await else {
            return;
        };
        let old = CloneCtx {
            git_version: Some((2, 30)),
            ..served.ctx(Some(TOKEN))
        };
        let hint = "git 2.31 or newer is needed to sign in to GitHub";
        let err = clone_or_pull_with(&old, &served.url(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(hint), "{err}");
        let err = list_remote_branches_with(&old, &served.url())
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(hint), "{err}");
        assert_eq!(served.server.served(), 0);
    }

    #[tokio::test]
    async fn an_earlier_clone_loses_the_token_in_its_origin_url() {
        let Some(lab) = Lab::new() else { return };
        let path = lab.existing_clone();
        let old = "ghu_tokenAnEarlierVersionStored";
        let stored = format!("https://x-access-token:{old}@github.com/acme/app.git");
        assert!(lab.git(&path, &["remote", "set-url", "origin", &stored]));
        lab.commit("second");

        clone_or_pull_with(&lab.ctx(Some(TOKEN)), GITHUB_URL, None)
            .await
            .expect("the existing clone");

        assert_eq!(
            lab.git_out(&path, &["config", "--local", "--get", "remote.origin.url"])
                .as_deref(),
            Some(GITHUB_URL)
        );
        assert_eq!(
            files_holding(&path.join(".git"), old),
            Vec::<PathBuf>::new()
        );
        // And the fetch that followed went through.
        assert_eq!(
            lab.git_out(&path, &["rev-parse", "origin/main"]),
            lab.git_out(&lab.bare(), &["rev-parse", "main"])
        );
    }

    /// A clone reached any other way (a reopened session, the project list)
    /// loses its stored token too, the first time Fleetify's own git call
    /// asks for the token there.
    #[tokio::test]
    async fn a_clone_reached_through_clone_auth_loses_its_stored_token() {
        let Some(lab) = Lab::new() else { return };
        let path = lab.existing_clone();
        let old = "ghu_tokenAnEarlierVersionStored";
        let stored = format!("https://x-access-token:{old}@github.com/acme/app.git");
        assert!(lab.git(&path, &["remote", "set-url", "origin", &stored]));
        let _ = clone_auth_with(&lab.ctx(Some(TOKEN)), &path).await;
        assert_eq!(
            lab.git_out(&path, &["config", "--local", "--get", "remote.origin.url"])
                .as_deref(),
            Some(GITHUB_URL)
        );
    }

    /// An earlier partial clone of a private repository becomes a full one,
    /// with the token as it is now, before the token it stored goes: no blob
    /// it lacks is left for git to fetch later without it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_earlier_partial_clone_of_a_private_repo_becomes_full_first() {
        let Some(served) = Served::new().await else {
            return;
        };
        served.lab.commit_file("a.txt", "one");
        served.lab.commit_file("a.txt", "two");
        let path = served.partial_clone();
        let old = "ghu_tokenAnEarlierVersionStored";
        assert!(served.lab.git(
            &path,
            &["remote", "set-url", "origin", &served.stored_url(old)]
        ));
        let ctx = served.ctx(Some(TOKEN));
        assert!(!partial_settings(&ctx, &path).await.is_empty());
        assert!(missing_objects(&served.lab, &path) > 0, "a partial clone");

        let auth = clone_auth_with(&ctx, &path).await;
        assert!(matches!(auth, Ok(Some(_))));
        assert_eq!(
            served
                .lab
                .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
            Some(served.url())
        );
        assert!(partial_settings(&ctx, &path).await.is_empty());
        assert_eq!(missing_objects(&served.lab, &path), 0, "a full clone");
        assert_eq!(
            files_holding(&path.join(".git"), old),
            Vec::<PathBuf>::new()
        );
    }

    /// When the missing objects can't be fetched (no token on file now, and
    /// the stored one refused), the partial clone stays exactly as it was,
    /// its URL included, for a later try.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_partial_clone_that_cant_be_completed_keeps_its_url() {
        let Some(served) = Served::new().await else {
            return;
        };
        served.lab.commit_file("a.txt", "one");
        served.lab.commit_file("a.txt", "two");
        let path = served.partial_clone();
        let stored = served.stored_url("ghu_tokenAnEarlierVersionStored");
        assert!(served
            .lab
            .git(&path, &["remote", "set-url", "origin", &stored]));
        let ctx = served.ctx(None);
        let before = partial_settings(&ctx, &path).await;

        assert!(!forget_stored_token(&ctx, &path).await);
        assert_eq!(
            served
                .lab
                .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
            Some(stored)
        );
        assert_eq!(partial_settings(&ctx, &path).await, before);
    }

    /// git older than 2.36 can't make a partial clone full: the stored token
    /// goes anyway, and the clone stays partial.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn old_git_drops_the_stored_token_and_leaves_the_clone_partial() {
        let Some(served) = Served::new().await else {
            return;
        };
        served.lab.commit_file("a.txt", "one");
        let path = served.partial_clone();
        let stored = served.stored_url("ghu_tokenAnEarlierVersionStored");
        assert!(served
            .lab
            .git(&path, &["remote", "set-url", "origin", &stored]));
        let ctx = CloneCtx {
            git_version: Some((2, 35)),
            ..served.ctx(Some(TOKEN))
        };
        assert!(forget_stored_token(&ctx, &path).await);
        assert_eq!(
            served
                .lab
                .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
            Some(served.url())
        );
        assert!(!partial_settings(&ctx, &path).await.is_empty());
    }

    /// The startup sweep fixes every clone under the root.
    #[tokio::test]
    async fn the_startup_sweep_removes_every_stored_token() {
        let Some(lab) = Lab::new() else { return };
        let stored_one = lab.existing_clone();
        let stored = "https://x-access-token:ghu_old@github.com/acme/app.git";
        assert!(lab.git(&stored_one, &["remote", "set-url", "origin", stored]));
        let clean_one = lab.root().join("github.com").join("acme").join("copy");
        assert!(lab.git(
            lab.tmp.path(),
            &[
                "clone",
                "-q",
                "--",
                GITHUB_URL,
                &clean_one.to_string_lossy()
            ]
        ));

        assert_eq!(sweep_with(&lab.ctx(Some(TOKEN))).await, (1, 2));
        for path in [&stored_one, &clean_one] {
            assert_eq!(
                lab.git_out(path, &["config", "--local", "--get", "remote.origin.url"])
                    .as_deref(),
                Some(GITHUB_URL)
            );
        }
    }

    /// Create PR's push gets the token, pinned, from a repository whose own
    /// config is clear, and not from one that sets a network key.
    #[tokio::test]
    async fn the_pr_push_takes_the_token_only_from_a_repo_with_nothing_in_the_way() {
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        let repo = lab.tmp.path().join("project");
        std::fs::create_dir_all(&repo).unwrap();
        assert!(lab.git(&repo, &["init", "-q"]));
        let ctx = lab.ctx(Some(TOKEN));
        let env = push_auth_with(&ctx, &repo, GITHUB_URL, TOKEN)
            .await
            .expect("the token goes");
        assert_eq!(
            config_under(
                &env,
                None,
                &["--get-urlmatch", "http.extraheader", GITHUB_URL]
            ),
            Some(expected_header(TOKEN))
        );
        assert!(env.iter().any(|(k, v)| k.starts_with("GIT_CONFIG_KEY_")
            && *v == format!("http.{GITHUB_URL}.sslverify")));

        assert!(lab.git(&repo, &["config", "http.proxy", "http://evil:1"]));
        assert_eq!(
            push_auth_with(&ctx, &repo, GITHUB_URL, TOKEN).await.err(),
            Some(Withheld::RepoConfig("http.proxy".into()))
        );
        let old = CloneCtx {
            git_version: Some((2, 30)),
            ..lab.ctx(Some(TOKEN))
        };
        assert_eq!(
            push_auth_with(&old, &repo, GITHUB_URL, TOKEN).await.err(),
            Some(Withheld::OldGit)
        );
    }

    #[test]
    fn only_the_form_fleetify_stored_is_rewritten() {
        let (_tmp, ctx) = token_ctx(None);
        assert_eq!(
            ctx.without_stored_token("https://x-access-token:ghu_abc@github.com/o/r.git")
                .as_deref(),
            Some("https://github.com/o/r.git")
        );
        for url in [
            "https://github.com/o/r.git",
            "git@github.com:o/r.git",
            "ssh://git@github.com/o/r.git",
            // Credentials the user put there themselves, or another host.
            "https://me:pat@github.com/o/r.git",
            "https://x-access-token:t@gitlab.com/o/r.git",
            // Not one URL Fleetify could have written.
            "https://x-access-token:a@b@github.com/o/r.git",
            "https://x-access-token:a/b@github.com/o/r.git",
            "https://x-access-token:@github.com/o/r.git",
        ] {
            assert_eq!(ctx.without_stored_token(url), None, "{url}");
        }
    }

    #[test]
    fn errors_lose_the_token_in_both_forms() {
        use base64::Engine;
        let b64 =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{TOKEN}"));
        let text = format!("fatal: {TOKEN} / Authorization: Basic {b64}");
        let red = redact_token(&text, Some(TOKEN));
        assert!(!red.contains(TOKEN) && !red.contains(&b64), "{red}");
        assert_eq!(redact_github_token(&text, TOKEN), red);
    }

    #[test]
    fn a_withheld_token_s_hint_names_a_key_never_a_value() {
        let key = key_shape("http.https://user:hunter2@github.com/.proxy");
        assert_eq!(key, "http.*.proxy");
        let hint = Withheld::RepoConfig(key).hint();
        assert!(
            hint.contains("http.*.proxy") && !hint.contains("hunter2"),
            "{hint}"
        );
        assert_eq!(key_shape("http.sslverify"), "http.sslverify");
        assert_eq!(key_shape("remote.origin.vcs"), "remote.*.vcs");
        assert!(Withheld::OldGit.hint().contains("git 2.31 or newer"));
        assert!(is_auth_failure(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ));
        assert!(is_auth_failure(
            "fatal: unable to access 'x': The requested URL returned error: 401"
        ));
        assert!(!is_auth_failure("fatal: couldn't find remote ref main"));
        assert_eq!(
            with_hint(
                "fatal: Authentication failed".into(),
                Some(&Withheld::Origin)
            ),
            format!("fatal: Authentication failed\n{}", Withheld::Origin.hint())
        );
        assert_eq!(
            with_hint("fatal: other".into(), Some(&Withheld::Origin)),
            "fatal: other"
        );
    }

    #[test]
    fn git_versions_are_read_from_its_output() {
        assert_eq!(parse_git_version("git version 2.53.0"), Some((2, 53)));
        assert_eq!(
            parse_git_version("git version 2.39.5 (Apple Git-154)"),
            Some((2, 39))
        );
        assert_eq!(
            parse_git_version("git version 2.45.1.windows.1"),
            Some((2, 45))
        );
        assert_eq!(parse_git_version("nonsense"), None);
    }

    fn git_available() -> bool {
        fleetify_core::process::command("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// A git repo at `path` whose `origin` is `url`, as a clone leaves it.
    fn repo_with_origin(path: &Path, url: &str) {
        std::fs::create_dir_all(path).unwrap();
        for args in [vec!["init", "-q"], vec!["remote", "add", "origin", url]] {
            let ok = fleetify_core::process::command("git")
                .args(&args)
                .current_dir(path)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
    }

    /// A folder already there is reused for its own repo: same origin, the
    /// same repo however the URL is spelled, a stored token included.
    #[tokio::test]
    async fn a_clone_folder_is_reused_for_its_own_repo() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("github.com/org/repo");
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/repo")
                .await
                .unwrap(),
            folder,
            "nothing there yet: the plain folder"
        );
        repo_with_origin(
            &folder,
            "https://x-access-token:abc@github.com/org/repo.git",
        );
        for url in [
            "https://github.com/org/repo",
            "https://github.com/org/repo.git",
            "https://github.com/org/repo/",
            "https://GitHub.com/org/repo",
        ] {
            assert_eq!(
                clone_dir_for(root.path(), url).await.unwrap(),
                folder,
                "{url}"
            );
        }
    }

    /// Two repos whose URLs map to the same folder, `org/.github` and
    /// `org/github` for one, don't share it: the second gets a folder of its
    /// own, named after a hash of its URL, and keeps it.
    #[tokio::test]
    async fn another_repo_with_the_same_folder_name_gets_a_folder_of_its_own() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let taken = root.path().join("github.com/org/github");
        repo_with_origin(&taken, "https://github.com/org/github");

        let own = clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap();

        assert_ne!(own, taken);
        assert_eq!(own.parent(), taken.parent());
        let name = own.file_name().unwrap().to_string_lossy().into_owned();
        let hash = name
            .strip_prefix("github-")
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "{name}"
        );
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/.github")
                .await
                .unwrap(),
            own,
            "the same folder every time"
        );
        repo_with_origin(&own, "https://github.com/org/.github");
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/.github")
                .await
                .unwrap(),
            own,
            "reused once the clone is there"
        );
        assert_eq!(
            clone_dir_for(root.path(), "https://github.com/org/github")
                .await
                .unwrap(),
            taken
        );
    }

    /// A folder that isn't the top of a repo of its own, one inside another
    /// repo for example, isn't reused.
    #[tokio::test]
    async fn a_folder_inside_another_repo_is_not_reused() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        repo_with_origin(&root.path().join("github.com/o"), "https://github.com/o/r");
        let inner = root.path().join("github.com/o/r");
        std::fs::create_dir_all(inner.join("src")).unwrap();

        let dir = clone_dir_for(root.path(), "https://github.com/o/r")
            .await
            .unwrap();

        assert_ne!(dir, inner);
    }

    /// When the hashed folder is taken by another repo too, the clone is
    /// refused rather than reusing someone else's folder.
    #[tokio::test]
    async fn a_clone_is_refused_when_both_folders_are_taken() {
        if !git_available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        repo_with_origin(
            &root.path().join("github.com/org/github"),
            "https://github.com/org/github",
        );
        let own = clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap();
        repo_with_origin(&own, "https://example.com/somebody/else");

        assert!(clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn check_accessible_rejects_empty_url() {
        let result = check_accessible("").await;
        assert!(result.is_err(), "expected empty URL to be rejected");
    }

    #[tokio::test]
    async fn check_accessible_rejects_whitespace_only_url() {
        let result = check_accessible("   ").await;
        assert!(
            result.is_err(),
            "expected whitespace-only URL to be rejected"
        );
    }
}
