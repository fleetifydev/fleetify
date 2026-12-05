//! The branches of a remote, listed without cloning it.

use super::*;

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
pub(super) fn parse_ls_remote(out: &str) -> RemoteBranches {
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

pub(super) async fn list_remote_branches_with(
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
