//! The git commands a clone runs: clone, ls-remote, fetch, and turning a
//! partial clone into a full one.

use super::*;

/// Run a git command, returning `(rc, stdout, stderr)`, or rc -1 when it
/// couldn't be built (its config couldn't be read), can't start or runs
/// past `timeout_secs`.
pub(super) async fn run(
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

/// `git clone`'s arguments: options, then `--`, then the URL and the folder.
/// `partial` leaves blobs out (`--filter=blob:none`) until they're needed.
pub(super) fn clone_args<'a>(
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

/// The `git clone` of `url` into `path`, run outside any repository. An
/// authenticated clone is a full one: a partial clone fetches missing blobs
/// later, from whatever git runs in it, and those fetches don't have the
/// token.
pub(super) async fn clone_command(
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
pub(super) async fn ls_remote_command(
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
pub(super) async fn fetch_command(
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
pub(super) async fn partial_settings(ctx: &CloneCtx, path: &Path) -> Vec<(String, String)> {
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
pub(super) async fn is_public(ctx: &CloneCtx, url: &str) -> bool {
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
pub(super) async fn make_full(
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
