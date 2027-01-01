use super::*;

/// The backend's database is one per process
/// (`cli_sessions::attach_pool`), and `ensure_repo` and `snapshot` ask it
/// whose folder they are given. A test that attaches one holds this lock
/// until it has detached it again ([`DetachPool`]), and every test that
/// calls `ensure_repo` or `snapshot` takes the lock too. Otherwise such a
/// test can ask a database another test left behind: an in-memory one is
/// gone with that test's runtime, the query fails, and the call refuses,
/// as it does whenever it can't tell.
static BACKEND_POOL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Detaches the backend's database when dropped, so a test that attached
/// one leaves none behind, also when one of its assertions fails.
struct DetachPool;

impl Drop for DetachPool {
    fn drop(&mut self) {
        fleetify_backend::services::cli_sessions::detach_pool();
    }
}

/// The backend's database, with a session surfaced from a terminal in
/// `folder`, attached for `ensure_repo` and `snapshot` to ask. Hold
/// [`BACKEND_POOL_LOCK`] from before, and keep both halves of what this
/// returns, under names (`_` would drop it at once): the first is the
/// database's pool, and an in-memory database is gone with it; the
/// second detaches it when dropped.
async fn backend_with_a_terminal_session_in(folder: &str) -> (impl Sized, DetachPool) {
    let pool = fleetify_backend::db::init_pool("sqlite::memory:")
        .await
        .unwrap();
    let surfaced: fleetify_backend::models::session::SessionCreate =
        serde_json::from_value(json!({
            "title": "Say OK",
            "project_path": folder,
            "origin": "cli",
            "use_worktree": false,
        }))
        .unwrap();
    fleetify_backend::session_manager::session_manager()
        .create_session(
            &pool,
            &fleetify_backend::config::AppConfig::load(None).unwrap(),
            &surfaced,
            None,
        )
        .await
        .unwrap();
    fleetify_backend::services::cli_sessions::attach_pool(&pool);
    (pool, DetachPool)
}

// ── Network calls in a clone carry the token in the environment only ──

const TOKEN: &str = "ghu_shellTestToken0123456789";

#[tokio::test]
async fn a_network_call_carries_the_token_in_its_environment_only() {
    let dir = tempfile::tempdir().unwrap();
    let auth = CloneAuth::for_tests(TOKEN, "https://github.com/acme/app.git");
    for profile in [GitProfile::Fleetify, GitProfile::UserAction] {
        let cmd = command_for(
            profile,
            "git",
            &["fetch", "origin"],
            dir.path(),
            Some(&auth),
        )
        .await
        .expect("the command");
        let std = cmd.as_std();
        assert!(
            std.get_args().all(|a| !a.to_string_lossy().contains(TOKEN)),
            "{profile:?}: {:?}",
            std.get_args().collect::<Vec<_>>()
        );
        let envs: Vec<(String, String)> = std
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        for pair in auth.env() {
            assert!(
                envs.contains(&pair),
                "{profile:?}: {pair:?} missing from {envs:?}"
            );
        }
    }
    // Without one, nothing of it.
    let plain = command_for(
        GitProfile::Fleetify,
        "git",
        &["fetch", "origin"],
        dir.path(),
        None,
    )
    .await
    .expect("the command");
    assert!(plain
        .as_std()
        .get_envs()
        .all(|(_, v)| !v.is_some_and(|v| v.to_string_lossy().contains("Authorization"))));
}

#[tokio::test]
async fn a_network_call_s_output_loses_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let (rc, _, err) = run("git", &["init", "-q"], dir.path(), Duration::from_secs(15)).await;
    assert_eq!(rc, 0, "{err}");
    // A local path that names the token: git quotes it back in its error.
    let missing = dir.path().join(TOKEN);
    let auth = CloneAuth::for_tests(TOKEN, "https://github.com/acme/app.git");
    let (rc, out, err) = run_with_auth(
        GitProfile::Fleetify,
        "git",
        &["fetch", "--end-of-options", &missing.to_string_lossy()],
        dir.path(),
        Duration::from_secs(15),
        Some(&auth),
    )
    .await;
    assert_ne!(rc, 0);
    assert!(!err.contains(TOKEN) && !out.contains(TOKEN), "{err}");
    assert!(err.contains("***"), "{err}");
}

/// Stand an answer in for `clone::clone_auth` in the network calls this
/// thread makes until it is dropped.
struct TestAuth;

impl TestAuth {
    /// `TOKEN`, for `url`.
    fn token_for(url: &str) -> Self {
        TEST_AUTH.with(|t| *t.borrow_mut() = Some(Ok((TOKEN.to_string(), url.to_string()))));
        TestAuth
    }

    /// The token stays home, for `why`.
    fn withheld(why: clone::Withheld) -> Self {
        TEST_AUTH.with(|t| *t.borrow_mut() = Some(Err(why)));
        TestAuth
    }
}

impl Drop for TestAuth {
    fn drop(&mut self) {
        TEST_AUTH.with(|t| *t.borrow_mut() = None);
    }
}

/// The trap repo's origin served over HTTP to requests that carry
/// `TOKEN` (`git_http_test`), with the repo's `origin` pointed at it.
async fn serve_origin(
    trap: &fleetify_core::git::trap::TrapRepo,
) -> (
    fleetify_backend::services::git_http_test::GitHttpServer,
    String,
) {
    let root = trap.origin.parent().unwrap();
    let server = fleetify_backend::services::git_http_test::GitHttpServer::start(root, TOKEN).await;
    let url = server.url("origin.git");
    let out = fleetify_core::git::trap::isolated(&trap.repo)
        .args(["remote", "set-url", "origin", &url])
        .output()
        .unwrap();
    assert!(out.status.success());
    (server, url)
}

/// Replace `hook` in the trap repo with one that keeps its environment
/// in `markers/env-<hook>` (and still leaves its marker).
#[cfg(unix)]
fn hook_keeping_env(trap: &fleetify_core::git::trap::TrapRepo, hook: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let env = trap.marker(&format!("env-{hook}"));
    let path = trap.repo.join(".git").join("hooks").join(hook);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nenv > '{}'\ntouch '{}'\n",
            env.display(),
            trap.marker(&format!("hook-{hook}")).display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    env
}

/// The header the token travels in.
#[cfg_attr(not(unix), allow(dead_code))]
fn token_header() -> String {
    CloneAuth::for_tests(TOKEN, "https://github.com/acme/app.git")
        .env()
        .into_iter()
        .map(|(_, v)| v)
        .find(|v| v.starts_with("Authorization: Basic "))
        .expect("the header")
}

/// A push the user starts in a clone runs as theirs, with the repo's
/// hooks, and carries the token. A hook sees it in its environment, as
/// pre-push saw it in the URL before.
#[cfg(unix)]
#[tokio::test]
async fn a_user_push_in_a_clone_carries_the_token_and_runs_the_repos_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let up = fleetify_core::git::trap::isolated(&trap.repo)
        .args(["branch", "--set-upstream-to=origin/main"])
        .output()
        .unwrap();
    assert!(up.status.success());
    assert_eq!(commit(&trap.repo, "wip: one").await["ok"], true);
    trap.clear();
    let env = hook_keeping_env(&trap, "pre-push");

    let origin = trap.origin.to_string_lossy().into_owned();
    let _token = TestAuth::token_for(&origin);
    let r = push(&trap.repo).await;
    assert_eq!(r["ok"], true, "{r}");
    let seen = std::fs::read_to_string(&env).expect("pre-push ran");
    assert!(seen.contains(&token_header()), "pre-push saw no token");
}

/// Pull is a fetch with the token and then a local fast-forward without
/// it: the merge, which checks files out and runs the repo's hooks, has
/// no token in its environment.
#[cfg(unix)]
#[tokio::test]
async fn a_user_pull_in_a_clone_merges_with_no_token_in_its_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let git = |args: &[&str]| {
        let out = fleetify_core::git::trap::isolated(&trap.repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    // origin is a commit ahead of the repo.
    git(&["commit", "-q", "--allow-empty", "-m", "upstream"]);
    git(&["push", "-q", "origin", "main"]);
    git(&["reset", "-q", "--hard", "HEAD~1"]);
    trap.clear();
    let merged = hook_keeping_env(&trap, "post-merge");

    let origin = trap.origin.to_string_lossy().into_owned();
    let _token = TestAuth::token_for(&origin);
    let r = pull_latest(&trap.repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    let seen = std::fs::read_to_string(&merged).expect("post-merge ran");
    assert!(
        !seen.contains("Authorization: Basic"),
        "the merge had the token"
    );
}

/// Sync is the user's, as Pull is: its fetch sends the token (the server
/// answers 401 without it), and the fast-forward after it runs the
/// repo's hooks, as in a terminal, with no token in its environment.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_sync_in_a_clone_fetches_with_the_token_and_merges_without_it() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let git = |args: &[&str]| {
        let out = fleetify_core::git::trap::isolated(&trap.repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    // origin is a commit ahead of the repo.
    git(&["commit", "-q", "--allow-empty", "-m", "upstream"]);
    git(&["push", "-q", "origin", "main"]);
    git(&["reset", "-q", "--hard", "HEAD~1"]);
    let (server, url) = serve_origin(&trap).await;
    trap.clear();
    let merged = hook_keeping_env(&trap, "post-merge");

    let _token = TestAuth::token_for(&url);
    let r = sync_main(&trap.repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    assert!(server.served() > 0);
    assert_eq!(server.refused(), 0, "every request had the header");
    let seen = std::fs::read_to_string(&merged).expect("post-merge ran");
    assert!(
        !seen.contains("Authorization: Basic"),
        "the merge had the token"
    );
}

/// The refresh on focus is Fleetify's own: in a clone, it sends the
/// token (the server answers 401 without it) and runs none of the
/// commands the repo's config names, hooks included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_base_in_a_clone_carries_the_token_and_runs_no_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let (server, url) = serve_origin(&trap).await;
    trap.clear();
    let _token = TestAuth::token_for(&url);
    let r = fetch_base(&trap.repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    assert!(server.served() > 0);
    assert_eq!(server.refused(), 0, "every request had the header");
    trap.assert_untouched("fetch_base");
}

/// When the clone's checks keep the token home, a failed sign-in says
/// why, naming the key, not its value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_sign_in_says_why_the_token_stayed_home() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let (server, _url) = serve_origin(&trap).await;
    let _withheld = TestAuth::withheld(clone::Withheld::RepoConfig("http.proxy".into()));
    let r = fetch_base(&trap.repo, "main").await;
    assert_eq!(r["ok"], false, "{r}");
    let error = r["error"].as_str().unwrap_or("");
    assert!(
        error.contains("the repository's own git config sets http.proxy"),
        "{error}"
    );
    assert!(server.refused() > 0);
}

/// A local `origin` and a clone of it, outside the clones root, for the
/// pull tests.
async fn origin_and_clone(root: &Path) -> (PathBuf, PathBuf) {
    let (origin, local) = (root.join("origin"), root.join("local"));
    std::fs::create_dir(&origin).unwrap();
    commit_in(&origin, &["init", "-b", "main"]).await;
    commit_in(&origin, &["commit", "--allow-empty", "-m", "one"]).await;
    let (rc, _, err) = run(
        "git",
        &[
            "clone",
            "--",
            &origin.to_string_lossy(),
            &local.to_string_lossy(),
        ],
        root,
        Duration::from_secs(15),
    )
    .await;
    assert_eq!(rc, 0, "{err}");
    (origin, local)
}

/// git in `dir` with a committer identity, asserting it succeeds.
async fn commit_in(dir: &Path, args: &[&str]) {
    let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
    full.extend_from_slice(args);
    let (rc, _, err) = run("git", &full, dir, Duration::from_secs(15)).await;
    assert_eq!(rc, 0, "git {args:?}: {err}");
}

async fn head_of(dir: &Path, rev: &str) -> String {
    let (_, out, _) = run("git", &["rev-parse", rev], dir, Duration::from_secs(5)).await;
    out.trim().to_string()
}

/// Pull, now a fetch plus a local fast-forward, still fast-forwards, and
/// still refuses what isn't one.
#[tokio::test]
async fn pull_latest_fast_forwards_and_refuses_a_diverged_base() {
    let root = tempfile::tempdir().unwrap();
    let (origin, local) = origin_and_clone(root.path()).await;
    commit_in(&origin, &["commit", "--allow-empty", "-m", "two"]).await;
    let answer = pull_latest(&local, "main").await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        head_of(&local, "HEAD").await,
        head_of(&origin, "main").await
    );

    commit_in(&origin, &["commit", "--allow-empty", "-m", "three"]).await;
    commit_in(&local, &["commit", "--allow-empty", "-m", "mine"]).await;
    let before = head_of(&local, "HEAD").await;
    let answer = pull_latest(&local, "main").await;
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(head_of(&local, "HEAD").await, before);
}

/// Regression: the PR flow decided "not a repo yet" by looking for
/// `<folder>/.git`, so a subfolder of a repo got `git init`ed, committed
/// and pushed to a brand-new GitHub repo named after the subfolder.
#[tokio::test]
async fn a_subfolder_of_a_repo_is_never_treated_as_a_repo_to_create() {
    let repo = tempfile::tempdir().unwrap();
    let (rc, _, err) = run("git", &["init"], repo.path(), Duration::from_secs(15)).await;
    assert_eq!(rc, 0, "{err}");
    let sub = repo.path().join("src-tauri");
    std::fs::create_dir(&sub).unwrap();

    let top = enclosing_repo(&sub)
        .await
        .expect("the subfolder is inside the repo");
    assert_eq!(
        std::fs::canonicalize(top).unwrap(),
        std::fs::canonicalize(repo.path()).unwrap()
    );
    assert!(
        enclosing_repo(repo.path()).await.is_none(),
        "the root is the repo itself"
    );

    let refused = ensure_repo_for_link(&sub, "t", None, None, None, false, GitProfile::UserAction)
        .await
        .expect("the link path refuses");
    assert_eq!(refused["code"], "INSIDE_REPO", "{refused}");
    assert!(!sub.join(".git").exists(), "no nested repo was created");
}

/// Sync brings the base up to date with origin and puts the user back
/// on the branch they were on.
#[tokio::test]
async fn sync_main_fast_forwards_the_base_and_returns_to_the_branch() {
    async fn git_in(dir: &Path, args: &[&str]) {
        let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
        full.extend_from_slice(args);
        let (rc, _, err) = run("git", &full, dir, Duration::from_secs(15)).await;
        assert_eq!(rc, 0, "git {args:?}: {err}");
    }
    let root = tempfile::tempdir().unwrap();
    let (origin, local) = (root.path().join("origin"), root.path().join("local"));
    std::fs::create_dir(&origin).unwrap();
    git_in(&origin, &["init", "-b", "main"]).await;
    git_in(&origin, &["commit", "--allow-empty", "-m", "one"]).await;
    let (rc, _, err) = run(
        "git",
        &[
            "clone",
            "--",
            &origin.to_string_lossy(),
            &local.to_string_lossy(),
        ],
        root.path(),
        Duration::from_secs(15),
    )
    .await;
    assert_eq!(rc, 0, "{err}");
    git_in(&local, &["switch", "-c", "feature"]).await;
    git_in(&origin, &["commit", "--allow-empty", "-m", "two"]).await;

    let answer = sync_main(&local, "main").await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(current_branch_str(&local).await.as_deref(), Some("feature"));
    let (_, local_main, _) = run(
        "git",
        &["rev-parse", "main"],
        &local,
        Duration::from_secs(5),
    )
    .await;
    let (_, origin_main, _) = run(
        "git",
        &["rev-parse", "main"],
        &origin,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(local_main.trim(), origin_main.trim());
}

#[tokio::test]
async fn a_folder_outside_any_repo_is_not_inside_one() {
    let plain = tempfile::tempdir().unwrap();
    assert!(enclosing_repo(plain.path()).await.is_none());
}

#[test]
fn a_pr_page_a_remote_crafted_is_refused_not_opened() {
    // A remote URL can carry a `"` into the host; on Windows the old
    // opener handed it to `cmd`. Refused before anything is launched.
    let crafted = r#"https://x"&calc.exe&"y.com/owner/repo/pull/1"#.to_string();
    let answer = open_pr_page(crafted);
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .is_some_and(|error| error.contains("can't be opened")),
        "{answer}"
    );
}

#[test]
fn parse_actions_run_job_extracts_ids() {
    assert_eq!(
        parse_actions_run_job("https://github.com/o/r/actions/runs/123/job/456"),
        (Some(123), Some(456))
    );
    // trailing query is stripped
    assert_eq!(
        parse_actions_run_job(
            "https://github.com/o/r/actions/runs/12/job/34?check_suite_focus=true"
        ),
        (Some(12), Some(34))
    );
    // run page without a job segment → run only
    assert_eq!(
        parse_actions_run_job("https://github.com/o/r/actions/runs/99"),
        (Some(99), None)
    );
    // non-Actions target (legacy status / third-party CI) → nothing
    assert_eq!(
        parse_actions_run_job("https://circleci.com/gh/o/r/42"),
        (None, None)
    );
    assert_eq!(parse_actions_run_job("garbage"), (None, None));
}

#[test]
fn trailer_added_when_enabled() {
    assert_eq!(
        with_fleetify_trailer("feat: x", true),
        "feat: x\n\nCo-Authored-By: Fleetify <noreply@fleetify.dev>"
    );
}

#[test]
fn trailer_skipped_when_disabled() {
    assert_eq!(with_fleetify_trailer("feat: x\n", false), "feat: x");
}

#[test]
fn trailer_not_duplicated_when_any_fleetify_coauthor_is_present() {
    let m = "feat: x\n\nCo-authored-by: Fleetify <noreply@fleetify.dev>";
    assert_eq!(with_fleetify_trailer(m, true), m);
}

#[test]
fn trailer_dedupe_ignores_case_and_address() {
    // Any existing Fleetify co-author line counts, whatever its casing or
    // address, so a commit never ends up crediting Fleetify twice.
    let lower = "feat: x\n\nco-authored-by: fleetify <noreply@fleetify.dev>";
    assert_eq!(with_fleetify_trailer(lower, true), lower);
    let other = "feat: x\n\nCo-Authored-By: Fleetify <older identity>";
    assert_eq!(with_fleetify_trailer(other, true), other);
}

#[test]
fn footer_skipped_when_disabled() {
    assert_eq!(with_fleetify_footer("body", false), "body");
}

#[test]
fn footer_added_when_enabled() {
    assert_eq!(
        with_fleetify_footer("body\n", true),
        "body\n\n---\nCreated with [Fleetify](https://fleetify.dev)"
    );
}

#[test]
fn dedupe_ids_keeps_first_order() {
    assert_eq!(dedupe_ids(&[3, 1, 3, 2, 1]), vec![3, 1, 2]);
    assert_eq!(dedupe_ids(&[]), Vec::<u64>::new());
}

#[test]
fn gh_rerun_err_classifies() {
    assert_eq!(
        gh_rerun_err("HTTP 403: Resource not accessible by integration")["code"],
        "ACTIONS_FORBIDDEN"
    );
    assert_eq!(
        gh_rerun_err("gh: Not Found (HTTP 404)")["code"],
        "NOT_FOUND"
    );
    assert_eq!(gh_rerun_err("some other failure")["code"], "GH");
}

#[test]
fn normalize_check_runs_marks_actions_checks_rerunnable() {
    let items = vec![
        json!({"name":"build","status":"completed","conclusion":"failure",
                   "detailsUrl":"https://github.com/o/r/actions/runs/100/job/200"}),
        json!({"__typename":"StatusContext","context":"ci/circle","state":"FAILURE",
                   "targetUrl":"https://circleci.com/x"}),
    ];
    let c = normalize_check_runs(&items);
    let runs = c["runs"].as_array().unwrap();
    assert_eq!(runs[0]["runId"], 100);
    assert_eq!(runs[0]["jobId"], 200);
    assert_eq!(runs[0]["rerunnable"], true);
    // legacy StatusContext is never rerunnable
    assert_eq!(runs[1]["rerunnable"], false);
    assert_eq!(runs[1]["jobId"], serde_json::Value::Null);
}

/// The git card's reads, and the base and branch actions, run git in
/// whatever folder a session shows: none of the commands that folder's
/// git config names runs, and each still does its job.
#[tokio::test]
async fn the_git_card_runs_no_command_the_folders_git_config_names() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
    let repo = trap.repo.as_path();

    let ctx = get_context(repo).await;
    assert_eq!(ctx["branch"], "main", "{ctx}");
    assert_eq!(ctx["baseBranch"], "main", "{ctx}");
    trap.assert_untouched("get_context");
    let wd = working_diff(repo).await;
    // a.txt, b.md, c.inc and e.secret, one line each.
    assert_eq!(wd["plus"], 4, "{wd}");
    trap.assert_untouched("working_diff");
    let branches = list_branches(repo).await;
    assert_eq!(branches["current"], "main", "{branches}");
    trap.assert_untouched("list_branches");
    preflight_check(repo).await;
    trap.assert_untouched("preflight_check");
    let summary = diff_summary(repo, "main").await;
    assert_eq!(summary["baseRef"], "origin/main", "{summary}");
    trap.assert_untouched("diff_summary");

    // The actions write, and a write stops at a filter of the repo's own
    // (a_write_that_needs_a_filter_of_the_repos_own_fails, in core): they
    // run in a repo with every other trap.
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("w"));
    let repo = trap.repo.as_path();
    // Fleetify's own actions; Pull, Sync and a checkout the user picks are
    // the user's (a_pull_the_user_starts_runs_the_repos_hooks_…). Each is
    // checked as soon as it has run.
    let result = fetch_base(repo, "main").await;
    assert_eq!(result["ok"], true, "fetch_base: {result}");
    trap.assert_untouched("fetch_base");
    let result = carve_next_round(repo, "next", "main").await;
    assert_eq!(result["ok"], true, "carve_next_round: {result}");
    trap.assert_untouched("carve_next_round");
    let result = set_base_branch(repo, "base2").await;
    assert_eq!(result["ok"], true, "set_base_branch: {result}");
    trap.assert_untouched("set_base_branch");
    delete_remote_branch_gh(repo, "gone").await;
    trap.assert_untouched("delete_remote_branch_gh");
}

/// A base or branch name that git would take for an option is refused
/// before git sees it, and so is a base the repo's own config names.
#[tokio::test]
async fn a_branch_name_git_could_take_for_an_option_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(&tmp.path().join("t"));
    let repo = trap.repo.as_path();
    let marker = tmp.path().join("option");
    let evil = format!(
        "--upload-pack=touch '{}'; git-upload-pack",
        marker.to_string_lossy().replace('\\', "/")
    );
    for (what, result) in [
        ("pull_latest", pull_latest(repo, &evil).await),
        ("fetch_base", fetch_base(repo, &evil).await),
        ("sync_main", sync_main(repo, &evil).await),
        ("diff_summary", diff_summary(repo, &evil).await),
        ("checkout", checkout(repo, "--orphan=x", false).await),
        (
            "carve_next_round base",
            carve_next_round(repo, "next", &evil).await,
        ),
        (
            "carve_next_round branch",
            carve_next_round(repo, "-f", "main").await,
        ),
        ("set_base_branch", set_base_branch(repo, &evil).await),
        (
            "delete_remote_branch_gh",
            delete_remote_branch_gh(repo, &evil).await,
        ),
    ] {
        assert_eq!(result["ok"], false, "{what}: {result}");
        assert!(!marker.exists(), "{what} ran a name as an option");
    }

    // A ref git's plumbing makes, and a config that names it.
    let (rc, _, _) = git(&["update-ref", "refs/heads/--output=x", "HEAD"], repo).await;
    assert_eq!(rc, 0);
    let (rc, _, _) = git(&["config", "fleetify.baseBranch", "--output=x"], repo).await;
    assert_eq!(rc, 0);
    assert_eq!(detect_default_branch(repo).await.as_deref(), Some("main"));
}

#[test]
fn gh_gets_the_git_settings_only_where_it_runs_git() {
    assert!(!gh_runs_git(&["--version"]));
    assert!(!gh_runs_git(&["auth", "status"]));
    assert!(!gh_runs_git(&["api", "user/repos"]));
    assert!(gh_runs_git(&["pr", "create"]));
    assert!(gh_runs_git(&["repo", "create", "x", "--source", "."]));
}

/// Create PR's commits run the repo's hooks only when the user started
/// it (the button, the PR dialog); the PR the strip opens on its own runs
/// as Fleetify's and runs none.
#[cfg(unix)]
#[tokio::test]
async fn create_prs_commits_run_the_repos_hooks_only_when_the_user_started_it() {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(pr_profile(false), GitProfile::Fleetify);
    assert_eq!(pr_profile(true), GitProfile::UserAction);
    for (user_initiated, hooks_run) in [(false, false), (true, true)] {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = fleetify_core::git::trap::isolated(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
        let marker = tmp.path().join("pre-commit-ran");
        let hook = repo.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

        let profile = pr_profile(user_initiated);
        let res = ensure_repo_for_link(&repo, "t", None, None, None, false, profile).await;
        assert!(res.is_none(), "{res:?}");
        assert_eq!(
            marker.exists(),
            hooks_run,
            "user_initiated: {user_initiated}"
        );
    }
}

/// A repo on branch `feature` whose own config sets an "encrypting"
/// filter (rot13 on `*.secret`), and origin's `main` one commit ahead,
/// changing `changed`.
fn repo_with_its_own_filter_behind_origin(tmp: &Path, changed: &str) -> PathBuf {
    let ok = |dir: &Path, args: &[&str]| {
        let out = fleetify_core::git::trap::isolated(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let own_filter = |dir: &Path| {
        ok(dir, &["config", "user.name", "t"]);
        ok(dir, &["config", "user.email", "t@example.com"]);
        ok(dir, &["config", "filter.crypt.clean", "tr a-z n-za-m"]);
        ok(dir, &["config", "filter.crypt.smudge", "tr a-z n-za-m"]);
        ok(dir, &["config", "filter.crypt.required", "true"]);
    };
    let repo = tmp.join("repo");
    std::fs::create_dir(&repo).unwrap();
    ok(&repo, &["init", "-q", "-b", "main"]);
    own_filter(&repo);
    std::fs::write(repo.join(".gitattributes"), "*.secret filter=crypt\n").unwrap();
    std::fs::write(repo.join("e.secret"), "one\n").unwrap();
    std::fs::write(repo.join("n.txt"), "one\n").unwrap();
    ok(&repo, &["add", "-A"]);
    ok(&repo, &["commit", "-q", "-m", "init"]);
    let origin = tmp.join("origin.git");
    ok(
        tmp,
        &[
            "clone",
            "-q",
            "--bare",
            &repo.to_string_lossy(),
            &origin.to_string_lossy(),
        ],
    );
    ok(
        &repo,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    ok(&repo, &["fetch", "-q", "origin"]);
    ok(&repo, &["checkout", "-q", "-b", "feature"]);
    let other = tmp.join("other");
    // The filter is set before the checkout: set after it, a file git
    // finds racily clean is filtered anew and changes as well.
    ok(
        tmp,
        &[
            "clone",
            "-q",
            "--no-checkout",
            "-b",
            "main",
            &origin.to_string_lossy(),
            &other.to_string_lossy(),
        ],
    );
    own_filter(&other);
    ok(&other, &["checkout", "-q", "main"]);
    std::fs::write(other.join(changed), "two\n").unwrap();
    ok(&other, &["commit", "-q", "-am", "two"]);
    ok(&other, &["push", "-q", "origin", "HEAD:main"]);
    repo
}

fn porcelain(repo: &Path) -> String {
    let out = fleetify_core::git::trap::isolated(repo)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn rev(repo: &Path, rev: &str) -> String {
    let out = fleetify_core::git::trap::isolated(repo)
        .args(["rev-parse", "--verify", "--quiet", rev])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Sync is the user's: its fast-forward runs the repo's own filter, so it
/// finishes, rather than stop halfway with files changed that the
/// restoring checkout would carry onto the feature branch.
#[tokio::test]
async fn sync_runs_the_repos_own_filter_and_finishes() {
    // Without the line endings that git changes on Windows: the check below
    // doesn't know that setting.
    fleetify_core::git::trap::isolate_process();
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo_with_its_own_filter_behind_origin(tmp.path(), "e.secret");
    let r = sync_main(&repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(porcelain(&repo), "", "files left changed");
    assert_eq!(rev(&repo, "main"), rev(&repo, "origin/main"));
    assert_eq!(current_branch_str(&repo).await.as_deref(), Some("feature"));
}

/// Carving the next round runs on its own, so it can't run the repo's own
/// filter: when its checkout would rewrite a file the filter applies to,
/// it refuses before starting and leaves the folder as it was. One that
/// only rewrites other files goes ahead.
#[tokio::test]
async fn carving_refuses_before_a_checkout_that_needs_the_repos_own_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo_with_its_own_filter_behind_origin(tmp.path(), "e.secret");
    let r = carve_next_round(&repo, "next", "main").await;
    assert_eq!(r["ok"], false, "{r}");
    let error = r["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("crypt") && error.contains("next round"),
        "{error}"
    );
    assert_eq!(porcelain(&repo), "", "the folder changed");
    assert_eq!(rev(&repo, "refs/heads/next"), "", "the branch was made");
    assert_eq!(current_branch_str(&repo).await.as_deref(), Some("feature"));

    // A checkout that rewrites no file the filter applies to isn't held
    // back. (Git itself may still stop it at once, before writing, on a
    // file it finds racily clean, as freshly written test files are.)
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo_with_its_own_filter_behind_origin(tmp.path(), "n.txt");
    let (rc, _, _) = git(&["fetch", "-q", "origin"], &repo).await;
    assert_eq!(rc, 0);
    assert_eq!(own_filter_in_the_way(&repo, "origin/main").await, None);
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo_with_its_own_filter_behind_origin(tmp.path(), "e.secret");
    let (rc, _, _) = git(&["fetch", "-q", "origin"], &repo).await;
    assert_eq!(rc, 0);
    assert_eq!(
        own_filter_in_the_way(&repo, "origin/main").await.as_deref(),
        Some("crypt")
    );
}

/// Pull and Sync, which the user clicks, are the user's: they run the
/// repo's hooks and its ssh command, as `git pull` in a terminal does.
/// The refresh-on-focus `fetch_base` is Fleetify's own and runs neither.
#[tokio::test]
async fn a_pull_the_user_starts_runs_the_repos_hooks_and_ssh_command_and_fetch_base_doesnt() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("t"));
    let repo = trap.repo.as_path();
    let isolated = fleetify_core::git::trap::isolated;
    let run_ok = |dir: &Path, args: &[&str]| {
        let out = isolated(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    // A commit on origin's main for the pull to bring in.
    let other = tmp.path().join("other");
    run_ok(
        tmp.path(),
        &[
            "clone",
            "-q",
            "-b",
            "main",
            &trap.origin.to_string_lossy(),
            &other.to_string_lossy(),
        ],
    );
    std::fs::write(other.join("n.txt"), "new\n").unwrap();
    run_ok(&other, &["add", "n.txt"]);
    run_ok(
        &other,
        &[
            "-c",
            "user.name=o",
            "-c",
            "user.email=o@example.com",
            "commit",
            "-q",
            "-m",
            "n",
        ],
    );
    run_ok(&other, &["push", "-q", "origin", "HEAD:main"]);
    trap.clear();

    let r = fetch_base(repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    trap.assert_untouched("fetch_base");
    let r = pull_latest(repo, "main").await;
    assert_eq!(r["ok"], true, "{r}");
    let markers = trap.markers();
    for expected in ["hook-post-merge", "hook-reference-transaction"] {
        assert!(
            markers.iter().any(|m| m == expected),
            "pull_latest: no {expected}: {markers:?}"
        );
    }

    // Over ssh, the repo's own ssh command serves the user's pull and
    // Sync, and not the refresh.
    run_ok(
        repo,
        &["remote", "set-url", "origin", "ssh://127.0.0.1:1/trap"],
    );
    trap.clear();
    fetch_base(repo, "main").await;
    trap.assert_untouched("fetch_base over ssh");
    for what in ["pull_latest", "sync_main"] {
        let result = match what {
            "pull_latest" => pull_latest(repo, "main").await,
            _ => sync_main(repo, "main").await,
        };
        assert_eq!(result["ok"], false, "{what}: no ssh server, {result}");
        let markers = trap.markers();
        assert!(
            markers.iter().any(|m| m == "ssh-command"),
            "{what}: {markers:?}"
        );
        trap.clear();
    }
}

/// Commit & push and the push recovery actions are the user's: their
/// push runs the repo's pre-push hook (git-lfs uploads its objects
/// there) and the hooks of the repository it pushes to, as `git push` in
/// a terminal does.
#[tokio::test]
async fn the_pushes_the_user_starts_run_the_repos_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(tmp.path());
    let up = fleetify_core::git::trap::isolated(&trap.repo)
        .args(["branch", "--set-upstream-to=origin/main"])
        .output()
        .unwrap();
    assert!(up.status.success());

    assert_eq!(commit(&trap.repo, "wip: one").await["ok"], true);
    let r = push(&trap.repo).await;
    assert_eq!(r["ok"], true, "{r}");
    let markers = trap.markers();
    for expected in ["hook-pre-push", "origin-pre-receive"] {
        assert!(
            markers.iter().any(|m| m == expected),
            "push: no {expected}: {markers:?}"
        );
    }

    trap.clear();
    std::fs::write(trap.repo.join("b.md"), "three\n").unwrap();
    assert_eq!(commit(&trap.repo, "wip: two").await["ok"], true);
    let folder = trap.repo.to_string_lossy().into_owned();
    let r = crate::git_ai::apply_recovery(folder, "set-upstream".into(), None, None).await;
    assert_eq!(r["ok"], true, "{r}");
    let markers = trap.markers();
    assert!(
        markers.iter().any(|m| m == "hook-pre-push"),
        "set-upstream: {markers:?}"
    );
    assert!(!markers.iter().any(|m| m == "fsmonitor"), "{markers:?}");
}

/// The commit the user asks for runs the repo's hooks, as `git commit`
/// in their terminal does; the fsmonitor still doesn't run.
#[tokio::test]
async fn the_users_own_commit_runs_the_repos_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
    let r = commit(&trap.repo, "wip: main update").await;
    assert_eq!(r["ok"], true, "{r}");
    let markers = trap.markers();
    assert!(
        markers.iter().any(|m| m == "hook-pre-commit"),
        "{markers:?}"
    );
    assert!(!markers.iter().any(|m| m == "fsmonitor"), "{markers:?}");
}

/// `gh` runs git itself (to push, to check out a merged PR's base): that
/// git runs none of the commands the folder's git config names either.
#[cfg(unix)]
#[tokio::test]
async fn the_git_gh_runs_runs_no_command_the_folders_git_config_names() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("t"));
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let gh = bin.join("gh");
    std::fs::write(&gh, "#!/bin/sh\nexec git \"$@\"\n").unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gh = gh.to_string_lossy();
    let (rc, _, err) = run(
        &gh,
        &["status", "--porcelain"],
        &trap.repo,
        Duration::from_secs(30),
    )
    .await;
    assert_eq!(rc, 0, "{err}");
    trap.assert_untouched("gh running git status");
    // The repo names its own upload-pack, so the fetch may be refused;
    // it must not run it.
    run(
        &gh,
        &["fetch", "origin"],
        &trap.repo,
        Duration::from_secs(30),
    )
    .await;
    trap.assert_untouched("gh running git fetch");
}

fn git_available() -> bool {
    fleetify_core::process::command("git")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

async fn fresh_repo(p: &Path) {
    let _ = git(&["init", "-b", "main"], p).await;
    let _ = git(&["config", "user.email", "t@x"], p).await;
    let _ = git(&["config", "user.name", "T"], p).await;
    let _ = git(&["commit", "-m", "init", "--allow-empty"], p).await;
}

/// Regression: opening a session while signed in as the NOAUTH
/// "John Doe" stub used to overwrite the repo's real committer
/// identity via `ensure_repo`, so every later commit — and the
/// `Co-authored-by` GitHub aggregates on squash-merge — was attributed
/// to John Doe. `ensure_repo` must leave an existing identity alone.
#[tokio::test]
async fn ensure_repo_never_overwrites_existing_identity_with_noauth_stub() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    fresh_repo(&repo).await; // local identity: T <t@x>

    let _ = ensure_repo(&repo, Some("John Doe"), Some(NOAUTH_STUB_EMAIL)).await;

    let (_, name, _) = git(&["config", "--local", "--get", "user.name"], &repo).await;
    let (_, email, _) = git(&["config", "--local", "--get", "user.email"], &repo).await;
    assert_eq!(name.trim(), "T", "must not clobber the real committer name");
    assert_eq!(
        email.trim(),
        "t@x",
        "must not clobber the real committer email"
    );
}

/// The stub must never be *seeded* either: a fresh repo opened under
/// NOAUTH falls back to the backend's "Fleet User" placeholder, never
/// "john.doe@fleetify.local".
#[tokio::test]
async fn ensure_repo_never_seeds_noauth_stub_into_fresh_repo() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();

    let _ = ensure_repo(&repo, Some("John Doe"), Some(NOAUTH_STUB_EMAIL)).await;

    let (_, email, _) = git(&["config", "--local", "--get", "user.email"], &repo).await;
    assert_ne!(
        email.trim(),
        NOAUTH_STUB_EMAIL,
        "the NOAUTH stub identity must never reach git config"
    );
}

/// Happy path stays intact: a real signed-in identity still seeds a
/// fresh repo that has no identity of its own.
#[tokio::test]
async fn ensure_repo_seeds_real_identity_into_fresh_repo() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();

    let _ = ensure_repo(&repo, Some("Ada Lovelace"), Some("ada@example.com")).await;

    let (_, email, _) = git(&["config", "--local", "--get", "user.email"], &repo).await;
    assert_eq!(email.trim(), "ada@example.com");
}

#[test]
fn list_prs_argv_fetches_open_not_all_state() {
    // Regression: the open-PR store (pr-store.ts) displays open PRs only, so
    // the gh fetch must use `--state open`. `--state all` spent the `--limit`
    // budget on closed/merged PRs first (gh sorts newest-created first), so
    // with a long PR history older OPEN PRs (e.g. #2/#69 behind 200+ total
    // PRs) fell outside the newest-N window and never reached the switcher.
    let argv = list_prs_argv("100");
    let i = argv
        .iter()
        .position(|a| *a == "--state")
        .expect("has --state");
    assert_eq!(argv[i + 1], "open", "must fetch open PRs, not all states");
    let j = argv
        .iter()
        .position(|a| *a == "--limit")
        .expect("has --limit");
    assert_eq!(argv[j + 1], "100");
    assert!(
        argv.iter().any(|a| a.contains("isDraft")),
        "keeps the json field set"
    );
}

#[test]
fn pr_view_fields_use_valid_gh_field_names() {
    // Regression: `gh pr view --json …,commentsCount` is rejected by gh with
    // `Unknown JSON field: "commentsCount"` (commentsCount is a
    // renderer-OUTPUT name, not a gh field). That made get_pr_status exit
    // non-zero → ok:false on EVERY poll, pinning the BranchStrip Merge
    // button on "Loading PR status…" for the gh-CLI auth path (REST was
    // fine). The gh field is `comments` (an array); the count is derived
    // from its length in the status mapping.
    let fields: Vec<&str> = PR_VIEW_FIELDS.split(',').map(str::trim).collect();
    assert!(
        fields.contains(&"comments"),
        "gh pr view needs the `comments` array field (count = .len()); got: {PR_VIEW_FIELDS}"
    );
    assert!(
        !fields.contains(&"commentsCount"),
        "`commentsCount` is NOT a valid `gh pr view` field — gh exits non-zero on it"
    );
    // Fields the status mapping + Merge gate depend on must stay present.
    // `mergeStateStatus` drives the branch-protection-aware merge gate.
    for required in [
        "number",
        "state",
        "mergeable",
        "mergeStateStatus",
        "isDraft",
        "statusCheckRollup",
    ] {
        assert!(
            fields.contains(&required),
            "missing required gh field `{required}` in {PR_VIEW_FIELDS}"
        );
    }
}

#[test]
fn normalize_check_runs_buckets_all_shapes() {
    let items = vec![
        // gh CheckRun — success → passing
        json!({ "__typename": "CheckRun", "name": "build", "status": "COMPLETED",
                    "conclusion": "SUCCESS", "detailsUrl": "https://gh/build" }),
        // gh CheckRun — failure → failing
        json!({ "__typename": "CheckRun", "name": "lint", "status": "COMPLETED",
                    "conclusion": "FAILURE", "detailsUrl": "https://gh/lint" }),
        // gh CheckRun — still running → pending
        json!({ "__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS",
                    "conclusion": null, "detailsUrl": "https://gh/test" }),
        // gh StatusContext — legacy status, pending state
        json!({ "__typename": "StatusContext", "context": "ci/legacy",
                    "state": "PENDING", "targetUrl": "https://gh/legacy" }),
        // REST check_run shape — html_url + lowercase, neutral → passing
        json!({ "name": "codeql", "status": "completed", "conclusion": "neutral",
                    "html_url": "https://gh/codeql" }),
    ];
    let c = normalize_check_runs(&items);
    assert_eq!(c["passing"], 2, "success + neutral");
    assert_eq!(c["failing"], 1, "failure");
    assert_eq!(c["pending"], 2, "in_progress + legacy pending");
    assert_eq!(c["total"], 5);
    let runs = c["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 5);
    // StatusContext maps context→name, state→conclusion, targetUrl→url.
    assert_eq!(runs[3]["name"], "ci/legacy");
    assert_eq!(runs[3]["bucket"], "pending");
    assert_eq!(runs[3]["url"], "https://gh/legacy");
    // REST html_url is picked up as the run url; bucket from conclusion.
    assert_eq!(runs[4]["url"], "https://gh/codeql");
    assert_eq!(runs[4]["bucket"], "passing");
    // Empty input → zeroed counts, empty runs (no checks / no CI).
    let empty = normalize_check_runs(&[]);
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["runs"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn main_worktree_root_resolves_primary_checkout_from_worktree() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let main_repo = tmp.path().join("main");
    std::fs::create_dir_all(&main_repo).unwrap();
    fresh_repo(&main_repo).await;

    // Carve a linked worktree whose `.git` is a file pointer.
    let wt = main_repo.join(".fleetify-worktrees").join("sid");
    let (rc, _, err) = git(
        &[
            "worktree",
            "add",
            "-b",
            "feat/x",
            &wt.to_string_lossy(),
            "main",
        ],
        &main_repo,
    )
    .await;
    assert_eq!(rc, 0, "worktree add failed: {err}");

    // From the worktree, the bootstrap root must be the PRIMARY checkout.
    let resolved = main_worktree_root(&wt).await;
    assert_eq!(
        std::fs::canonicalize(&resolved).unwrap(),
        std::fs::canonicalize(&main_repo).unwrap(),
        "worktree should resolve to the main checkout, not itself"
    );

    // From a normal checkout, it's the repo itself (no-op).
    let resolved_main = main_worktree_root(&main_repo).await;
    assert_eq!(
        std::fs::canonicalize(&resolved_main).unwrap(),
        std::fs::canonicalize(&main_repo).unwrap(),
        "normal checkout should return itself unchanged"
    );
}

#[tokio::test]
async fn is_linked_worktree_distinguishes_worktree_from_primary_checkout() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let main_repo = tmp.path().join("main");
    std::fs::create_dir_all(&main_repo).unwrap();
    fresh_repo(&main_repo).await;

    // Carve a linked worktree whose `.git` is a FILE pointer (not a dir).
    let wt = main_repo.join(".fleetify-worktrees").join("sid");
    let (rc, _, err) = git(
        &[
            "worktree",
            "add",
            "-b",
            "feat/x",
            &wt.to_string_lossy(),
            "main",
        ],
        &main_repo,
    )
    .await;
    assert_eq!(rc, 0, "worktree add failed: {err}");

    assert!(
        is_linked_worktree(&wt),
        "a linked worktree (.git is a file) must be detected as linked"
    );
    assert!(
        !is_linked_worktree(&main_repo),
        "the primary checkout (.git is a directory) must NOT be linked"
    );
}

#[test]
fn remote_delete_noop_recognizes_already_gone() {
    assert!(remote_delete_is_noop(
        "error: unable to delete 'x': remote ref does not exist"
    ));
    assert!(remote_delete_is_noop("remote ref does not exist"));
    assert!(remote_delete_is_noop(
        "fatal: couldn't find remote ref refs/heads/x"
    ));
    assert!(!remote_delete_is_noop("fatal: Authentication failed"));
    assert!(!remote_delete_is_noop(
        "error: failed to push some refs: permission denied"
    ));
}

#[test]
fn parse_pr_number_from_url() {
    assert_eq!(
        parse_pr_number("https://github.com/foo/bar/pull/42"),
        Some(42)
    );
    assert_eq!(
        parse_pr_number("https://github.com/foo/bar/pull/42/files"),
        Some(42)
    );
    assert_eq!(parse_pr_number("https://github.com/foo/bar"), None);
    assert_eq!(parse_pr_number(""), None);
}

#[test]
fn a_pr_page_carries_no_credentials_from_the_remote() {
    // An origin remote can hold a token: https://user:token@github.com/…
    assert_eq!(
        pr_page_url("https://user:tok@github.com/foo/bar", Some(1)),
        "https://github.com/foo/bar/pull/1"
    );
    assert_eq!(
        pr_page_url("https://tok@github.com/foo/bar", None),
        "https://github.com/foo/bar/pulls"
    );
}

#[test]
fn pr_page_url_targets_exact_pr_or_pulls_list() {
    assert_eq!(
        pr_page_url("https://github.com/foo/bar", Some(1)),
        "https://github.com/foo/bar/pull/1"
    );
    assert_eq!(
        pr_page_url("https://github.com/foo/bar", None),
        "https://github.com/foo/bar/pulls"
    );
}

#[test]
fn ssh_to_https_rewrites_git_url() {
    assert_eq!(
        ssh_to_https("git@github.com:foo/bar.git"),
        "https://github.com/foo/bar.git"
    );
    assert_eq!(
        ssh_to_https("https://github.com/foo/bar.git"),
        "https://github.com/foo/bar.git"
    );
}

#[test]
fn an_ssh_url_becomes_the_https_page_of_its_repository() {
    for (remote, page) in [
        ("ssh://git@github.com/o/r.git", "https://github.com/o/r.git"),
        (
            "ssh://git@github.com:22/o/r.git",
            "https://github.com/o/r.git",
        ),
        ("ssh://github.com/o/r", "https://github.com/o/r"),
        // GitHub's host for networks that only let port 443 through.
        (
            "ssh://git@ssh.github.com:443/o/r.git",
            "https://github.com/o/r.git",
        ),
    ] {
        assert_eq!(ssh_to_https(remote), page, "{remote}");
    }
    // No page is made up for anything else.
    for remote in [
        "file:///srv/git/r.git",
        "/srv/git/r.git",
        r"C:\git\r",
        r"\\server\share\r.git",
        "ssh:r",
    ] {
        assert_eq!(ssh_to_https(remote), remote);
    }
}

#[tokio::test]
async fn get_context_returns_main_and_zero_diff_on_clean_repo() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    let v = get_context(tmp.path()).await;
    assert_eq!(v["branch"], "main");
    assert_eq!(v["plus"], 0);
    assert_eq!(v["minus"], 0);
    // No remote on a fresh repo → origin/<base> is unknown → behind is 0
    // (and the field is always present so the renderer can read it).
    assert_eq!(v["baseBehind"], 0);
    assert!(v.get("error").is_none());
}

#[tokio::test]
async fn the_context_carries_no_credentials_from_the_remote() {
    // The renderer gets remoteHttpsUrl: an origin remote like
    // https://user:token@host/… must not hand it the token.
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    let remote = "https://user:tok@github.com/foo/bar.git";
    let (rc, _, err) = git(&["remote", "add", "origin", remote], tmp.path()).await;
    assert_eq!(rc, 0, "git remote add: {err}");
    let v = get_context(tmp.path()).await;
    assert_eq!(v["remoteHttpsUrl"], "https://github.com/foo/bar.git");
}

#[test]
fn free_text_loses_the_credentials_of_every_url_in_it() {
    // `git remote -v`: the https remote loses its credentials; the
    // scp-style one has no `://` and stays as it is.
    assert_eq!(
        redact_url_credentials(
            "origin\thttps://user:tok@github.com/o/r.git (fetch)\n\
                 origin\tgit@github.com:o/r.git (push)\n"
        ),
        "origin\thttps://github.com/o/r.git (fetch)\n\
             origin\tgit@github.com:o/r.git (push)\n"
    );
    assert_eq!(
        redact_url_credentials("https://tok@host/x"),
        "https://host/x"
    );
    assert_eq!(
        redact_url_credentials("from https://a:b@one.example/x to http://c@two.example/y"),
        "from https://one.example/x to http://two.example/y"
    );
}

#[test]
fn only_the_userinfo_of_a_url_is_removed() {
    // The userinfo ends at the authority's last `@`, so a password
    // holding an `@` goes too. An `@` past the host belongs to the path,
    // or to the next word.
    assert_eq!(
        redact_url_credentials("https://u:p@ss@host"),
        "https://host"
    );
    assert_eq!(
        redact_url_credentials("https://host/a@b c@d"),
        "https://host/a@b c@d"
    );
    assert_eq!(
        redact_url_credentials("see https://host or t@x"),
        "see https://host or t@x"
    );
    assert_eq!(
        redact_url_credentials("mail t@x, no url"),
        "mail t@x, no url"
    );
}

#[test]
fn a_remote_url_that_doesnt_parse_still_loses_its_credentials() {
    // The port isn't a number, so the URL parser refuses the whole URL.
    assert_eq!(
        without_credentials("https://u:t@github.com:notaport/o/r.git"),
        "https://github.com:notaport/o/r.git"
    );
}

#[test]
fn a_trace_line_carries_no_credentials_from_a_remote_url() {
    assert_eq!(
        trace_line("probe origin", true, "https://u:t@github.com/o/r.git"),
        "ok · probe origin · https://github.com/o/r.git"
    );
    // A detail is cut to 200 characters. Here the cut falls inside the
    // credentials, so they must go first.
    let detail = format!("{} https://user:token@github.com/o/r.git", "x".repeat(185));
    let line = trace_line("push HEAD", false, &detail);
    assert!(!line.contains("user"), "{line}");
}

#[test]
fn a_failed_pr_message_carries_no_credentials() {
    // The message of a failed step, or of `gh pr create`, is git or gh
    // output, which can quote a remote URL.
    let trace = vec![trace_line(
        "probe origin",
        true,
        "https://u:t@github.com/o/r.git",
    )];
    for (code, label) in [
        ("GH_STEP_FAILED", "git push"),
        ("GH_FAILED", "gh pr create"),
    ] {
        let reply = pr_failure(
            "v1",
            code,
            label,
            "fatal: unable to access 'https://u:t@github.com/o/r.git/': denied",
            &trace,
        );
        assert_eq!(
            reply,
            json!({
                "ok": false,
                "code": code,
                "error": format!(
                    "[v1] {label}: fatal: unable to access \
                     'https://github.com/o/r.git/': denied\n\n\
                     Trace:\nok · probe origin · https://github.com/o/r.git"
                ),
            })
        );
    }
}

#[tokio::test]
async fn a_failed_pr_trace_carries_no_credentials_from_the_remote() {
    // Create PR logs its trace and hands it back when a step fails. The
    // push URL is a missing local path, so the push fails here, without
    // the network, after the trace has recorded the origin.
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    fresh_repo(&repo).await;
    let origin = "https://u:t@github.com/o/r.git";
    let (rc, _, err) = git(&["remote", "add", "origin", origin], &repo).await;
    assert_eq!(rc, 0, "git remote add: {err}");
    let nowhere = tmp.path().join("no-such-remote");
    let nowhere = nowhere.to_string_lossy();
    let (rc, _, err) = git(&["remote", "set-url", "--push", "origin", &nowhere], &repo).await;
    assert_eq!(rc, 0, "git remote set-url --push: {err}");

    let reply = create_pr_via_gh(
        &repo,
        "t",
        Some("b"),
        None,
        false,
        None,
        None,
        false,
        GitProfile::UserAction,
    )
    .await;

    assert_eq!(reply["code"], "GH_STEP_FAILED", "{reply}");
    let error = reply["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("ok · probe origin · https://github.com/o/r.git"),
        "{error}"
    );
    assert!(!error.contains("u:t@"), "{error}");
}

#[test]
fn behind_if_fast_forward_counts_only_when_pure_ff() {
    // "<ahead>\t<behind>" from `rev-list --left-right --count base...origin/base`.
    assert_eq!(behind_if_fast_forward("0\t3"), 3); // behind 3, ff possible
    assert_eq!(behind_if_fast_forward("0\t0"), 0); // up to date
    assert_eq!(behind_if_fast_forward("0\t1"), 1); // behind 1
                                                   // Diverged: local base has its own commits → `pull --ff-only` would
                                                   // reject, so we must NOT advertise a sync (report 0, not the behind).
    assert_eq!(behind_if_fast_forward("2\t3"), 0);
    assert_eq!(behind_if_fast_forward("5\t0"), 0); // ahead only, nothing to sync
                                                   // Parse failures / malformed output collapse to 0 (never panics).
    assert_eq!(behind_if_fast_forward(""), 0);
    assert_eq!(behind_if_fast_forward("0"), 0); // missing behind column
    assert_eq!(behind_if_fast_forward("garbage"), 0);
}

#[tokio::test]
async fn list_branches_returns_main_after_init() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    let v = list_branches(tmp.path()).await;
    let local: Vec<String> = v["local"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert!(local.iter().any(|b| b == "main"));
}

/// Regression: `refs/remotes/<remote>/HEAD` is a SYMBOLIC ref, and
/// `%(refname:short)` shortens it to the bare remote name ("origin").
/// It used to sail through into `remote`, so the branch picker rendered
/// a row called "origin" — and clicking it ran `git checkout origin`,
/// which SUCCEEDS into a detached HEAD and strands the session's
/// worktree off its branch. Every clone has that symref, so this hit
/// the common path.
#[tokio::test]
async fn list_branches_drops_the_remote_head_symref() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin");
    let clone = tmp.path().join("clone");
    std::fs::create_dir_all(&origin).unwrap();
    fresh_repo(&origin).await;
    let (rc, _, _) = git(
        &["clone", &origin.to_string_lossy(), &clone.to_string_lossy()],
        tmp.path(),
    )
    .await;
    if rc != 0 {
        return; // clone unavailable in this sandbox — nothing to assert
    }

    let v = list_branches(&clone).await;
    let remote: Vec<String> = v["remote"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();

    // The symref is gone...
    assert!(
        !remote.iter().any(|b| b == "origin"),
        "bare remote name leaked into the branch list: {remote:?}"
    );
    // ...but the real remote-tracking branch is still there.
    assert!(
        remote.iter().any(|b| b == "origin/main"),
        "real remote branch missing: {remote:?}"
    );
}

#[tokio::test]
async fn preflight_flags_no_commits_on_fresh_init() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    // Skip if ancestor repo would mask our state.
    if fleetify_backend::services::worktree::is_git_repo(&tmp.path().to_string_lossy()).await {
        return;
    }
    let _ = git(&["init", "-b", "main"], tmp.path()).await;
    let v = preflight_check(tmp.path()).await;
    assert_eq!(v["ok"], false);
    let kinds: Vec<&str> = v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["type"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"nested-no-commits"));
}

#[tokio::test]
async fn carve_next_round_creates_branch_from_base() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    let v = carve_next_round(tmp.path(), "fleet/x-y", "main").await;
    assert_eq!(v["ok"], true);
    assert_eq!(v["branch"], "fleet/x-y");
    assert_eq!(
        current_branch_str(tmp.path()).await.as_deref(),
        Some("fleet/x-y")
    );
}

#[tokio::test]
async fn link_bootstrap_puts_gitignore_on_main_as_chore() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    // Skip if an ancestor repo would mask our fresh-init state.
    if fleetify_backend::services::worktree::is_git_repo(&tmp.path().to_string_lossy()).await {
        return;
    }
    let res = ensure_repo_for_link(
        tmp.path(),
        "My Feature",
        Some("main"),
        Some("fleet/x-ab12"),
        None,
        true,
        GitProfile::UserAction,
    )
    .await;
    assert!(res.is_none(), "bootstrap should succeed: {res:?}");
    // .gitignore is committed on MAIN with a conventional `chore:` subject.
    let (_, subj, _) = git(
        &["log", "main", "-1", "--format=%s", "--", ".gitignore"],
        tmp.path(),
    )
    .await;
    assert!(
        subj.to_lowercase().contains("chore"),
        "gitignore commit on main must be conventional: {subj:?}"
    );
    // .gitignore lives on main's tree (not only the feature branch).
    let (_, tree_main, _) = git(&["ls-tree", "--name-only", "main"], tmp.path()).await;
    assert!(
        tree_main.contains(".gitignore"),
        ".gitignore must be on main: {tree_main:?}"
    );
    // The session ended on the carved feature branch.
    assert_eq!(
        current_branch_str(tmp.path()).await.as_deref(),
        Some("fleet/x-ab12")
    );
}

/// The link-path bootstrap commits honour the attribution setting: the
/// baseline commit credits Fleetify only while attribution is on.
#[tokio::test]
async fn link_bootstrap_trailer_follows_attribution_setting() {
    if !git_available() {
        return;
    }
    for attribution in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        // Skip if an ancestor repo would mask our fresh-init state.
        if fleetify_backend::services::worktree::is_git_repo(&tmp.path().to_string_lossy()).await {
            return;
        }
        let res = ensure_repo_for_link(
            tmp.path(),
            "My Feature",
            Some("main"),
            Some("fleet/x-ab12"),
            None,
            attribution,
            GitProfile::UserAction,
        )
        .await;
        assert!(res.is_none(), "bootstrap should succeed: {res:?}");
        let (_, log, _) = git(&["log", "--all", "--format=%B"], tmp.path()).await;
        assert_eq!(
            log.to_ascii_lowercase()
                .contains("co-authored-by: fleetify <"),
            attribution,
            "attribution={attribution}, commit messages: {log:?}"
        );
    }
}

#[tokio::test]
async fn ensure_repo_on_empty_dir_creates_repo() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    // Some Windows/CI envs have a `.git` at $HOME or above %TEMP%,
    // making the tempdir already "inside" a repo — ensure_repo then
    // (correctly) skips init. Skip the assertion in that case.
    let path = tmp.path().to_string_lossy().to_string();
    if fleetify_backend::services::worktree::is_git_repo(&path).await {
        return;
    }
    let v = ensure_repo(tmp.path(), Some("T"), Some("t@x")).await;
    assert_eq!(v["ok"], true);
    let (rc, head, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], tmp.path()).await;
    assert_eq!(rc, 0);
    assert_eq!(head.trim(), "main");
}

/// R45: the folder of a session that runs in a terminal is one the
/// user works in there, and did not pick in Fleetify. Opening the
/// session must change nothing in it: no `git init`, no `.gitignore`,
/// no commit of whatever it holds. The renderer doesn't ask for it, and
/// this is the second lock: the backend's own rows say whose folder it
/// is.
#[tokio::test]
async fn ensure_repo_leaves_the_folder_of_a_terminal_linked_session_alone() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().to_string_lossy().to_string();
    std::fs::write(tmp.path().join("notes.txt"), "mine\n").unwrap();
    // The backend asks its database until this test ends: the lock
    // keeps the other `ensure_repo` tests out until then.
    let (_pool, _detach) = backend_with_a_terminal_session_in(&folder).await;

    let v = ensure_repo(tmp.path(), Some("T"), Some("t@x")).await;

    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["code"], "LINKED_TO_CLI", "{v}");
    let left: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["notes.txt"], "the folder was changed");
}

/// A repo at `repo` with one tracked file, and a linked worktree of it
/// on `branch` at `<repo>/.fleetify-worktrees/<name>`, as a session with
/// a worktree of its own has. Returns the worktree's path.
async fn repo_with_worktree(repo: &Path, name: &str, branch: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(repo).unwrap();
    fresh_repo(repo).await;
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    let _ = git(&["add", "a.txt"], repo).await;
    let _ = git(&["commit", "-m", "a"], repo).await;
    // As `ensure_worktrees_ignored` leaves a repo.
    std::fs::write(repo.join(".git/info/exclude"), ".fleetify-worktrees/\n").unwrap();
    let wt = repo.join(".fleetify-worktrees").join(name);
    let wt_arg = wt.to_string_lossy().into_owned();
    let (rc, _, err) = git(&["worktree", "add", "-b", branch, &wt_arg], repo).await;
    assert_eq!(rc, 0, "worktree add: {err}");
    wt
}

/// I-1: before the sidebar deletes a session, it saves what the session
/// left in its worktree (`snapshot`). Never in the folder of a session
/// that runs in a terminal: a terminal may be at work in it right now.
#[tokio::test]
async fn the_snapshot_before_a_delete_saves_nothing_in_a_terminal_sessions_folder() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    let linked = repo_with_worktree(&repo, "linked", "fleet/linked").await;
    let other = repo.join(".fleetify-worktrees").join("other");
    let other_arg = other.to_string_lossy().into_owned();
    let _ = git(&["worktree", "add", "-b", "fleet/other", &other_arg], &repo).await;
    for wt in [&linked, &other] {
        std::fs::write(wt.join("half-done.txt"), "work in progress\n").unwrap();
    }
    // A session surfaced from a terminal in one of the two worktrees.
    let (_pool, _detach) = backend_with_a_terminal_session_in(&linked.to_string_lossy()).await;
    let message = "Fleetify: snapshot before delete (Say OK)";

    let refused = snapshot(&linked, message).await;
    let saved = snapshot(&other, message).await;

    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["code"], "LINKED_TO_CLI", "{refused}");
    let (_, status, _) = git(&["status", "--porcelain"], &linked).await;
    assert_eq!(status.trim(), "?? half-done.txt", "the folder was changed");

    assert_eq!(saved["ok"], true, "{saved}");
    let (_, status, _) = git(&["status", "--porcelain"], &other).await;
    assert_eq!(status.trim(), "", "the work was left in the worktree");
    let (_, stashes, _) = git(&["stash", "list", "--format=%gs"], &repo).await;
    assert_eq!(stashes.trim(), format!("On fleet/other: {message}"));
}

/// What a session left in its worktree is kept in a named stash, untracked
/// files included, and no commit is made: no branch moves, and a file git
/// doesn't ignore, such as a `.env`, is never added to a commit. The main
/// checkout, and what the user has there, is left alone.
#[tokio::test]
async fn the_snapshot_stashes_the_worktree_and_commits_nothing() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    let wt = repo_with_worktree(&repo, "s1", "fleet/s1").await;
    std::fs::write(wt.join("a.txt"), "two\n").unwrap();
    std::fs::write(wt.join("new.rs"), "fn main() {}\n").unwrap();
    std::fs::write(wt.join(".env"), "TOKEN=x\n").unwrap();
    // The user's own work in the main checkout.
    std::fs::write(repo.join("a.txt"), "mine\n").unwrap();
    std::fs::write(repo.join("notes.txt"), "mine\n").unwrap();
    let (main_before, branch_before) = (
        head_of(&repo, "main").await,
        head_of(&repo, "fleet/s1").await,
    );
    let message = "Fleetify: snapshot before delete (T)";

    let v = snapshot(&wt, message).await;

    assert_eq!(v["ok"], true, "{v}");
    let stash = v["stash"].as_str().expect("the stash's id");
    assert_eq!(stash, head_of(&repo, "refs/stash").await);
    assert_eq!(head_of(&repo, "main").await, main_before, "main moved");
    assert_eq!(
        head_of(&repo, "fleet/s1").await,
        branch_before,
        "the branch moved"
    );
    let (_, files, _) = git(
        &[
            "stash",
            "show",
            "--include-untracked",
            "--name-only",
            "stash@{0}",
        ],
        &repo,
    )
    .await;
    let mut files: Vec<&str> = files.lines().collect();
    files.sort_unstable();
    assert_eq!(files, [".env", "a.txt", "new.rs"]);
    let (_, status, _) = git(&["status", "--porcelain"], &repo).await;
    assert_eq!(
        status.trim(),
        "M a.txt\n?? notes.txt",
        "the main checkout was changed"
    );
}

/// The snapshot before a delete is Fleetify's own call: in a worktree of
/// a repo whose config names commands (an fsmonitor, hooks), the stash
/// runs none of them and still saves the work. With a filter of the
/// repo's own it can't run, so it refuses, and the worktree is kept as
/// it is (the sidebar deletes only after `ok: true`).
#[tokio::test]
async fn the_snapshot_runs_no_command_the_repos_git_config_names() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for filters in [false, true] {
        let dir = tmp.path().join(if filters { "f" } else { "n" });
        let trap = if filters {
            fleetify_core::git::trap::TrapRepo::create(&dir)
        } else {
            fleetify_core::git::trap::TrapRepo::create_without_filters(&dir)
        };
        let wt = dir.join("wt");
        let out = fleetify_core::git::trap::isolated(&trap.repo)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
            ])
            .args(["worktree", "add", "--no-checkout", "-b", "fleet/s1"])
            .arg(&wt)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out = fleetify_core::git::trap::isolated(&wt)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
            ])
            .args([
                "-c",
                "filter.trap.smudge=cat",
                "-c",
                "filter.trap.clean=cat",
            ])
            .args([
                "-c",
                "filter.crypt.smudge=cat",
                "-c",
                "filter.crypt.clean=cat",
            ])
            .args(["-c", "filter.inc.smudge=cat", "-c", "filter.inc.clean=cat"])
            .args(["reset", "--hard", "--quiet"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::write(wt.join("new.txt"), "work\n").unwrap();
        std::fs::write(wt.join("a.txt"), "changed\n").unwrap();
        trap.clear();

        let v = snapshot(&wt, "Fleetify: snapshot before delete (T)").await;

        trap.assert_untouched(if filters {
            "the snapshot, filters set"
        } else {
            "the snapshot"
        });
        if filters {
            assert_eq!(v["ok"], false, "{v}");
            assert_eq!(
                std::fs::read_to_string(wt.join("new.txt")).unwrap(),
                "work\n",
                "a refused snapshot touched the worktree"
            );
        } else {
            assert_eq!(v["ok"], true, "{v}");
            assert!(v["stash"].is_string(), "{v}");
            assert!(!wt.join("new.txt").exists(), "the work wasn't stashed");
        }
    }
}

/// A clean worktree has nothing to save: no stash is made.
#[tokio::test]
async fn the_snapshot_of_a_clean_worktree_makes_no_stash() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    let wt = repo_with_worktree(&repo, "s1", "fleet/s1").await;

    let v = snapshot(&wt, "Fleetify: snapshot before delete (T)").await;

    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["stash"], Value::Null, "{v}");
    let (_, stashes, _) = git(&["stash", "list"], &repo).await;
    assert_eq!(stashes.trim(), "");
}

/// The snapshot is only for a session's own worktree. A main checkout,
/// where a session works in place or the user works, is refused.
#[tokio::test]
async fn the_snapshot_refuses_a_main_checkout() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    let _wt = repo_with_worktree(&repo, "s1", "fleet/s1").await;
    std::fs::write(repo.join("notes.txt"), "mine\n").unwrap();

    let main = snapshot(&repo, "Fleetify: snapshot before delete (T)").await;

    assert_eq!(main["ok"], false, "{main}");
    assert_eq!(main["code"], "NOT_A_WORKTREE", "{main}");
    let (_, log, _) = git(&["log", "--format=%s"], &repo).await;
    assert_eq!(log.trim(), "a\ninit", "a commit landed");
    let (_, status, _) = git(&["status", "--porcelain"], &repo).await;
    assert_eq!(status.trim(), "?? notes.txt");
    let (_, stashes, _) = git(&["stash", "list"], &repo).await;
    assert_eq!(stashes.trim(), "");
}

/// A session's worktree is stashed whatever it has checked out: a branch
/// an agent switched to, or a detached HEAD. The stash records where it
/// was made.
#[tokio::test]
async fn the_snapshot_stashes_a_worktree_on_another_branch_or_a_detached_head() {
    if !git_available() {
        return;
    }
    let _pool = BACKEND_POOL_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("proj");
    let switched = repo_with_worktree(&repo, "s1", "fleet/s1").await;
    let _ = git(&["switch", "-c", "agent/experiment"], &switched).await;
    std::fs::write(switched.join("wip.txt"), "wip\n").unwrap();
    let detached = repo.join(".fleetify-worktrees").join("s2");
    let detached_arg = detached.to_string_lossy().into_owned();
    let _ = git(&["worktree", "add", "--detach", &detached_arg], &repo).await;
    std::fs::write(detached.join("wip.txt"), "wip\n").unwrap();
    let message = "Fleetify: snapshot before delete (T)";

    let on_branch = snapshot(&switched, message).await;
    let on_detached = snapshot(&detached, message).await;

    assert_eq!(on_branch["ok"], true, "{on_branch}");
    assert_eq!(on_detached["ok"], true, "{on_detached}");
    let (_, stashes, _) = git(&["stash", "list", "--format=%gs"], &repo).await;
    let stashes: Vec<&str> = stashes.lines().collect();
    assert_eq!(stashes.len(), 2, "{stashes:?}");
    assert!(
        stashes[1].starts_with("On agent/experiment: "),
        "{stashes:?}"
    );
    assert!(stashes[0].contains(message), "{stashes:?}");
}

/// A command still running at its timeout is killed, and gone, before
/// the call returns: nothing else touches its folder while it might
/// still be at work there.
#[cfg(unix)]
#[tokio::test]
async fn a_timed_out_command_is_killed_before_the_call_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let started = std::time::Instant::now();
    let (rc, _, err) = run_killing(
        "sh",
        &["-c", "echo $$ > pid; exec sleep 30"],
        tmp.path(),
        Duration::from_millis(500),
    )
    .await;
    assert_eq!(rc, -1);
    assert!(err.contains("timed out"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid = std::fs::read_to_string(tmp.path().join("pid")).unwrap();
    let alive = fleetify_core::process::command("kill")
        .args(["-0", pid.trim()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(
        !alive,
        "the timed-out command {} is still running",
        pid.trim()
    );
}

#[tokio::test]
async fn a_command_that_finishes_in_time_reports_its_output() {
    let tmp = tempfile::tempdir().unwrap();
    let (rc, out, _) =
        run_killing("git", &["--version"], tmp.path(), Duration::from_secs(30)).await;
    assert_eq!(rc, 0);
    assert!(out.starts_with("git version"), "{out}");
}

#[tokio::test]
async fn diff_summary_without_remote_returns_error_envelope() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    let v = diff_summary(tmp.path(), "main").await;
    // No `origin/main` ref → faithful error envelope.
    assert_eq!(v["ok"], false);
    assert!(v.get("error").is_some());
}

#[tokio::test]
async fn commit_then_push_no_remote_surfaces_error() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    fresh_repo(tmp.path()).await;
    std::fs::write(tmp.path().join("x.txt"), "hello").unwrap();
    let v = commit(tmp.path(), "add x").await;
    assert_eq!(v["ok"], true);
    // No remote → push reports error (faithful: ok:false, error).
    let p = push(tmp.path()).await;
    assert_eq!(p["ok"], false);
    assert!(p.get("error").is_some());
}
