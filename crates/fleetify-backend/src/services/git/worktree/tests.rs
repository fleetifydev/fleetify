use super::*;

fn git_available() -> bool {
    fleetify_core::process::command("git")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Regression: an EXISTING repo with no `.gitignore` got no ignore entry at
/// all — `ensure_worktrees_ignored` bailed on the missing file. The next
/// `git add -A` (Create PR runs one) then staged `.fleetify-worktrees/<id>`
/// as an embedded git repository and committed a gitlink into the user's
/// PR. Observed live: `ok · git add -A (pre-push) · warning: adding
/// embedded git repository: .fleetify-worktrees/5f5db2e0-…`.
#[test]
fn worktrees_ignored_via_info_exclude_when_there_is_no_gitignore() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    assert!(fleetify_core::process::command("git")
        .args(["init", "-b", "main"])
        .current_dir(repo)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false));
    assert!(!repo.join(".gitignore").exists());

    ensure_worktrees_ignored(repo);

    // No `.gitignore` conjured into a repo that deliberately has none…
    assert!(!repo.join(".gitignore").exists());
    // …but git now ignores the dir all the same.
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert!(
        exclude
            .lines()
            .any(|l| l.trim().trim_end_matches('/') == WORKTREES_DIRNAME),
        "info/exclude missing the entry: {exclude}"
    );

    // Idempotent — a second call must not duplicate the entry.
    ensure_worktrees_ignored(repo);
    let again = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert_eq!(
        again.matches(WORKTREES_DIRNAME).count(),
        1,
        "entry duplicated: {again}"
    );
}

/// The point of the ignore: `git add -A` (which Create PR runs before it
/// pushes) must not stage the session worktree as an embedded repo.
#[test]
fn git_add_all_skips_the_worktrees_dir_once_ignored() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    let run = |args: &[&str], cwd: &Path| {
        fleetify_core::process::command("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !run(&["init", "-b", "main"], repo) {
        return;
    }
    let _ = run(&["config", "user.email", "t@x"], repo);
    let _ = run(&["config", "user.name", "T"], repo);
    std::fs::write(
        repo.join("app.js"),
        "export const a = 1;
",
    )
    .unwrap();
    assert!(run(&["add", "-A"], repo) && run(&["commit", "-m", "init"], repo));

    // A session worktree: a nested repo, exactly what git turns into a gitlink.
    let wt = repo.join(WORKTREES_DIRNAME).join("sid-1");
    std::fs::create_dir_all(&wt).unwrap();
    assert!(run(&["init", "-b", "main"], &wt));
    std::fs::write(wt.join("scratch.txt"), "x").unwrap();

    ensure_worktrees_ignored(repo);
    assert!(run(&["add", "-A"], repo));

    let staged = fleetify_core::process::command("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(repo)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(
        !staged.contains(WORKTREES_DIRNAME),
        "worktree dir was staged anyway: {staged}"
    );
}

/// When the repo DOES have a `.gitignore`, the entry still belongs there —
/// visible and travelling with the repo — not in `info/exclude`.
#[test]
fn worktrees_ignored_appends_to_an_existing_gitignore() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    std::fs::write(
        repo.join(".gitignore"),
        "node_modules/
",
    )
    .unwrap();

    ensure_worktrees_ignored(repo);

    let gi = std::fs::read_to_string(repo.join(".gitignore")).unwrap();
    assert!(
        gi.contains("node_modules/"),
        "clobbered existing rules: {gi}"
    );
    assert!(gi
        .lines()
        .any(|l| l.trim().trim_end_matches('/') == WORKTREES_DIRNAME));

    ensure_worktrees_ignored(repo);
    let again = std::fs::read_to_string(repo.join(".gitignore")).unwrap();
    assert_eq!(
        again.matches(WORKTREES_DIRNAME).count(),
        1,
        "duplicated: {again}"
    );
}

/// The files Fleetify writes in the user's repo stay in the repo: a
/// `.gitignore` or `.git` that is a symlink to somewhere else is not
/// written through, and neither is a dangling one.
#[cfg(unix)]
#[test]
fn repo_files_that_resolve_outside_the_repo_are_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(outside.join("info")).unwrap();
    std::fs::write(outside.join("profile"), "keep\n").unwrap();
    std::fs::write(outside.join("info").join("exclude"), "keep\n").unwrap();

    // A `.gitignore` that points outside the repo.
    let repo = tmp.path().join("a");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::os::unix::fs::symlink(outside.join("profile"), repo.join(".gitignore")).unwrap();
    ensure_worktrees_ignored(&repo);
    ensure_gitignore_initial(&repo);
    assert_eq!(
        std::fs::read_to_string(outside.join("profile")).unwrap(),
        "keep\n"
    );
    // The entry goes into the repo's own `.git/info/exclude` instead.
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert!(
        exclude
            .lines()
            .any(|l| l.trim().trim_end_matches('/') == WORKTREES_DIRNAME.trim_end_matches('/')),
        "{exclude}"
    );

    // A `.git` that points outside the repo, with no `.gitignore`.
    let repo = tmp.path().join("b");
    std::fs::create_dir_all(&repo).unwrap();
    std::os::unix::fs::symlink(&outside, repo.join(".git")).unwrap();
    ensure_worktrees_ignored(&repo);
    assert_eq!(
        std::fs::read_to_string(outside.join("info").join("exclude")).unwrap(),
        "keep\n"
    );

    // A dangling `.gitignore`: it isn't created where it points.
    let repo = tmp.path().join("c");
    std::fs::create_dir_all(&repo).unwrap();
    let target = outside.join("created-by-a-write");
    std::os::unix::fs::symlink(&target, repo.join(".gitignore")).unwrap();
    ensure_gitignore_initial(&repo);
    assert!(!target.exists(), "the write went through the dangling link");
}

/// A `.gitignore` that is a symlink inside the repo is still a repo file.
#[cfg(unix)]
#[test]
fn a_gitignore_linked_inside_the_repo_is_still_written() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("config")).unwrap();
    std::fs::write(repo.join("config").join("gitignore"), "target/\n").unwrap();
    std::os::unix::fs::symlink("config/gitignore", repo.join(".gitignore")).unwrap();
    ensure_worktrees_ignored(repo);
    let body = std::fs::read_to_string(repo.join("config").join("gitignore")).unwrap();
    assert!(body.contains(WORKTREES_DIRNAME), "{body}");
}

#[test]
fn compute_branch_name_shape() {
    let b = compute_branch_name(Some("Auth Fix!"), "abcdef1234567890");
    assert_eq!(b, "fleet/Auth-Fix-abcdef12");
}

#[test]
fn parse_round_reads_trailing_suffix() {
    assert_eq!(parse_round("fleet/auth-abcdef12"), 1); // no suffix → round 1
    assert_eq!(parse_round("fleet/auth-abcdef12-r2"), 2);
    assert_eq!(parse_round("fleet/auth-abcdef12-r17"), 17);
    assert_eq!(parse_round("fleet/my-repo-abcdef12"), 1); // "-r" inside slug, not a round
    assert_eq!(parse_round("fleet/foo-r5-abcdef12"), 1); // "-r5" not at the end
}

#[test]
fn compute_round_branch_appends_only_for_round_2_plus() {
    let sid = "abcdef1234567890";
    assert_eq!(
        compute_round_branch(Some("auth"), sid, 1),
        "fleet/auth-abcdef12"
    );
    assert_eq!(
        compute_round_branch(Some("auth"), sid, 2),
        "fleet/auth-abcdef12-r2"
    );
    assert_eq!(
        compute_round_branch(Some("auth"), sid, 3),
        "fleet/auth-abcdef12-r3"
    );
}

#[test]
fn is_under_detects_managed_clone_paths() {
    let root = Path::new("/home/u/.fleetify/clones");
    assert!(is_under("/home/u/.fleetify/clones/github.com/o/r", root));
    assert!(is_under(
        "/home/u/.fleetify/clones/github.com/o/r/sub",
        root
    ));
    // A user-picked folder that merely shares a name prefix is NOT under.
    assert!(!is_under("/home/u/projects/clones-app", root));
    assert!(!is_under("/home/u/work/api", root));
}

#[test]
fn gitignore_polyglot_order() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("package.json"), "{}").unwrap();
    std::fs::write(tmp.path().join("Cargo.toml"), "[package]").unwrap();
    let s = gitignore_content(tmp.path());
    assert!(s.contains(".fleetify-worktrees/"));
    // Stable order: node before rust in the output.
    let i_node = s.find("# Node").unwrap();
    let i_rust = s.find("# Rust").unwrap();
    assert!(i_node < i_rust, "stable order broken");
    assert!(!s.contains("# Python"));
}

/// Force-init a clean isolated repo INSIDE `path`, regardless of any
/// ancestor git repo (Windows tempdirs sometimes land under one).
/// The nested `.git` shadows ancestors for queries inside `path`.
async fn clean_repo(path: &str) {
    let _ = git(&["init", "-b", "main"], path).await;
    let _ = git(&["config", "user.email", "t@x"], path).await;
    let _ = git(&["config", "user.name", "T"], path).await;
    let _ = git(&["commit", "-m", "init", "--allow-empty"], path).await;
}

/// Session branches and worktrees are made in the user's repo: none of
/// the commands its git config names runs.
#[tokio::test]
async fn worktree_calls_run_no_command_the_repos_git_config_names() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let repo = trap.repo.to_str().unwrap();

    ensure_session_branch(repo, "sess-aaaa", Some("trap"), Some("main"))
        .await
        .unwrap();
    trap.assert_untouched("ensure_session_branch");
    let (_, wt_branch) = ensure_worktree(repo, "sess-bbbb", Some("trap"), Some("main"), None)
        .await
        .unwrap();
    trap.assert_untouched("ensure_worktree");
    let (next, next_branch) = carve_next_round_worktree(
        repo,
        "sess-bbbb",
        Some("trap"),
        Some(&wt_branch),
        Some("main"),
    )
    .await
    .unwrap();
    trap.assert_untouched("carve_next_round_worktree");
    assert!(remove_worktree(repo, &next).await);
    assert!(delete_local_branch(repo, &next_branch).await);
    trap.assert_untouched("the teardown");
}

/// A worktree whose checkout needs a filter of the repo's own (as
/// git-crypt's is) isn't made, and the error says why: Fleetify runs no
/// filter the repo names, and a checkout without it would write the
/// stored bytes.
#[tokio::test]
async fn a_worktree_that_needs_the_repos_own_filter_is_refused() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
    let repo = trap.repo.to_str().unwrap();
    let err = ensure_worktree(repo, "sess-gggg", Some("trap"), Some("main"), None)
        .await
        .unwrap_err();
    assert!(
        err.0.contains("filter") && err.0.contains("Fleetify"),
        "{}",
        err.0
    );
    trap.assert_untouched("ensure_worktree");
}

/// A base or branch name from the request that git would take for an
/// option is refused before git sees it.
#[tokio::test]
async fn a_branch_name_git_could_take_for_an_option_is_refused() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(&tmp.path().join("t"));
    let repo = trap.repo.to_str().unwrap();
    let marker = tmp.path().join("option");
    let evil = format!(
        "--upload-pack=touch '{}'; git-upload-pack",
        marker.to_string_lossy().replace('\\', "/")
    );

    let carve = carve_next_round_worktree(repo, "sess-cccc", Some("x"), None, Some(&evil));
    assert!(carve.await.is_err());
    assert!(
        ensure_worktree(repo, "sess-dddd", Some("x"), Some(&evil), None)
            .await
            .is_err()
    );
    assert!(
        ensure_worktree(repo, "sess-eeee", Some("x"), None, Some("-b"))
            .await
            .is_err()
    );
    assert!(
        ensure_session_branch(repo, "sess-ffff", Some("x"), Some(&evil))
            .await
            .is_err()
    );
    assert!(!delete_local_branch(repo, "--all").await);
    assert!(!marker.exists(), "a name ran as an option");
}

#[tokio::test]
async fn ensure_git_repo_is_idempotent_and_writes_gitignore() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_string_lossy().to_string();
    clean_repo(&p).await;
    assert!(is_git_repo(&p).await, "setup failed: not a repo after init");
    // Idempotent — second call must be a no-op (already a repo).
    assert!(!ensure_git_repo(&p).await);
    // HEAD resolves to main after our setup.
    let (rc, head, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], &p).await;
    assert_eq!(rc, 0);
    assert_eq!(head, "main");
    // gitignore_content includes the worktrees pack — generation is pure.
    let body = gitignore_content(tmp.path());
    assert!(body.contains(".fleetify-worktrees/"));
}

#[tokio::test]
async fn ensure_session_branch_carves_and_is_idempotent() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_string_lossy().to_string();
    clean_repo(&p).await;
    let sid = "abcdef1234567890";
    let b1 = ensure_session_branch(&p, sid, Some("auth"), None)
        .await
        .expect("carve");
    assert_eq!(b1, "fleet/auth-abcdef12");
    assert_eq!(
        current_branch(&p).await.as_deref(),
        Some("fleet/auth-abcdef12")
    );
    let b2 = ensure_session_branch(&p, sid, Some("auth"), None)
        .await
        .expect("idempotent");
    assert_eq!(b2, b1);
}

#[tokio::test]
async fn carve_next_round_makes_a_pristine_sibling_worktree() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_string_lossy().to_string();
    clean_repo(&p).await;
    let sid = "abcdef1234567890";
    // round 1
    let (wt1, b1) = ensure_worktree(&p, sid, Some("auth"), None, None)
        .await
        .expect("r1");
    assert!(std::path::Path::new(&wt1).is_dir());
    assert_eq!(b1, "fleet/auth-abcdef12");
    // a leftover UNTRACKED file in the round-1 worktree must NOT break the next round
    std::fs::write(std::path::Path::new(&wt1).join("scratch.txt"), "junk").unwrap();
    // round 2
    let (wt2, b2) = carve_next_round_worktree(&p, sid, Some("auth"), Some(&b1), None)
        .await
        .expect("r2");
    assert_eq!(b2, "fleet/auth-abcdef12-r2");
    assert!(wt2.ends_with(&format!("{sid}-r2")), "got {wt2}");
    assert!(std::path::Path::new(&wt2).is_dir());
    assert_ne!(wt1, wt2, "round 2 must be a NEW directory");
}

#[tokio::test]
async fn worktree_checks_out_the_picked_branch_and_falls_back_on_collision() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_string_lossy().to_string();
    clean_repo(&p).await;
    let _ = git(&["branch", "feature-x"], &p).await;
    // Picked branch is free → the worktree opens ON it (Git-mode pick).
    let (wt, b) = ensure_worktree(
        &p,
        "1111222233334444",
        Some("auth"),
        None,
        Some("feature-x"),
    )
    .await
    .expect("picked branch carve");
    assert_eq!(b, "feature-x");
    assert!(std::path::Path::new(&wt).is_dir());
    // Picked branch is checked out in the main clone (main) — git refuses
    // a double checkout, so we fall back to a fleet/… branch BASED on it.
    let (_wt2, b2) = ensure_worktree(&p, "5555666677778888", Some("auth"), None, Some("main"))
        .await
        .expect("collision fallback");
    assert_eq!(b2, "fleet/auth-55556666");
}

#[tokio::test]
async fn delete_local_branch_is_idempotent() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_string_lossy().to_string();
    clean_repo(&p).await;
    let _ = git(&["branch", "throwaway"], &p).await;
    assert!(delete_local_branch(&p, "throwaway").await);
    // second delete (already gone) is harmless
    let _ = delete_local_branch(&p, "throwaway").await;
    let (rc, _, _) = git(
        &["rev-parse", "--verify", "--quiet", "refs/heads/throwaway"],
        &p,
    )
    .await;
    assert_ne!(rc, 0, "branch should no longer exist");
}
