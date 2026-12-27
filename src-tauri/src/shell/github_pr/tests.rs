use super::*;

#[test]
fn rerun_request_shapes() {
    assert_eq!(
        build_rerun_job_request(&origin(), 456),
        (
            "POST",
            "https://api.github.com/repos/acme/app/actions/jobs/456/rerun".to_string()
        )
    );
    assert_eq!(
        build_rerun_run_request(&origin(), 123),
        (
            "POST",
            "https://api.github.com/repos/acme/app/actions/runs/123/rerun-failed-jobs".to_string()
        )
    );
}

#[test]
fn rerun_status_mapping() {
    assert_eq!(rerun_status_to_value(201, "")["ok"], true);
    assert_eq!(rerun_status_to_value(200, "")["ok"], true);
    assert_eq!(
        rerun_status_to_value(403, "no")["code"],
        "ACTIONS_FORBIDDEN"
    );
    assert_eq!(rerun_status_to_value(404, "gone")["code"], "NOT_FOUND");
    assert_eq!(rerun_status_to_value(500, "boom")["ok"], false);
}

#[test]
fn a_branch_name_is_percent_encoded_in_the_ref_path() {
    let o = parse_origin("https://github.com/acme/app.git").unwrap();
    let (_, url) = build_delete_ref_request(&o, "fix/#123-50%");
    assert_eq!(
        url,
        "https://api.github.com/repos/acme/app/git/refs/heads/fix/%23123-50%25"
    );
}

#[test]
fn pr_calls_only_resolve_github_remotes() {
    assert!(github_origin("https://github.com/o/r.git").is_some());
    assert!(github_origin("git@GitHub.com:o/r.git").is_some());
    for other in [
        "https://bitbucket.org/o/r.git",
        "git@gitlab.com:o/r.git",
        "https://example.com/o/r.git",
        "https://github.com.example.com/o/r.git",
    ] {
        assert!(github_origin(other).is_none(), "{other}");
    }
}

#[test]
fn parse_origin_https_and_ssh() {
    let a = parse_origin("https://github.com/foo/bar.git").unwrap();
    assert_eq!(a.host, "github.com");
    assert_eq!(a.owner, "foo");
    assert_eq!(a.repo, "bar");

    let b = parse_origin("git@github.com:foo/bar.git").unwrap();
    assert_eq!(b.host, "github.com");
    assert_eq!(b.owner, "foo");
    assert_eq!(b.repo, "bar");

    // Without .git suffix.
    let c = parse_origin("https://github.com/foo/bar").unwrap();
    assert_eq!(c.repo, "bar");

    // Garbage.
    assert!(parse_origin("not-a-url").is_none());
}

#[test]
fn parse_origin_drops_the_credentials_an_origin_url_can_hold() {
    // They used to end up in the host, which then wasn't github.com.
    let o = parse_origin("https://user:tok@github.com/o/r.git").unwrap();
    assert_eq!(o.host, "github.com");
    assert_eq!(o.owner, "o");
    assert_eq!(o.repo, "r");
}

#[tokio::test]
async fn adding_origin_answers_an_existing_one_without_its_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path();
    let (rc, _, _) = run("git", &["init"], folder, Duration::from_secs(10)).await;
    if rc != 0 {
        return; // no usable git here
    }
    let origin = "https://u:t@github.com/o/r.git";
    let (rc, _, err) = run(
        "git",
        &["remote", "add", "origin", origin],
        folder,
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(rc, 0, "git remote add: {err}");
    assert_eq!(
        add_origin_remote(folder, "o", "r").await,
        json!({ "ok": true, "url": "https://github.com/o/r.git" })
    );
}

#[test]
fn sanitize_repo_name_strips_special_chars() {
    assert_eq!(sanitize_repo_name("/Users/jack/My Project!"), "My-Project");
    assert_eq!(sanitize_repo_name("C:\\dev\\foo bar"), "foo-bar");
    assert_eq!(sanitize_repo_name(""), "fleet-project");
    assert_eq!(sanitize_repo_name("---"), "fleet-project");
}

#[test]
fn generate_feature_branch_name_shape() {
    let n = generate_feature_branch_name("Refactor auth module");
    assert!(n.starts_with("fleet/refactor-auth-module-"));
    // 8 hex chars suffix.
    assert!(n
        .split('-')
        .next_back()
        .unwrap()
        .chars()
        .all(|c| c.is_ascii_hexdigit()));

    // Empty title falls back to "fleet".
    let n2 = generate_feature_branch_name("");
    assert!(n2.starts_with("fleet/fleet-"));
}

#[tokio::test]
async fn the_pr_push_keeps_the_token_off_the_command_line() {
    let token = "ghu_pushTestToken0123456789";
    let o = Origin {
        host: "GitHub.com".into(),
        owner: "foo".into(),
        repo: "bar".into(),
    };
    assert_eq!(push_url(&o), "https://github.com/foo/bar.git");
    let refspecs = vec!["HEAD:fleet/x-1".to_string()];
    let tmp = tempfile::tempdir().unwrap();
    let (cmd, withheld) = push_command(tmp.path(), &o, token, &refspecs, GitProfile::UserAction)
        .await
        .expect("the command");
    assert_eq!(withheld, None);
    let args: Vec<String> = cmd
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.iter().all(|a| !a.contains(token)), "{args:?}");
    let push = args.iter().position(|a| a == "push").expect("push");
    assert_eq!(
        args[push..],
        ["push", "https://github.com/foo/bar.git", "HEAD:fleet/x-1"]
    );
    // The token reaches git as the env-carried header, for that exact
    // URL, and nowhere else.
    let env = envs(&cmd);
    assert!(
        env.iter()
            .any(|(_, v)| v.starts_with("Authorization: Basic ")),
        "{env:?}"
    );
    assert!(env
        .iter()
        .any(|(_, v)| v == "http.https://github.com/foo/bar.git.extraheader"));

    // A folder whose own git config sets a network key: no token, and
    // the reason.
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "http.proxy", "http://evil:1"],
    ] {
        let (rc, _, err) = run("git", args, &repo, Duration::from_secs(15)).await;
        assert_eq!(rc, 0, "{err}");
    }
    let (cmd, withheld) = push_command(&repo, &o, token, &refspecs, GitProfile::UserAction)
        .await
        .expect("the command");
    assert_eq!(
        withheld,
        Some(clone::Withheld::RepoConfig("http.proxy".into()))
    );
    assert!(envs(&cmd)
        .iter()
        .all(|(_, v)| !v.starts_with("Authorization")));
}

/// Create PR's push runs as whoever started it: as the user's for the
/// button and the PR dialog, and as Fleetify's (no hooks, no signed
/// push) for the PR the strip opens on its own. Either way the token
/// goes pinned to the push URL, and nothing can stop to ask for
/// credentials, with the token or without it.
#[tokio::test]
async fn the_pr_push_runs_as_whoever_started_it() {
    let token = "ghu_pushTestToken0123456789";
    let refspecs = vec!["HEAD:fleet/x-1".to_string()];
    let header_key = format!("http.{}.extraheader", push_url(&origin()));
    let no_prompt = ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());
    let tmp = tempfile::tempdir().unwrap();
    for (profile, fleetify_s) in [
        (GitProfile::Fleetify, true),
        (GitProfile::UserAction, false),
    ] {
        let (cmd, withheld) = push_command(tmp.path(), &origin(), token, &refspecs, profile)
            .await
            .expect("the command");
        assert_eq!(withheld, None, "{profile:?}");
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let sets = |setting: &str| {
            args.windows(2)
                .any(|w| w[0] == "-c" && w[1].starts_with(setting))
        };
        assert_eq!(sets("core.hooksPath="), fleetify_s, "{profile:?}: {args:?}");
        assert_eq!(
            sets("push.gpgSign=false"),
            fleetify_s,
            "{profile:?}: {args:?}"
        );
        let env = envs(&cmd);
        assert!(env.iter().any(|(_, v)| *v == header_key), "{profile:?}");
        assert!(env.contains(&no_prompt), "{profile:?}: {env:?}");
    }

    // A folder whose own git config keeps the token home.
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "http.proxy", "http://evil:1"],
    ] {
        let (rc, _, err) = run("git", args, &repo, Duration::from_secs(15)).await;
        assert_eq!(rc, 0, "{err}");
    }
    for profile in [GitProfile::Fleetify, GitProfile::UserAction] {
        let (cmd, withheld) = push_command(&repo, &origin(), token, &refspecs, profile)
            .await
            .expect("the command");
        assert!(withheld.is_some(), "{profile:?}");
        assert!(envs(&cmd).contains(&no_prompt), "{profile:?}");
    }
}

/// The environment `cmd` sets, as pairs.
fn envs(cmd: &tokio::process::Command) -> Vec<(String, String)> {
    cmd.as_std()
        .get_envs()
        .filter_map(|(k, v)| {
            Some((
                k.to_string_lossy().into_owned(),
                v?.to_string_lossy().into_owned(),
            ))
        })
        .collect()
}

fn origin() -> Origin {
    Origin {
        host: "github.com".into(),
        owner: "acme".into(),
        repo: "app".into(),
    }
}

#[test]
fn list_prs_request_shape() {
    let (method, url) = build_list_prs_request(&origin(), 100);
    assert_eq!(method, "GET");
    assert_eq!(
            url,
            "https://api.github.com/repos/acme/app/pulls?state=open&per_page=100&sort=created&direction=desc"
        );
}

#[test]
fn pr_view_and_check_runs_request_shape() {
    assert_eq!(
        build_pr_view_request(&origin(), 98).1,
        "https://api.github.com/repos/acme/app/pulls/98"
    );
    assert_eq!(
        build_check_runs_request(&origin(), "abc123").1,
        "https://api.github.com/repos/acme/app/commits/abc123/check-runs"
    );
}

#[test]
fn pr_status_maps_rest_fields() {
    let pull = json!({
        "number": 98, "html_url": "https://github.com/acme/app/pull/98",
        "state": "open", "draft": true, "mergeable": true,
        "base": {"ref":"main"}, "head": {"ref":"fleet/x","sha":"abc"}, "comments": 3
    });
    let checks = json!({"check_runs":[
        {"conclusion":"success"},{"conclusion":"failure"},{"status":"in_progress","conclusion":null}
    ]});
    let pr = map_pr_status(&pull, &checks);
    assert_eq!(pr["number"], 98);
    assert_eq!(pr["state"], "OPEN");
    assert_eq!(pr["isDraft"], true);
    assert_eq!(pr["mergeable"], "MERGEABLE");
    assert_eq!(pr["baseRefName"], "main");
    assert_eq!(pr["headRefName"], "fleet/x");
    assert_eq!(pr["checks"]["passing"], 1);
    assert_eq!(pr["checks"]["failing"], 1);
    assert_eq!(pr["checks"]["pending"], 1);
    assert_eq!(pr["checks"]["total"], 3);
    assert_eq!(pr["commentsCount"], 3);
}

#[test]
fn ready_graphql_body_shape() {
    let body = build_ready_graphql("PR_node_abc");
    assert!(body["query"]
        .as_str()
        .unwrap()
        .contains("markPullRequestReadyForReview"));
    assert_eq!(body["variables"]["id"], "PR_node_abc");
}

/// GraphQL answers a mutation it refused with a 200 that carries `errors`,
/// so a 200 alone doesn't make the pull request ready: only an answer that
/// says it is no longer a draft does.
#[test]
fn a_pull_request_is_ready_only_when_the_answer_says_it_is_no_draft() {
    let ready = |is_draft: Value| json!({ "data": { "markPullRequestReadyForReview": { "pullRequest": { "isDraft": is_draft } } } });

    let refused = ready_result(&json!({
        "data": { "markPullRequestReadyForReview": null },
        "errors": [
            { "message": "Resource not accessible by integration" },
            { "message": "Something else" },
        ],
    }));
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["code"], "GRAPHQL");
    assert_eq!(
        refused["error"],
        "Resource not accessible by integration | Something else"
    );

    for body in [
        ready(json!(true)),
        json!({ "data": { "markPullRequestReadyForReview": { "pullRequest": {} } } }),
        json!({}),
        Value::Null,
    ] {
        let still_draft = ready_result(&body);
        assert_eq!(still_draft["ok"], false, "{body}");
        assert_eq!(still_draft["code"], "GRAPHQL", "{body}");
    }

    assert_eq!(ready_result(&ready(json!(false))), json!({ "ok": true }));
}

#[test]
fn merge_and_delete_ref_request_shape() {
    let (m, url, body) = build_merge_request(&origin(), 98, "squash");
    assert_eq!(m, "PUT");
    assert_eq!(url, "https://api.github.com/repos/acme/app/pulls/98/merge");
    assert_eq!(body["merge_method"], "squash");
    assert_eq!(
        build_merge_request(&origin(), 1, "bogus").2["merge_method"],
        "merge"
    );
    let (dm, durl) = build_delete_ref_request(&origin(), "fleet/x-ab12");
    assert_eq!(dm, "DELETE");
    assert_eq!(
        durl,
        "https://api.github.com/repos/acme/app/git/refs/heads/fleet/x-ab12"
    );
}
