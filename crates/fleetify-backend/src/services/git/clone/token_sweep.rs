//! Taking a token that older builds stored in a clone's `.git/config` back
//! out of every clone.

use super::*;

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
pub(super) async fn forget_stored_token(ctx: &CloneCtx, path: &Path) -> bool {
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
pub(super) fn repositories(root: &Path, depth: usize) -> Vec<PathBuf> {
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

pub(super) async fn sweep_with(ctx: &CloneCtx) -> (usize, usize) {
    let repos = repositories(&ctx.root, 6);
    let mut fixed = 0;
    for repo in &repos {
        if forget_stored_token(ctx, repo).await {
            fixed += 1;
        }
    }
    (fixed, repos.len())
}
