//! The credentials a later fetch or push in a clone gets.

use super::*;

/// The linked GitHub token, for a network git call (a fetch, a push) that
/// Fleetify makes in a clone it manages, with the URL it is for and its
/// [`Pins`]. Got only from [`clone_auth`].
pub struct CloneAuth {
    pub(super) token: String,
    pub(super) url: String,
    pub(super) pins: Pins,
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

pub(super) async fn clone_auth_with(
    ctx: &CloneCtx,
    folder: &Path,
) -> Result<Option<CloneAuth>, Withheld> {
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

pub(super) async fn push_auth_with(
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
