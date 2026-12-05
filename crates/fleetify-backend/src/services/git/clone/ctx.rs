//! The context of a git call: the git version, the proxy and the network
//! settings that decide whether the token may go along.

use super::*;

/// The keys that change where or how git connects, which a repository's
/// own config may not set for the token to go along: any `http.*` (a proxy,
/// TLS checks, certificates), any `url.*` (rewrites), and a remote's helper,
/// push URL or proxy.
pub(super) const NETWORK_KEYS: &str = r"^(http\..*|url\..*|remote\..*\.(vcs|pushurl|proxy))$";

/// `key` as a [`Withheld::RepoConfig`] names it: its subsection, which can be
/// a URL, left out.
pub(super) fn key_shape(key: &str) -> String {
    match (key.split_once('.'), key.rsplit_once('.')) {
        (Some((section, rest)), Some((_, var))) if rest.contains('.') => {
            format!("{section}.*.{var}")
        }
        _ => key.to_string(),
    }
}

/// How a git call here authenticates.
#[derive(Clone, Copy)]
pub(super) enum Auth<'a> {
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
pub(super) struct CloneCtx {
    pub(super) root: PathBuf,
    pub(super) token: Option<String>,
    /// Added to every git call's environment. Empty outside tests.
    pub(super) env: Vec<(OsString, OsString)>,
    /// The base URL the token is for: [`GITHUB_BASE`], or a test's server.
    pub(super) github: String,
    /// git's version, when a test sets one; read from git otherwise.
    pub(super) git_version: Option<(u32, u32)>,
}

impl CloneCtx {
    pub(super) fn current() -> Self {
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
    pub(super) fn token_for(&self, url: &str) -> Option<&str> {
        let token = self.token.as_deref()?;
        let rest = url.strip_prefix(self.github.as_str())?;
        (!rest.is_empty() && !rest.contains('@')).then_some(token)
    }

    /// `url` without the token clones made before it moved to the
    /// environment stored in it: `https://x-access-token:<token>@github.com/<rest>`
    /// becomes `https://github.com/<rest>`. `None` for any other URL,
    /// credentials the user wrote into a URL themselves included.
    pub(super) fn without_stored_token(&self, url: &str) -> Option<String> {
        let (scheme, host) = self.github.split_once("://")?;
        let rest = url.strip_prefix(&format!("{scheme}://x-access-token:"))?;
        let (token, path) = rest.split_once(&format!("@{host}"))?;
        if token.is_empty() || token.contains(['@', '/']) {
            return None;
        }
        Some(format!("{}{path}", self.github))
    }

    /// Whether git is `at_least` this version.
    pub(super) async fn has_git(&self, at_least: (u32, u32)) -> bool {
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
    pub(super) fn scratch(&self) -> std::io::Result<PathBuf> {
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
    pub(super) async fn git(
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
    pub(super) async fn git_outside(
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
pub(super) fn parse_git_version(out: &str) -> Option<(u32, u32)> {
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
pub(super) async fn pins_for(ctx: &CloneCtx, url: &str) -> Pins {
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
pub(super) async fn repo_network_key(ctx: &CloneCtx, path: &Path) -> Result<(), Withheld> {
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
pub(super) async fn url_auth(ctx: &CloneCtx, url: &str) -> Result<Option<CloneAuth>, Withheld> {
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
pub(super) async fn repo_auth(ctx: &CloneCtx, path: &Path) -> Result<Option<CloneAuth>, Withheld> {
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
