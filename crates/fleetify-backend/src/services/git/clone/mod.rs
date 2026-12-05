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

mod auth;
mod commands;
mod ctx;
mod naming;
mod remote_branches;
mod token;
mod token_sweep;

pub use auth::*;
use commands::*;
use ctx::*;
pub use naming::*;
pub use remote_branches::*;
pub use token::*;
pub use token_sweep::*;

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

#[cfg(test)]
mod tests;
