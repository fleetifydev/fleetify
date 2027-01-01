//! The base branch: detecting and setting it, syncing, fetching, carving
//! the next round's branch, and the preflight check.

use super::*;

pub(super) async fn detect_default_branch(folder: &Path) -> Option<String> {
    // 1. User-set per-repo override (`git config fleetify.baseBranch`) —
    //    the "Create new main branch" picker action writes this so the
    //    UI / Create-PR / branch carve all converge on the chosen base
    //    without touching the actual remote `HEAD` ref or collaborators'
    //    clones. Only honour it when the branch still exists locally.
    let (rc, out, _) = git(&["config", "--get", "fleetify.baseBranch"], folder).await;
    if rc == 0 && fleetify_core::git::is_valid_branch_name(out.trim()) {
        let candidate = out.trim().to_string();
        let (rc_v, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{candidate}"),
            ],
            folder,
        )
        .await;
        if rc_v == 0 {
            return Some(candidate);
        }
    }
    // 2. Server-declared default via origin/HEAD.
    let (rc, out, _) = git(
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        folder,
    )
    .await;
    if rc == 0 && !out.trim().is_empty() {
        let v = out.trim();
        let name = v
            .split_once('/')
            .map(|(_, b)| b.to_string())
            .unwrap_or_else(|| v.to_string());
        if fleetify_core::git::is_valid_branch_name(&name) {
            return Some(name);
        }
    }
    // 3. Local fallbacks.
    for c in ["main", "master"] {
        let (rc2, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{c}"),
            ],
            folder,
        )
        .await;
        if rc2 == 0 {
            return Some(c.into());
        }
    }
    None
}

/// Create (or reuse) a branch and pin it as this clone's logical base
/// via `git config fleetify.baseBranch`. Drives the "Create new main
/// branch" picker action: nondestructive — does not push, rename, or
/// touch `refs/remotes/origin/HEAD`, so collaborators / the GitHub
/// repo's default branch stay exactly as they were.
///
/// • If `new_branch` already exists, just promote it.
/// • Otherwise carve it from the currently-detected base (or `HEAD`
///   if there isn't one yet — a fresh repo with no remote).
pub async fn set_base_branch(folder: &Path, new_branch: &str) -> Value {
    let trimmed = new_branch.trim();
    if trimmed.is_empty() {
        return json!({ "ok": false, "error": "branch name is required" });
    }
    // Git's branch-name rules, checked here so the user gets a clear
    // message instead of git's terse one, and so no name reaches git as an
    // option.
    if let Some(bad) = bad_branch_name(trimmed) {
        return bad;
    }

    let (rc_exists, _, _) = git(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{trimmed}"),
        ],
        folder,
    )
    .await;
    if rc_exists != 0 {
        // Carve from the currently-detected base, or HEAD as a last
        // resort. Falling back to HEAD covers the "fresh init, no remote,
        // no main yet" case — gives the user *something* to branch off.
        let from = detect_default_branch(folder)
            .await
            .unwrap_or_else(|| "HEAD".to_string());
        let (rc, _, err) = git(&["branch", "--end-of-options", trimmed, &from], folder).await;
        if rc != 0 {
            return json!({
                "ok": false,
                "error": format!("git branch {trimmed} {from}: {}", err.trim())
            });
        }
    }
    let (rc_cfg, _, err) = git(&["config", "fleetify.baseBranch", trimmed], folder).await;
    if rc_cfg != 0 {
        return json!({
            "ok": false,
            "error": format!("git config fleetify.baseBranch: {}", err.trim())
        });
    }
    json!({ "ok": true, "base": trimmed })
}

/// `git fetch origin` + checkout base + ff-pull + return to original branch
/// (refreshes the local base branch without leaving the user stranded on
/// it).
pub async fn sync_main(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    let prev = current_branch_str(folder)
        .await
        .unwrap_or_else(|| "HEAD".to_string());
    // All the network work happens here, before any checkout. A `pull`
    // between the two checkouts went to the network again under the 8 s
    // local cap; on a timeout the restoring checkout then ran while the
    // pull was still going.
    // Sync is the user's (their click, or the one their Merge leads to):
    // their ssh command, credentials and hooks, as in a terminal.
    let user = GitProfile::UserAction;
    let (rcf, _o, errf) =
        run_network(user, &["fetch", "origin"], folder, NETWORK_GIT_TIMEOUT).await;
    if rcf != 0 {
        return json!({ "ok": false, "error": format!("fetch: {}", errf.trim()) });
    }
    let (rcc, _o, errc) = user_git(&["checkout", "--end-of-options", base, "--"], folder).await;
    if rcc != 0 {
        return json!({ "ok": false, "error": format!("checkout {base}: {}", errc.trim()) });
    }
    let upstream = format!("origin/{base}");
    let (rcp, _o, errp) = user_git(
        &["merge", "--ff-only", "--end-of-options", &upstream],
        folder,
    )
    .await;
    let restore = ["checkout", "--end-of-options", &prev, "--"];
    if rcp != 0 {
        let _ = user_git(&restore, folder).await;
        return json!({ "ok": false, "error": format!("merge --ff-only {upstream}: {}", errp.trim()) });
    }
    let _ = user_git(&restore, folder).await;
    json!({ "ok": true, "base": base, "prevBranch": prev })
}

/// Best-effort `git fetch origin <base>` (fetch-only, NO checkout) so the
/// renderer's `baseBehind` indicator reflects the latest remote without the
/// heavier `sync_main` (which checks out + pulls). Drives the on-focus refresh
/// behind the standalone "Sync <base>" action. Failure is reported but
/// non-fatal — an offline / no-remote repo just leaves baseBehind unchanged.
pub async fn fetch_base(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    let (rc, _o, err) = run_network(
        GitProfile::Fleetify,
        &["fetch", "--end-of-options", "origin", base],
        folder,
        Duration::from_secs(8),
    )
    .await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    json!({ "ok": true })
}

/// Carve a new feature branch from `base`. Best-effort fetches the
/// latest `origin/<base>` first so the new branch starts at the freshest
/// commit instead of a stale local base — equivalent semantically to
/// "merge main into the new branch" without needing the local base to
/// be clean or fast-forward-able. Falls back to the local base when
/// origin is missing / offline / the fetch fails. `--no-track` keeps
/// the feature branch from latching onto origin/main and pulling main
/// commits on a later `git pull`.
pub async fn carve_next_round(folder: &Path, branch: &str, base: &str) -> Value {
    // Try to refresh the base from origin. Failure is non-fatal — `origin`
    // may not exist yet (fresh repo, no remote), the fetch may time out,
    // or the user may be offline. We just decide downstream whether to
    // carve from origin/<base> (if rev-parse confirms the ref landed) or
    // fall back to local <base>.
    if let Some(bad) = bad_branch_name(branch).or_else(|| bad_branch_name(base)) {
        return bad;
    }
    let _ = run_network(
        GitProfile::Fleetify,
        &["fetch", "--end-of-options", "origin", base],
        folder,
        Duration::from_secs(8),
    )
    .await;
    let (rc_ref, _, _) = git(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{base}"),
        ],
        folder,
    )
    .await;
    let fetched_remote = rc_ref == 0;
    let from = if fetched_remote {
        format!("origin/{base}")
    } else {
        base.to_string()
    };

    // This runs on its own, so a filter of the repo's own doesn't run, and a
    // checkout that rewrites a file it applies to would stop halfway.
    if let Some(driver) = own_filter_in_the_way(folder, &from).await {
        return json!({
            "ok": false,
            "error": format!(
                "The filter \"{driver}\" comes from this repository's own git config, and \
                 Fleetify runs no command from a repository's config on its own. Starting the \
                 next round would check out files it applies to, so Fleetify stopped before \
                 changing anything. Switch to the new branch from a terminal."
            ),
        });
    }
    let (rc, _o, err) = git(
        &[
            "checkout",
            "--no-track",
            "-b",
            branch,
            "--end-of-options",
            &from,
            "--",
        ],
        folder,
    )
    .await;
    if rc == 0 {
        json!({
            "ok": true,
            "branch": branch,
            "base": base,
            "fetchedRemote": fetched_remote,
        })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// Detect common pre-PR issues. Reports but does not fix; the renderer
/// surfaces fixes through `applyPreflightFix`.
pub async fn preflight_check(folder: &Path) -> Value {
    let mut issues: Vec<Value> = Vec::new();
    let path = folder.to_string_lossy().to_string();
    if !fleetify_backend::services::worktree::is_git_repo(&path).await {
        issues.push(json!({
            "type": "not-a-repo",
            "message": "Not a git repository.",
            "suggestion": "Run gitEnsureRepo to initialize."
        }));
        return json!({ "ok": false, "issues": issues });
    }
    let (rc_top, root, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    if rc_top == 0 {
        let g = std::path::Path::new(root.trim()).join(".git");
        if g.join("REBASE_HEAD").exists()
            || g.join("rebase-merge").is_dir()
            || g.join("rebase-apply").is_dir()
        {
            issues.push(json!({
                "type": "mid-rebase",
                "message": "Repository is in the middle of a rebase.",
                "suggestion": "Run `git rebase --continue` or `git rebase --abort`."
            }));
        }
        if g.join("MERGE_HEAD").exists() {
            issues.push(json!({
                "type": "mid-merge",
                "message": "Repository is in the middle of a merge.",
                "suggestion": "Run `git merge --continue` or `git merge --abort`."
            }));
        }
    }
    if current_branch_str(folder).await.is_none() {
        issues.push(json!({
            "type": "detached-head",
            "message": "HEAD is detached.",
            "suggestion": "Check out a branch before creating a PR."
        }));
    }
    let (rc_h, _o, _e) = git(&["rev-parse", "HEAD"], folder).await;
    if rc_h != 0 {
        issues.push(json!({
            "type": "nested-no-commits",
            "message": "No commits in this repository yet.",
            "suggestion": "Commit at least one file before creating a PR."
        }));
    }
    json!({ "ok": issues.is_empty(), "issues": issues })
}

pub(crate) async fn current_branch_str(folder: &Path) -> Option<String> {
    let (rc, out, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], folder).await;
    let v = out.trim().to_string();
    if rc != 0 || v.is_empty() || v == "HEAD" {
        None
    } else {
        Some(v)
    }
}

/// `git@github.com:foo/bar.git` and `ssh://git@github.com/foo/bar.git` →
/// `https://github.com/foo/bar.git` (HTTPS already passes through). Any other
/// remote stays as it is: a folder, say, is no page.
pub(super) fn ssh_to_https(url: &str) -> String {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("git@") {
        if let Some((host, path)) = rest.split_once(':') {
            return format!("https://{host}/{path}");
        }
    }
    let ssh = url::Url::parse(u).ok().filter(|url| url.scheme() == "ssh");
    if let Some((host, path)) = ssh
        .as_ref()
        .and_then(|url| Some((url.host_str()?, url.path())))
    {
        // The user and the port are ssh's own. GitHub has a host for its port 443.
        let host = match host {
            "ssh.github.com" => "github.com",
            host => host,
        };
        return format!("https://{host}{path}");
    }
    u.to_string()
}
