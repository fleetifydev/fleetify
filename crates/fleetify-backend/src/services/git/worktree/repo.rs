//! Running git in a project, and what a project is: a repository, its
//! current and default branch, the base a session branches from.

use super::*;

/// Longest a worktree git call is waited on. The fetch before a new round
/// goes over the network, and with no limit a stalled connection (or a
/// credential prompt) held the request forever. The git process isn't
/// killed when this runs out: a killed git can leave `index.lock` behind
/// and wedge the repo; left alone it finishes and cleans up after itself.
const GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

pub(super) async fn git(args: &[&str], cwd: &str) -> (i32, String, String) {
    git_with(args, cwd, None).await
}

/// [`git`], and with `auth`, git gets the linked GitHub token through its
/// environment (`clone::clone_auth`) and the output loses it.
pub(super) async fn git_with(
    args: &[&str],
    cwd: &str,
    auth: Option<&crate::services::git::clone::CloneAuth>,
) -> (i32, String, String) {
    let run = async {
        let mut cmd = fleetify_core::git::tokio_command(Some(Path::new(cwd)), args).await?;
        if let Some(auth) = auth {
            cmd.envs(auth.env());
        }
        // Nothing can answer a prompt here: fail at once instead.
        cmd.stdin(std::process::Stdio::null()).output().await
    };
    let out = match tokio::time::timeout(GIT_TIMEOUT, run).await {
        Ok(out) => out,
        Err(_) => {
            return (
                -1,
                String::new(),
                format!("git {} timed out", args.join(" ")),
            )
        }
    };
    let redact = |text: &[u8]| {
        let text = String::from_utf8_lossy(text).trim().to_string();
        match auth {
            Some(auth) => auth.redact(&text),
            None => text,
        }
    };
    match out {
        Ok(o) => {
            let mut stderr = redact(&o.stderr);
            if let Some(why) = fleetify_core::git::explain_failure(&stderr) {
                stderr = format!("{stderr}\n{why}");
            }
            (o.status.code().unwrap_or(-1), redact(&o.stdout), stderr)
        }
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

pub async fn is_git_repo(path: &str) -> bool {
    let (rc, out, _) = git(&["rev-parse", "--is-inside-work-tree"], path).await;
    rc == 0 && out == "true"
}

/// Strict variant of `is_git_repo`: true only when the folder owns its
/// own `.git` (dir for a normal repo, file for a worktree checkout) at
/// the top level. `is_git_repo` returns true for ANY folder that lives
/// inside an ancestor repo (e.g. a fresh subfolder under `$HOME` when
/// `$HOME` is itself a git repo) — which makes `ensure_git_repo` skip
/// init even though the user explicitly picked this subfolder as their
/// workspace. The strict check lets us decide based on the user's
/// intent: this folder is the workspace, so it should be its own repo
/// root with its own `.fleetify-worktrees/` next to its own `.git`.
pub fn has_own_git(path: &str) -> bool {
    Path::new(path).join(".git").exists()
}

pub(super) async fn current_branch(path: &str) -> Option<String> {
    let (rc, out, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], path).await;
    if rc != 0 || out.is_empty() || out == "HEAD" {
        None
    } else {
        Some(out)
    }
}

pub(super) async fn detect_default_branch(path: &str) -> Option<String> {
    let (rc, out, _) = git(
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        path,
    )
    .await;
    if rc == 0 && !out.is_empty() {
        return Some(
            out.split_once('/')
                .map(|(_, b)| b.to_string())
                .unwrap_or(out),
        );
    }
    for c in ["main", "master"] {
        let (rc2, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{c}"),
            ],
            path,
        )
        .await;
        if rc2 == 0 {
            return Some(c.into());
        }
    }
    None
}

/// Lexical "is `path` inside `root`?" check. `clone_or_pull` builds clone
/// paths by joining the clones root, so a plain prefix test is reliable
/// without `canonicalize` (which would also fail for not-yet-created
/// paths). Kept pure for unit testing.
pub(super) fn is_under(path: &str, root: &Path) -> bool {
    Path::new(path).starts_with(root)
}

/// Resolve the base ref a new worktree branch is carved from.
///
/// Managed clones (under `<fleetify_home>/clones/`) are pristine mirrors —
/// Fleetify never commits to their default branch, and reuse only `fetch`es
/// (advancing `origin/<default>`, not local HEAD). So carve those off the
/// freshly-fetched `origin/<default>` to start current. User-picked folders
/// start from their default branch (main/master) too, so new sessions begin
/// on a clean main rather than whatever branch happens to be checked out.
pub(super) async fn resolve_base(project_path: &str) -> Result<String, WorktreeError> {
    let clones_root = fleetify_core::fleetify_home().join("clones");
    if is_under(project_path, &clones_root) {
        if let Some(d) = detect_default_branch(project_path).await {
            let (rc_v, _, _) = git(
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/origin/{d}"),
                ],
                project_path,
            )
            .await;
            if rc_v == 0 {
                return Ok(format!("origin/{d}"));
            }
        }
    }

    // User-picked folders: base new sessions off the repo's DEFAULT branch
    // (main/master) rather than whatever branch is currently checked out, so
    // work always starts from a clean main. Prefer the local default branch,
    // fall back to its remote-tracking ref, then to HEAD when neither resolves
    // (detached HEAD, or a repo with no main/master at all).
    if let Some(d) = detect_default_branch(project_path).await {
        let (rc_l, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{d}"),
            ],
            project_path,
        )
        .await;
        if rc_l == 0 {
            return Ok(d);
        }
        let (rc_r, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{d}"),
            ],
            project_path,
        )
        .await;
        if rc_r == 0 {
            return Ok(format!("origin/{d}"));
        }
    }

    let (rc_h, head, err) = git(&["rev-parse", "--abbrev-ref", "HEAD"], project_path).await;
    if rc_h != 0 {
        return Err(WorktreeError(format!("could not resolve HEAD: {err}")));
    }
    Ok(if head.is_empty() { "HEAD".into() } else { head })
}

pub async fn ensure_git_repo(project_path: &str) -> bool {
    // Strict ownership check (`<path>/.git` exists) rather than git's
    // own "are we inside SOME repo" probe. A folder nested inside an
    // ancestor repo (e.g. a fresh subfolder under `$HOME` when `$HOME`
    // itself is a git repo) would pass `is_git_repo` and skip init,
    // and `ensure_worktree`'s `rev-parse --show-toplevel` would then
    // create `.fleetify-worktrees/` in the ANCESTOR root — invisible
    // from the user's folder. The strict check forces a nested init
    // so the user's picked folder becomes its own repo root.
    if has_own_git(project_path) {
        return false;
    }
    let (rc, _, _) = git(&["init", "-b", "main"], project_path).await;
    if rc != 0 {
        let (rc2, _, _) = git(&["init"], project_path).await;
        if rc2 != 0 {
            return false;
        }
        let (rc_b, branch_out, _) = git(&["symbolic-ref", "--short", "HEAD"], project_path).await;
        if rc_b == 0 && !branch_out.is_empty() && branch_out != "main" {
            let _ = git(&["branch", "-m", &branch_out, "main"], project_path).await;
        }
    }
    // Seed user identity ONLY when local has none — never overwrite user config.
    let (rc_n, name_out, _) = git(&["config", "--get", "user.name"], project_path).await;
    if rc_n != 0 || name_out.is_empty() {
        let _ = git(&["config", "user.name", "Fleet User"], project_path).await;
    }
    let (rc_e, email_out, _) = git(&["config", "--get", "user.email"], project_path).await;
    if rc_e != 0 || email_out.is_empty() {
        let _ = git(
            &["config", "user.email", "fleet@fleetify.dev"],
            project_path,
        )
        .await;
    }
    ensure_gitignore_initial(Path::new(project_path));
    let _ = git(&["add", "."], project_path).await;
    let _ = git(
        &["commit", "-m", "Initial commit", "--allow-empty"],
        project_path,
    )
    .await;
    true
}

/// What a session's own worktree holds that its project's base branch
/// doesn't ([`worktree_changes`]).
#[derive(Debug, serde::Serialize)]
pub struct WorktreeChanges {
    /// The branch it is compared with, e.g. `main`.
    pub base: String,
    /// The files its commits changed since it left the base.
    pub committed_files: Vec<String>,
    /// The subjects of its commits since then, newest first.
    pub commits: Vec<String>,
    /// The files changed and not committed yet, new ones too.
    pub uncommitted_files: Vec<String>,
}

/// What the worktree at `worktree_path`, of the project at `project_path`,
/// changed: committed since it left the project's base ([`resolve_base`]),
/// and not committed yet. Each list holds at most `max` entries. `None`
/// when git can't compare it with the base.
pub async fn worktree_changes(
    project_path: &str,
    worktree_path: &str,
    max: usize,
) -> Option<WorktreeChanges> {
    let base = resolve_base(project_path).await.ok()?;
    // The base as a commit of the project's checkout: a bare `HEAD` (a
    // detached checkout with no default branch) would name the worktree's
    // own HEAD once the commands run there.
    let (rc_sha, sha, _) = git(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base}^{{commit}}"),
        ],
        project_path,
    )
    .await;
    if rc_sha != 0 || sha.is_empty() {
        return None;
    }
    let lines = |out: String| -> Vec<String> {
        out.lines()
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.is_empty())
            .take(max)
            .map(str::to_string)
            .collect()
    };
    // Paths as they are, not octal-quoted when they hold non-ASCII.
    let (rc, committed, _) = git(
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            &format!("{sha}...HEAD"),
        ],
        worktree_path,
    )
    .await;
    if rc != 0 {
        return None;
    }
    let (_, commits, _) = git(
        &[
            "log",
            "--format=%s",
            &format!("-n{max}"),
            &format!("{sha}..HEAD"),
        ],
        worktree_path,
    )
    .await;
    // Tracked files changed (staged or not), then new files git doesn't
    // ignore. `git status` would give both, but its lines start with a
    // space that the trimmed output loses.
    let (_, changed, _) = git(
        &["-c", "core.quotePath=false", "diff", "--name-only", "HEAD"],
        worktree_path,
    )
    .await;
    let (_, untracked, _) = git(
        &[
            "-c",
            "core.quotePath=false",
            "ls-files",
            "--others",
            "--exclude-standard",
        ],
        worktree_path,
    )
    .await;
    let mut uncommitted = lines(changed);
    for f in lines(untracked) {
        if uncommitted.len() >= max {
            break;
        }
        if !uncommitted.contains(&f) {
            uncommitted.push(f);
        }
    }
    Some(WorktreeChanges {
        base,
        committed_files: lines(committed),
        commits: lines(commits),
        uncommitted_files: uncommitted,
    })
}
