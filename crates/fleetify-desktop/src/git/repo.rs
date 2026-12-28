//! The working copy: context, diff, branches, checkout, commit, snapshot,
//! push, ensure_repo, pull and the diff summary.

use super::*;

/// Parse `git rev-list --left-right --count <base>...origin/<base>` output
/// ("<ahead>\t<behind>") into the number of commits the local base branch is
/// BEHIND its remote — but ONLY when a pure fast-forward is possible (no
/// local-only commits ahead). Returns 0 when the base is diverged (ahead > 0,
/// where `git pull --ff-only` would reject the sync, so the UI must not offer
/// it) or on any parse failure. Pure (no git/IO) so it unit-tests directly.
pub(super) fn behind_if_fast_forward(left_right: &str) -> i64 {
    let mut it = left_right.split_whitespace();
    let ahead = it.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let behind = it.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    if ahead == 0 {
        behind
    } else {
        0
    }
}

pub async fn get_context(folder: &Path) -> Value {
    let (rc_b, branch, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], folder).await;
    if rc_b != 0 {
        // A repository with no commit yet has no HEAD to name, but it is one,
        // and may hold staged work: only a folder git finds no repository
        // in gets the error, the one Create PR sets a repository up for.
        let (rc_g, _, _) = git(&["rev-parse", "--git-dir"], folder).await;
        if rc_g == 0 {
            return json!({
                "branch": Value::Null,
                "baseBranch": Value::Null,
                "plus": 0,
                "minus": 0,
                "baseBehind": 0,
                "remoteHttpsUrl": Value::Null,
                "unborn": true,
            });
        }
        return json!({ "error": "not a git repository" });
    }
    let branch = branch.trim();
    let branch_v: Value = if branch.is_empty() || branch == "HEAD" {
        Value::Null
    } else {
        json!(branch)
    };

    // The renderer gets this URL: without the credentials an origin remote
    // can hold (`https://user:token@…`).
    let (rc_r, remote, _) = git(&["remote", "get-url", "origin"], folder).await;
    let remote_https = if rc_r == 0 {
        Some(without_credentials(&ssh_to_https(remote.trim())))
    } else {
        None
    };

    // Default integration branch (origin/HEAD → main/master fallback).
    let base = detect_default_branch(folder).await;

    // `files` counts every changed file, binary ones too (`-  -` in numstat).
    let (mut plus, mut minus, mut files) = (0i64, 0i64, 0i64);
    if let Some(b) = &base {
        let range = format!("{b}...HEAD");
        let (rc_d, num, _) = git(
            &["diff", "--numstat", "--end-of-options", &range, "--"],
            folder,
        )
        .await;
        if rc_d == 0 {
            for line in num.lines() {
                let mut it = line.split_whitespace();
                if let (Some(p), Some(m)) = (it.next(), it.next()) {
                    files += 1;
                    plus += p.parse::<i64>().unwrap_or(0);
                    minus += m.parse::<i64>().unwrap_or(0);
                }
            }
        }
    }

    // How far the local base branch is behind its remote tracking branch. This
    // is the honest signal for offering a "Sync <base>" action (replacing the
    // old proxy of "your PR is MERGED"). Computed fetch-free against the
    // last-known `origin/<base>` — the renderer refreshes it with an on-focus
    // fetch — and only when a pure fast-forward is possible (see
    // `behind_if_fast_forward`), so we never advertise a sync `--ff-only` would
    // reject. Uses the DETECTED base name; never assumes "main".
    let mut base_behind: i64 = 0;
    if let Some(b) = &base {
        let (rc_lr, lr, _) = git(
            &[
                "rev-list",
                "--left-right",
                "--count",
                "--end-of-options",
                &format!("{b}...origin/{b}"),
                "--",
            ],
            folder,
        )
        .await;
        if rc_lr == 0 {
            base_behind = behind_if_fast_forward(&lr);
        }
    }

    json!({
        "branch": branch_v,
        "baseBranch": base.map(Value::String).unwrap_or(Value::Null),
        "plus": plus,
        "minus": minus,
        "files": files,
        "baseBehind": base_behind,
        "remoteHttpsUrl": remote_https.map(Value::String).unwrap_or(Value::Null),
    })
}

/// Lightweight live diff for the hover preview: the current branch plus the
/// UNCOMMITTED working-tree change count (`git diff HEAD --numstat`, staged +
/// unstaged). Two git calls run concurrently, so it stays cheap enough to poll
/// at a tight interval — unlike the full `get_context`, which also resolves the
/// remote, the default branch, and the committed base...HEAD diff.
pub async fn working_diff(folder: &Path) -> Value {
    let (branch_res, diff_res, untracked_res) = tokio::join!(
        git(&["rev-parse", "--abbrev-ref", "HEAD"], folder),
        git(&["diff", "HEAD", "--numstat"], folder),
        // New files git doesn't track yet (not ignored ones): `diff` leaves
        // them out, but they are work all the same. A new folder counts once.
        git(
            &[
                "ls-files",
                "--others",
                "--exclude-standard",
                "--directory",
                "--no-empty-directory",
            ],
            folder
        ),
    );

    let (rc_b, branch, _) = branch_res;
    let branch_v = if rc_b != 0 {
        Value::Null
    } else {
        let b = branch.trim();
        if b.is_empty() || b == "HEAD" {
            Value::Null
        } else {
            json!(b)
        }
    };

    let (rc_w, wnum, _) = diff_res;
    let (mut plus, mut minus, mut files) = (0i64, 0i64, 0i64);
    if rc_w == 0 {
        for line in wnum.lines() {
            let mut it = line.split_whitespace();
            if let (Some(p), Some(m)) = (it.next(), it.next()) {
                // A binary file reads `-  -`: no line counts, but still a change.
                files += 1;
                plus += p.parse::<i64>().unwrap_or(0);
                minus += m.parse::<i64>().unwrap_or(0);
            }
        }
    }

    let (rc_u, unum, _) = untracked_res;
    let untracked = if rc_u == 0 {
        unum.lines().filter(|l| !l.trim().is_empty()).count() as i64
    } else {
        0
    };

    json!({ "branch": branch_v, "plus": plus, "minus": minus, "files": files, "untracked": untracked })
}

pub async fn has_gh_cli() -> Value {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    // Bail early if our resolver can't find gh anywhere — covers macOS
    // GUI launches where PATH is stripped of Homebrew dirs.
    if resolve_gh().is_none() {
        return json!({ "ok": false });
    }
    let bin = gh_bin();
    let (rc_v, ver, _) = run(&bin, &["--version"], &cwd, Duration::from_secs(5)).await;
    if rc_v != 0 {
        return json!({ "ok": false });
    }
    let version = ver.lines().next().unwrap_or("").to_string();
    // Probe auth status; non-zero rc means signed out.
    let (rc_a, _o, err) = gh(&["auth", "status"], &cwd).await;
    let authed = rc_a == 0;
    let login = if authed {
        // `gh api user --jq .login` — cheap login probe.
        let (rc_u, name, _) = gh(&["api", "user", "--jq", ".login"], &cwd).await;
        if rc_u == 0 {
            Some(name.trim().to_string())
        } else {
            None
        }
    } else {
        None
    };
    json!({
        "ok": true, "version": version,
        "authed": authed,
        "ghLogin": login.map(Value::String).unwrap_or(Value::Null),
        "error": if authed { Value::Null } else { json!(err.trim()) },
    })
}

pub async fn list_branches(folder: &Path) -> Value {
    let (rc1, local, _) = git(
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        folder,
    )
    .await;
    // `%(symref)` is emitted alongside the name so symbolic refs can be
    // dropped below. `refs/remotes/<remote>/HEAD` is the one that matters:
    // `%(refname:short)` shortens it to the BARE remote name ("origin"),
    // which is not a branch and cannot be checked out into one.
    let (rc2, remote, _) = git(
        &[
            "for-each-ref",
            "--format=%(refname:short)%09%(symref)",
            "refs/remotes",
        ],
        folder,
    )
    .await;
    if rc1 != 0 || rc2 != 0 {
        return json!({ "error": "not a git repository" });
    }
    // The branch HEAD is on. Empty on a detached HEAD (rc still 0), which
    // maps to null so the renderer can fall back sensibly. This key was
    // simply never emitted before — every consumer modelled `current` and
    // permanently received null, so the branch chip showed "—" for every
    // repo that was in fact sitting on main.
    let (rc3, cur, _) = git(&["branch", "--show-current"], folder).await;
    let current = cur.trim().to_string();
    let split = |s: String| -> Vec<String> {
        s.lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    // Remote refs carry a trailing tab + symref target. A non-empty target
    // means the ref is a pointer (origin/HEAD -> origin/main), not a branch,
    // so it never belongs in a list the branch picker offers to check out.
    let split_remote = |s: String| -> Vec<String> {
        s.lines()
            .filter_map(|l| {
                let mut parts = l.splitn(2, '\t');
                let name = parts.next().unwrap_or("").trim();
                let symref = parts.next().unwrap_or("").trim();
                if name.is_empty() || !symref.is_empty() {
                    None
                } else {
                    Some(name.to_string())
                }
            })
            .collect()
    };
    json!({
        "local": split(local),
        "remote": split_remote(remote),
        "current": if rc3 == 0 && !current.is_empty() { json!(current) } else { json!(null) },
    })
}

pub async fn checkout(folder: &Path, branch: &str, force: bool) -> Value {
    if let Some(bad) = bad_branch_name(branch) {
        return bad;
    }
    let mut args: Vec<&str> = vec!["checkout"];
    if force {
        args.push("-f");
    }
    args.extend(["--end-of-options", branch, "--"]);
    // The user picks the branch (branch picker, session toolbar): their
    // checkout, with the repo's hooks and filters.
    let user = GitProfile::UserAction;
    let (rc, _o, err) = run_as(user, "git", &args, folder, Duration::from_secs(8)).await;
    if rc == 0 {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// The commit the user asks for (Commit & push): `git add .` and `git commit`
/// with the repo's hooks, filters and signing, as `git commit` in their
/// terminal runs them, so a project's pre-commit and commit-msg checks
/// (formatters, lint-staged, message rules) hold for it as well. Every other
/// commit Fleetify makes ([`snapshot`]'s, the Create PR flow's, a new repo's
/// first) is its own and runs none of them.
pub async fn commit(folder: &Path, message: &str) -> Value {
    commit_as(GitProfile::UserAction, folder, message).await
}

async fn commit_as(profile: GitProfile, folder: &Path, message: &str) -> Value {
    let timeout = Duration::from_secs(8);
    let (rc_a, _, err_a) = run_as(profile, "git", &["add", "."], folder, timeout).await;
    if rc_a != 0 {
        return json!({ "ok": false, "error": format!("git add failed: {}", err_a.trim()) });
    }
    let (rc, out, err) = run_as(profile, "git", &["commit", "-m", message], folder, timeout).await;
    if rc == 0 {
        json!({ "ok": true, "out": out.trim() })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// Budget for the snapshot before a delete. Stashing a big worktree can
/// take far longer than the 8 s local default, and a cut-off stash means the
/// session isn't deleted.
const SNAPSHOT_GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// [`run`], except that a command still running at `timeout` is killed, and
/// waited for, before this returns: nothing else touches its folder while it
/// might still be at work there. `run` drops a timed-out command without
/// stopping it. Git runs as Fleetify's own call, as in [`run`].
pub async fn run_killing(
    bin: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
) -> (i32, String, String) {
    use tokio::io::AsyncReadExt;
    async fn read_all(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        buf
    }
    let mut cmd = if is_program(bin, "git") {
        match fleetify_core::git::tokio_command_as(bin, GitProfile::Fleetify, Some(cwd), args).await
        {
            Ok(cmd) => cmd,
            Err(e) => return (-1, String::new(), e.to_string()),
        }
    } else {
        let mut cmd = tokio_command(bin);
        cmd.args(args).current_dir(cwd);
        cmd
    };
    let mut child = match cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return (-1, String::new(), e.to_string()),
    };
    let stdout = tokio::spawn(read_all(child.stdout.take()));
    let stderr = tokio::spawn(read_all(child.stderr.take()));
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            let out = stdout.await.unwrap_or_default();
            let err = stderr.await.unwrap_or_default();
            (
                status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out).to_string(),
                String::from_utf8_lossy(&err).to_string(),
            )
        }
        Ok(Err(e)) => (-1, String::new(), e.to_string()),
        Err(_) => {
            // Kill it and wait for it to be gone before anyone goes on.
            let _ = child.kill().await;
            stdout.abort();
            stderr.abort();
            (
                -1,
                String::new(),
                format!(
                    "{bin} timed out after {} s and was stopped",
                    timeout.as_secs()
                ),
            )
        }
    }
}

/// Why the snapshot before a delete saves nothing in a folder
/// ([`snapshot`]).
const LINKED_FOLDER_SNAPSHOT_REFUSAL: &str =
    "A session that runs in a terminal uses this folder. Fleetify commits nothing in it.";

/// What the sidebar saves before it deletes a session: what the session left
/// uncommitted in its own worktree, which the delete then removes. It goes
/// into a named stash (`git stash push --include-untracked -m <message>`) on
/// the repo's usual stash stack, so nothing is committed and no branch
/// moves: an untracked file such as a `.env` is kept in the stash, never
/// added to a commit that could be pushed. Ignored files and nested
/// repositories aren't stashed. The stash lives in the repo's shared refs,
/// so it outlives the worktree, and `git stash list` in the project shows it
/// with the branch (or detached HEAD) it was made on. Returns the stash's
/// commit, or null when the worktree was clean.
///
/// `{ ok: false }` when the stash can't be made, and then the sidebar
/// doesn't delete the session. A stash still running after
/// [`SNAPSHOT_GIT_TIMEOUT`] is stopped before this returns.
///
/// Only at the top of a linked worktree, never in a main checkout: a session
/// that works in place there leaves the folder as it is when it is deleted,
/// and the folder holds the user's own work. Never in the folder of a
/// terminal-linked session, which Fleetify changes nothing in on its own, as
/// [`ensure_repo`] doesn't: a terminal may be at work in it right now. The
/// renderer doesn't ask for either; this holds whoever asks.
///
/// A commit the user asks for is [`commit`]'s, which goes where it is told.
pub async fn snapshot(folder: &Path, message: &str) -> Value {
    let path = folder.to_string_lossy();
    if fleetify_backend::services::cli_sessions::is_terminal_linked_folder(&path).await {
        return json!({
            "ok": false,
            "code": "LINKED_TO_CLI",
            "error": LINKED_FOLDER_SNAPSHOT_REFUSAL,
        });
    }
    // The stash stays inside the folder only when git's working tree is the
    // folder: a repository's `core.worktree` can point git anywhere, and
    // `stash --include-untracked` would take (and remove) what it finds there.
    if let Some(refusal) = foreign_worktree(folder, false).await {
        return refusal;
    }
    if !is_worktree_top(folder).await {
        return json!({
            "ok": false,
            "code": "NOT_A_WORKTREE",
            "error": "Not a session worktree. Fleetify saves nothing here.",
        });
    }
    let (rc, status, err) = run_killing(
        "git",
        &["status", "--porcelain", "--untracked-files=all"],
        folder,
        SNAPSHOT_GIT_TIMEOUT,
    )
    .await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    if status.trim().is_empty() {
        return json!({ "ok": true, "stash": null });
    }
    let (rc, _, err) = run_killing(
        "git",
        &["stash", "push", "--include-untracked", "--message", message],
        folder,
        SNAPSHOT_GIT_TIMEOUT,
    )
    .await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    let (rc, stash, _) = git(&["rev-parse", "--verify", "--quiet", "refs/stash"], folder).await;
    let stash = stash.trim();
    json!({ "ok": true, "stash": if rc == 0 && !stash.is_empty() { json!(stash) } else { json!(null) } })
}

/// Whether `folder` is the top of a linked worktree (`git worktree add`), as
/// opposed to a main checkout or a folder inside one: git says its git dir
/// is not the repo's common git dir. Stricter than [`is_linked_worktree`],
/// whose `.git` file is also what a submodule has.
async fn is_worktree_top(folder: &Path) -> bool {
    let (rc, out, _) = git(
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ],
        folder,
    )
    .await;
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let [top, git_dir, common] = lines.as_slice() else {
        return false;
    };
    if rc != 0 {
        return false;
    }
    let same = |a: &Path, b: &Path| {
        fleetify_core::canonicalize_or_keep(a) == fleetify_core::canonicalize_or_keep(b)
    };
    same(Path::new(top), folder) && !same(Path::new(git_dir), Path::new(common))
}

/// The push of Commit & push: the user's own, with the repo's pre-push hook
/// (git-lfs uploads its objects there) and network settings.
pub async fn push(folder: &Path) -> Value {
    let user = GitProfile::UserAction;
    let (rc, out, err) = run_network(user, &["push"], folder, Duration::from_secs(8)).await;
    if rc == 0 {
        json!({ "ok": true, "out": out.trim() })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// The NOAUTH dev stub identity (see [`crate::auth`]): a synthetic
/// "John Doe <john.doe@fleetify.local>" the desktop UI signs in as when
/// `FLEETIFY_NOAUTH=1`. It is NOT a real committer and must never reach a
/// repo's git config — otherwise every commit made in that working tree
/// (the snapshot-before-archive in `sidebar.tsx`, agent commits, and the
/// developer's own commits) is attributed to "John Doe". GitHub's
/// squash-merge then folds that author into a phantom `Co-authored-by:`
/// trailer, which is why merged PRs showed "3 people".
pub(super) const NOAUTH_STUB_EMAIL: &str = "john.doe@fleetify.local";

pub async fn ensure_repo(folder: &Path, name: Option<&str>, email: Option<&str>) -> Value {
    let path = folder.to_string_lossy().to_string();

    // Never in the folder of a terminal-linked session. That folder is one
    // the user works in from a terminal, a home or data folder as likely as
    // a project, and they did not pick it in Fleetify: the auto-init below
    // would `git init` it and commit whatever it holds, and the identity
    // seeding would write into a repo that is already there. The renderer
    // doesn't ask for such a session; this holds whoever asks.
    if fleetify_backend::services::cli_sessions::is_terminal_linked_folder(&path).await {
        return json!({
            "ok": false,
            "code": "LINKED_TO_CLI",
            "error": fleetify_backend::services::cli_sessions::LINKED_FOLDER_REFUSAL,
        });
    }

    // Snapshot the repo's *local* committer identity BEFORE auto-init can
    // seed a placeholder. A non-empty value here means the repo already
    // carries an identity of its own that we must never overwrite. (Global
    // scope is excluded on purpose: a global identity is a fine fallback
    // and isn't ours to replace at the repo level.) A folder without a repo
    // of its own has none: inside another repo, such as a home folder kept
    // in git, `--local` would name that one's.
    let is_repo = fleetify_backend::services::worktree::has_own_git(&path);
    let had_name = is_repo
        && !git(&["config", "--local", "--get", "user.name"], folder)
            .await
            .1
            .trim()
            .is_empty();
    let had_email = is_repo
        && !git(&["config", "--local", "--get", "user.email"], folder)
            .await
            .1
            .trim()
            .is_empty();

    // Delegate to the backend's auto-init (init -b main +
    // identity seed + .gitignore + initial commit).
    let _ = fleetify_backend::services::worktree::ensure_git_repo(&path).await;

    // Apply the caller's identity ONLY to seed a repo that had no local
    // identity of its own, and NEVER write the NOAUTH "John Doe" stub —
    // the two rules that keep "John Doe" out of real commit history.
    let is_noauth_stub = matches!(
        email.map(str::trim),
        Some(e) if e.eq_ignore_ascii_case(NOAUTH_STUB_EMAIL)
    );
    // Nor where the init failed: git would write it to the repo around the folder.
    if !is_noauth_stub && fleetify_backend::services::worktree::has_own_git(&path) {
        if !had_name {
            if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
                let _ = git(&["config", "user.name", n], folder).await;
            }
        }
        if !had_email {
            if let Some(e) = email.map(str::trim).filter(|e| !e.is_empty()) {
                let _ = git(&["config", "user.email", e], folder).await;
            }
        }
    }

    if fleetify_backend::services::worktree::is_git_repo(&path).await {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "error": "failed to init repo" })
    }
}

pub async fn pull_latest(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    // The user's Pull (Cmd+Shift+L): their ssh command, credentials and
    // hooks, as `git pull` in a terminal. It runs as `pull --ff-only origin
    // <base>` does, in two steps: the fetches go to the network (with the
    // token, in a clone), and the fast-forward, which checks files out, runs
    // locally with no token in its environment.
    let user = GitProfile::UserAction;
    let timeout = Duration::from_secs(8);
    let (rc1, _o, err1) = run_network(user, &["fetch", "origin"], folder, timeout).await;
    if rc1 != 0 {
        return json!({ "ok": false, "error": format!("fetch: {}", err1.trim()) });
    }
    let fetch = [
        "-c",
        "fetch.writeFetchHEAD=true",
        "fetch",
        "--end-of-options",
        "origin",
        base,
    ];
    let (rc2, _o, err2) = run_network(user, &fetch, folder, timeout).await;
    if rc2 != 0 {
        return json!({ "ok": false, "error": err2.trim() });
    }
    let merge = ["merge", "--ff-only", "FETCH_HEAD"];
    let (rc2, _o, err2) = run_as(user, "git", &merge, folder, timeout).await;
    if rc2 == 0 {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "error": err2.trim() })
    }
}

pub async fn diff_summary(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    let base_ref = format!("origin/{base}");
    let range = format!("{base_ref}...HEAD");
    let (rc, out, err) = git(
        &["diff", "--numstat", "--end-of-options", &range, "--"],
        folder,
    )
    .await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    let lines: Vec<Value> = out
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let p = it.next()?;
            let m = it.next()?;
            let f = it.next()?;
            Some(json!({
                "file": f,
                "plus": p.parse::<i64>().unwrap_or(0),
                "minus": m.parse::<i64>().unwrap_or(0),
            }))
        })
        .collect();
    json!({
        "baseRef": base_ref,
        "headRef": "HEAD",
        "diffLines": lines,
    })
}
