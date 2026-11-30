//! Faithful port of `app/services/clone.py`. Clones a git URL under
//! `~/.fleetify/clones/<repo>/` (or fetches if already present) and
//! returns the absolute path + current branch. The session toolbar's
//! source picker calls this when the user pastes a git URL instead of
//! browsing for a local folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

use regex::Regex;

#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error("{0}")]
    Failed(String),
}

fn clones_root() -> PathBuf {
    fleetify_core::fleetify_home().join("clones")
}

/// The user's GitHub OAuth access token, pushed in-process by the Tauri shell
/// (it owns the keychain; the token never crosses to the renderer). Used to
/// clone PRIVATE github.com repos — without it, `git clone https://github.com/…`
/// of a private repo fails with "could not read Username … Device not
/// configured". `None` ⇒ unauthenticated clone (public repos / system creds).
/// It reaches git through the environment only ([`github_auth_env`]): never
/// in a URL, on a command line or in a clone's `.git/config`.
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

/// The environment that authenticates a git call to `https://github.com/`
/// with `token`: an `Authorization` header git sends to github.com alone,
/// and only over https, set as config through the environment
/// (`GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>`; git
/// 2.31 and later). Unlike a token in the URL or in a `-c` option, it is on
/// no command line, and git never writes it to the repository's config. The
/// same config turns the credential helper off, and [`QUIET_ENV`] comes
/// along, so a rejected token fails the call instead of opening a prompt or
/// a credential manager. The shell's PR push uses it too.
pub fn github_auth_env(token: &str) -> Vec<(String, String)> {
    let inherited = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    github_auth_env_after(inherited, token)
}

/// [`github_auth_env`], its config numbered after the `inherited` entries
/// this process already passes git (`GIT_CONFIG_COUNT`), which stay as they
/// are.
fn github_auth_env_after(inherited: usize, token: &str) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = QUIET_ENV
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let config = [
        (
            "http.https://github.com/.extraheader".to_string(),
            github_auth_header(token),
        ),
        ("credential.helper".to_string(), String::new()),
    ];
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

/// `url` without the token clones made before it moved to the environment
/// stored in it: `https://x-access-token:<token>@github.com/<rest>` becomes
/// `https://github.com/<rest>`. `None` for any other URL, credentials the
/// user wrote into a URL themselves included.
fn without_stored_token(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://x-access-token:")?;
    let (token, path) = rest.split_once("@github.com/")?;
    if token.is_empty() || token.contains(['@', '/']) {
        return None;
    }
    Some(format!("https://github.com/{path}"))
}

/// How a git call here authenticates.
#[derive(Clone, Copy, Debug)]
enum Auth<'a> {
    /// As git does on its own: the user's credential helpers and prompts.
    Default,
    /// Without credentials, and without stopping to ask for any (no terminal
    /// prompt, no askpass program): a remote that wants them fails instead.
    Quiet,
    /// With the GitHub token, through the environment ([`github_auth_env`]),
    /// and, like `Quiet`, never stopping to ask.
    Token(&'a str),
}

/// Where clones go, the GitHub token, and the environment every git call
/// here gets. The public functions use [`CloneCtx::current`]; tests point
/// one at a folder and a git config of their own.
struct CloneCtx {
    root: PathBuf,
    token: Option<String>,
    /// Added to every git call's environment. Empty outside tests.
    env: Vec<(OsString, OsString)>,
}

impl CloneCtx {
    fn current() -> Self {
        Self {
            root: clones_root(),
            token: GITHUB_TOKEN.read().ok().and_then(|g| g.clone()),
            env: Vec::new(),
        }
    }

    /// The token, when `url` is one it authenticates: a plain
    /// `https://github.com/…` URL that holds no credentials of its own.
    fn token_for(&self, url: &str) -> Option<&str> {
        let token = self.token.as_deref()?;
        let rest = url.strip_prefix("https://github.com/")?;
        (!rest.contains('@')).then_some(token)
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
            Auth::Token(token) => {
                cmd.envs(github_auth_env(token)).stdin(Stdio::null());
            }
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        Ok(cmd)
    }
}

fn repo_name_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").expect("REPO_NAME_RE"))
}

/// Pull a sane folder name out of a git URL — last path segment with
/// `.git` stripped, then any non-`[A-Za-z0-9._-]` char replaced with
/// `-`. Faithful with `_repo_name_from_url`.
pub fn repo_name_from_url(url: &str) -> String {
    let cleaned = url.trim().trim_end_matches('/');
    let cleaned = cleaned.strip_suffix(".git").unwrap_or(cleaned);
    let last = cleaned.rsplit(['/', ':']).next().unwrap_or("");
    let safe = repo_name_re().replace_all(last, "-");
    let trimmed = safe.trim_matches('-');
    if trimmed.is_empty() {
        "repo".to_string()
    } else {
        trimmed.to_string()
    }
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
/// is never empty and never escapes the clones root.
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

    match host_and_path {
        Some((host, path)) => {
            let safe_host = repo_name_re().replace_all(&host, "-");
            let safe_path: Vec<String> = path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|seg| repo_name_re().replace_all(seg, "-").to_string())
                .collect();
            if safe_path.is_empty() {
                repo_name_from_url(url)
            } else {
                format!("{}/{}", safe_host.trim_matches('-'), safe_path.join("/"))
            }
        }
        None => repo_name_from_url(url),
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

/// The `git clone` of `url` into `path`. An authenticated clone is a full
/// one: a partial clone fetches missing blobs later, from whatever git runs
/// in it, and those fetches don't have the token.
async fn clone_command(
    ctx: &CloneCtx,
    url: &str,
    branch: Option<&str>,
    path: &str,
    auth: Auth<'_>,
) -> std::io::Result<tokio::process::Command> {
    let partial = !matches!(auth, Auth::Token(_));
    ctx.git(&clone_args(url, branch, path, partial), None, auth)
        .await
}

/// The `git ls-remote` that lists `url`'s branches, authenticated with
/// `token` when one is given.
async fn ls_remote_command(
    ctx: &CloneCtx,
    url: &str,
    token: Option<&str>,
) -> std::io::Result<tokio::process::Command> {
    let mut cmd = ctx
        .git(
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
            None,
            token.map_or(Auth::Default, Auth::Token),
        )
        .await?;
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    Ok(cmd)
}

/// The token, when it may go along on a fetch in the existing clone at
/// `path`. That fetch runs in a folder other programs, agents included, can
/// write to, so it goes only when origin, after every URL rewrite git
/// applies, is a plain `https://github.com/…` URL, and the clone's own config
/// (its worktrees' included) changes nothing about how git talks to it: no
/// `http.*` key (a proxy, TLS checks, certificates) and no
/// `remote.origin.vcs` helper.
async fn fetch_token<'a>(ctx: &'a CloneCtx, path: &Path) -> Option<&'a str> {
    ctx.token.as_deref()?;
    let (rc, origin, _) = run(
        ctx.git(
            &["ls-remote", "--get-url", "origin"],
            Some(path),
            Auth::Default,
        )
        .await,
        30,
    )
    .await;
    if rc != 0 {
        return None;
    }
    let token = ctx.token_for(origin.trim())?;
    let (rc, listing, _) = run(
        ctx.git(
            &[
                "config",
                "--show-scope",
                "--name-only",
                "--get-regexp",
                r"^(http\..*|remote\.origin\.vcs)$",
            ],
            Some(path),
            Auth::Default,
        )
        .await,
        30,
    )
    .await;
    // The user's and the system's config may set these; the repository's
    // own (scope `local`, or `worktree` for one of its worktrees) may not.
    let repo_sets_one = listing
        .lines()
        .any(|line| matches!(line.split('\t').next(), Some("local" | "worktree")));
    // 1: no such key anywhere. Anything but 0 or 1: a config git couldn't read.
    match rc {
        1 => Some(token),
        0 if !repo_sets_one => Some(token),
        _ => None,
    }
}

/// The fetch that refreshes the existing clone at `path`. With `token`, it
/// fetches origin alone (see [`fetch_token`]); without, every remote, as git
/// would on its own. Either way the builder keeps the clone's hooks,
/// fsmonitor and submodules out of it.
async fn fetch_command(
    ctx: &CloneCtx,
    path: &Path,
    token: Option<&str>,
) -> std::io::Result<tokio::process::Command> {
    match token {
        Some(token) => {
            ctx.git(
                &["fetch", "--prune", "origin"],
                Some(path),
                Auth::Token(token),
            )
            .await
        }
        None => {
            ctx.git(&["fetch", "--all", "--prune"], Some(path), Auth::Default)
                .await
        }
    }
}

/// Take the token out of the origin URL of a clone made before it moved to
/// the environment (see [`without_stored_token`]). Best effort: a clone it
/// can't fix works as it did.
async fn forget_stored_token(ctx: &CloneCtx, path: &Path) {
    let (rc, stored, _) = run(
        ctx.git(
            &["config", "--local", "--get", "remote.origin.url"],
            Some(path),
            Auth::Default,
        )
        .await,
        30,
    )
    .await;
    if rc != 0 {
        return;
    }
    let Some(clean) = without_stored_token(stored.trim()) else {
        return;
    };
    let (rc, _, err) = run(
        ctx.git(
            &["remote", "set-url", "origin", &clean],
            Some(path),
            Auth::Default,
        )
        .await,
        30,
    )
    .await;
    if rc == 0 {
        tracing::info!(
            target: "clone",
            path = %path.to_string_lossy(),
            "removed the stored GitHub token from the clone's origin URL"
        );
    } else {
        tracing::warn!(
            target: "clone",
            path = %path.to_string_lossy(),
            err = %err.replace(stored.trim(), &clean),
            "couldn't remove the stored GitHub token from the clone's origin URL"
        );
    }
}

/// The linked GitHub token, for a network git call (a fetch, a push) that
/// Fleetify makes on its own in a clone it manages. Got only from
/// [`clone_auth`].
pub struct CloneAuth {
    token: String,
}

impl CloneAuth {
    /// The environment that carries the token to git ([`github_auth_env`]).
    pub fn env(&self) -> Vec<(String, String)> {
        github_auth_env(&self.token)
    }

    /// `text` without the token.
    pub fn redact(&self, text: &str) -> String {
        redact_token(text, Some(&self.token))
    }

    /// One for `token`, for the tests of a crate that uses this one.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests(token: &str) -> Self {
        Self {
            token: token.to_string(),
        }
    }
}

/// The token for a network git call Fleetify makes on its own in `folder`
/// (a fetch or a push it runs, never a command the user types): only when
/// `folder` is inside the clones root, a clone or one of its worktrees, and
/// the clone passes [`fetch_token`]'s checks. Those clones held the token in
/// their origin URL before it moved to the environment, so Fleetify's own
/// fetches and pushes in them keep working. A folder of the user's own gets
/// `None`, and git uses the user's own credentials there, as it always did.
pub async fn clone_auth(folder: &Path) -> Option<CloneAuth> {
    clone_auth_with(&CloneCtx::current(), folder).await
}

async fn clone_auth_with(ctx: &CloneCtx, folder: &Path) -> Option<CloneAuth> {
    ctx.token.as_deref()?;
    if !inside(folder, &ctx.root) {
        return None;
    }
    let token = fetch_token(ctx, folder).await?;
    Some(CloneAuth {
        token: token.to_string(),
    })
}

/// Whether `folder` is inside `root`, both resolved first, so that neither a
/// `..` nor a symlink makes a folder elsewhere pass for one under it.
fn inside(folder: &Path, root: &Path) -> bool {
    match (std::fs::canonicalize(folder), std::fs::canonicalize(root)) {
        (Ok(folder), Ok(root)) => folder.starts_with(root),
        _ => false,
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
    let key = clone_dir_key(url);
    let path = ctx.root.join(&key);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    if path.exists() {
        // Verify it's a real git repo (not a half-checked-out left-over).
        let (rc, _out, _err) = run(
            ctx.git(
                &["rev-parse", "--is-inside-work-tree"],
                Some(&path),
                Auth::Default,
            )
            .await,
            30,
        )
        .await;
        if rc != 0 {
            return Err(CloneError::Failed(format!(
                "Existing folder {} is not a git repository — delete it manually and retry",
                path.to_string_lossy()
            )));
        }
        forget_stored_token(ctx, &path).await;
        // Best-effort fetch. A failed fetch (offline, auth changed)
        // still hands the path back — the user works with whatever
        // snapshot they already have. Matches Python behaviour.
        let token = fetch_token(ctx, &path).await;
        let (rc_f, _out, err) = run(fetch_command(ctx, &path, token).await, 120).await;
        if rc_f != 0 {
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
        let token = ctx.token_for(url);
        let first = if token.is_some() {
            Auth::Quiet
        } else {
            Auth::Default
        };
        let mut failure = None;
        for auth in std::iter::once(first).chain(token.map(Auth::Token)) {
            let (rc, _out, err) =
                run(clone_command(ctx, url, branch, &path_str, auth).await, 300).await;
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
/// the GitHub token, through the environment ([`github_auth_env`]), and the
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
    let mut cmd = ls_remote_command(ctx, url, ctx.token_for(url))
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
                Err(CloneError::Failed(redact_token(
                    &if err.is_empty() {
                        format!("git ls-remote exited {}", o.status.code().unwrap_or(-1))
                    } else {
                        err
                    },
                    ctx.token.as_deref(),
                )))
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
            let cmd = token_ctx(None)
                .git(args, Some(&trap.repo), Auth::Default)
                .await;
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

    /// A context for tests that only build commands.
    fn token_ctx(token: Option<&str>) -> CloneCtx {
        CloneCtx {
            root: PathBuf::from("/clones"),
            token: token.map(String::from),
            env: Vec::new(),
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

    /// The header git sends github.com when `cmd` runs, read back the way git
    /// reads it: through `git config --get-urlmatch`, under `cmd`'s
    /// environment. Local only: nothing is fetched.
    fn header_git_sends(cmd: &tokio::process::Command, url: &str) -> Option<String> {
        let mut probe = fleetify_core::process::command("git");
        probe.args(["config", "--get-urlmatch", "http.extraheader", url]);
        for (k, v) in cmd.as_std().get_envs() {
            match v {
                Some(v) => probe.env(k, v),
                None => probe.env_remove(k),
            };
        }
        let out = probe.output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The `Authorization` header that carries `token` to github.com.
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
        /// (for tests that only build commands or read config).
        fn with_rewrite(rewrite: bool) -> Option<Self> {
            let tmp = tempfile::tempdir().ok()?;
            let config = tmp.path().join("gitconfig");
            std::fs::write(&config, "").ok()?;
            let env = vec![
                (OsString::from("GIT_CONFIG_GLOBAL"), config.clone().into()),
                (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
                (OsString::from("NO_PROXY"), OsString::new()),
                (OsString::from("no_proxy"), OsString::new()),
            ];
            let lab = Self { tmp, env };
            let hosts = lab.tmp.path().join("hosts");
            let set = |key: &str, value: &str| {
                lab.git(lab.tmp.path(), &["config", "--global", key, value])
            };
            if !(set("http.proxy", "http://127.0.0.1:9")
                && set("user.name", "Test")
                && set("user.email", "test@example.com")
                && set("init.defaultBranch", "main"))
            {
                return None;
            }
            if rewrite {
                let base = format!("{}/", hosts.to_string_lossy().replace('\\', "/"));
                assert!(set(&format!("url.{base}.insteadOf"), "https://github.com/"));
            }
            let bare = hosts.join("acme").join("app.git");
            std::fs::create_dir_all(&bare).ok()?;
            assert!(lab.git(&bare, &["init", "--bare", "-b", "main"]));
            let seed = lab.seed();
            std::fs::create_dir_all(&seed).ok()?;
            assert!(lab.git(&seed, &["init", "-b", "main"]));
            lab.commit("first");
            Some(lab)
        }

        fn seed(&self) -> PathBuf {
            self.tmp.path().join("seed")
        }

        fn bare(&self) -> PathBuf {
            self.tmp.path().join("hosts").join("acme").join("app.git")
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
            let bare = self.bare();
            assert!(self.git(&seed, &["commit", "--allow-empty", "-m", message]));
            assert!(self.git(&seed, &["push", "-q", &bare.to_string_lossy(), "main"]));
        }

        fn ctx(&self, token: Option<&str>) -> CloneCtx {
            CloneCtx {
                root: self.root(),
                token: token.map(String::from),
                env: self.env.clone(),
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
        let ctx = token_ctx(Some(TOKEN));
        let cmd = clone_command(
            &ctx,
            GITHUB_URL,
            Some("main"),
            "/clones/app",
            Auth::Token(TOKEN),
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
        // Only github.com gets it.
        assert_eq!(
            header_git_sends(&cmd, "https://gitlab.com/acme/app.git"),
            None
        );
        assert_eq!(
            header_git_sends(&cmd, "https://github.com.example/a/b"),
            None
        );
        assert_eq!(
            header_git_sends(&cmd, "http://github.com/acme/app.git"),
            None
        );
        // A full clone: a partial one's later blob fetches have no token.
        assert!(!args.iter().any(|a| a.starts_with("--filter")), "{args:?}");
        assert!(asks_nothing(&cmd));
        assert!(env_config(&cmd).contains(&("credential.helper".into(), String::new())));
    }

    #[tokio::test]
    async fn the_quiet_first_try_can_not_stop_to_ask() {
        let ctx = token_ctx(Some(TOKEN));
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
        let ctx = token_ctx(Some(TOKEN));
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
        ] {
            assert_eq!(ctx.token_for(url), None, "{url}");
        }
        assert_eq!(token_ctx(None).token_for(GITHUB_URL), None);
    }

    #[tokio::test]
    async fn ls_remote_keeps_the_token_off_the_command_line() {
        let ctx = token_ctx(Some(TOKEN));
        let cmd = ls_remote_command(&ctx, GITHUB_URL, Some(TOKEN))
            .await
            .expect("the command");
        assert!(!on_command_line(&cmd, TOKEN), "{:?}", args_of(&cmd));
        assert!(args_of(&cmd).iter().any(|a| a == GITHUB_URL));
        assert_eq!(
            header_git_sends(&cmd, GITHUB_URL),
            Some(expected_header(TOKEN))
        );
    }

    #[tokio::test]
    async fn a_fresh_clone_stores_no_token() {
        let Some(lab) = Lab::new() else { return };
        let (path, branch) = clone_or_pull_with(&lab.ctx(Some(TOKEN)), GITHUB_URL, None)
            .await
            .expect("the clone");
        assert_eq!(branch, "main");
        let path = PathBuf::from(path);
        assert_eq!(
            lab.git_out(&path, &["config", "--local", "--get", "remote.origin.url"])
                .as_deref(),
            Some(GITHUB_URL)
        );
        assert_eq!(
            files_holding(&path.join(".git"), TOKEN),
            Vec::<PathBuf>::new()
        );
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

    #[test]
    fn only_the_form_fleetify_stored_is_rewritten() {
        assert_eq!(
            without_stored_token("https://x-access-token:ghu_abc@github.com/o/r.git").as_deref(),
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
            assert_eq!(without_stored_token(url), None, "{url}");
        }
    }

    #[tokio::test]
    async fn a_fetch_takes_the_token_only_to_github_over_https() {
        // No rewrite: origin really is https://github.com/… (nothing runs).
        let Some(lab) = Lab::with_rewrite(false) else {
            return;
        };
        let path = lab.root().join("app");
        std::fs::create_dir_all(&path).unwrap();
        assert!(lab.git(&path, &["init", "-q"]));
        assert!(lab.git(&path, &["remote", "add", "origin", GITHUB_URL]));
        let ctx = lab.ctx(Some(TOKEN));
        assert_eq!(fetch_token(&ctx, &path).await, Some(TOKEN));

        let cmd = fetch_command(&ctx, &path, Some(TOKEN))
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

        // The clone's own config changes how git talks HTTP: no token.
        assert!(lab.git(&path, &["config", "http.sslVerify", "false"]));
        assert_eq!(fetch_token(&ctx, &path).await, None);
        assert!(lab.git(&path, &["config", "--unset", "http.sslVerify"]));
        assert!(lab.git(&path, &["config", "remote.origin.vcs", "ext"]));
        assert_eq!(fetch_token(&ctx, &path).await, None);
        assert!(lab.git(&path, &["config", "--unset", "remote.origin.vcs"]));
        // A worktree's own config counts as the clone's.
        assert!(lab.git(&path, &["config", "extensions.worktreeConfig", "true"]));
        assert!(lab.git(&path, &["config", "--worktree", "http.sslVerify", "false"]));
        assert_eq!(fetch_token(&ctx, &path).await, None);
        assert!(lab.git(
            &path,
            &["config", "--worktree", "--unset", "http.sslVerify"]
        ));
        assert_eq!(fetch_token(&ctx, &path).await, Some(TOKEN));
        // Origin rewritten to somewhere else: no token.
        assert!(lab.git(
            &path,
            &[
                "config",
                "url.ext::sh -c true.insteadOf",
                "https://github.com/"
            ]
        ));
        assert_eq!(fetch_token(&ctx, &path).await, None);
        assert!(lab.git(
            &path,
            &["config", "--remove-section", "url.ext::sh -c true"]
        ));
        assert!(lab.git(
            &path,
            &["remote", "set-url", "origin", "https://gitlab.com/a/b"]
        ));
        assert_eq!(fetch_token(&ctx, &path).await, None);
        // And no token on file, no token.
        assert!(lab.git(&path, &["remote", "set-url", "origin", GITHUB_URL]));
        assert_eq!(fetch_token(&lab.ctx(None), &path).await, None);
    }

    #[test]
    fn the_token_config_goes_after_the_config_the_process_inherits() {
        let env = github_auth_env_after(3, TOKEN);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("GIT_CONFIG_COUNT").as_deref(), Some("5"));
        assert_eq!(
            get("GIT_CONFIG_KEY_3").as_deref(),
            Some("http.https://github.com/.extraheader")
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
            .expect("a clone gets the token");
        assert!(auth.env().iter().any(|(_, v)| *v == expected_header(TOKEN)));
        assert_eq!(auth.redact(&format!("a {TOKEN} b")), "a *** b");

        // A session's worktree inside the clone gets it too.
        let wt = clone.join(".fleetify-worktrees").join("s1");
        assert!(lab.git(
            &clone,
            &["worktree", "add", "-q", "-b", "s1", &wt.to_string_lossy()]
        ));
        assert!(clone_auth_with(&ctx, &wt).await.is_some());

        // A folder of the user's own, with the same origin, doesn't.
        let own = lab.tmp.path().join("work").join("app");
        repo(&own);
        assert!(clone_auth_with(&ctx, &own).await.is_none());
        // Nor a path that only starts under the clones root.
        let climbing = lab.root().join("..").join("work").join("app");
        assert!(clone_auth_with(&ctx, &climbing).await.is_none());
        // Nor anything, with no token on file.
        assert!(clone_auth_with(&lab.ctx(None), &clone).await.is_none());
        // Nor a clone that fails the checks, nor its worktrees.
        assert!(lab.git(&clone, &["config", "http.proxy", "http://127.0.0.1:9"]));
        assert!(clone_auth_with(&ctx, &clone).await.is_none());
        assert!(clone_auth_with(&ctx, &wt).await.is_none());
    }

    #[test]
    fn errors_lose_the_token_in_both_forms() {
        use base64::Engine;
        let b64 =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{TOKEN}"));
        let text = format!("fatal: {TOKEN} / Authorization: Basic {b64}");
        let red = redact_token(&text, Some(TOKEN));
        assert!(!red.contains(TOKEN) && !red.contains(&b64), "{red}");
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
