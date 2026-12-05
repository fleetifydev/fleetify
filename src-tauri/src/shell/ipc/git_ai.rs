//! AI git helpers (`shell::git_ai`), and the recovery and preflight fixes
//! they suggest.

use std::path::PathBuf;

use crate::shell::{git, git_ai};

// ── AI git helpers (Quick Commit / PR Summary / Review) ─────────
#[tauri::command]
pub async fn git_generate_commit_message(
    folder: String,
    tool: Option<String>,
    is_initial: Option<bool>,
) -> serde_json::Value {
    git_ai::generate_commit_message(folder, tool, is_initial.unwrap_or(false)).await
}

#[tauri::command]
pub async fn git_generate_pr_summary(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> serde_json::Value {
    git_ai::generate_pr_summary(folder, base_branch, tool).await
}

#[tauri::command]
pub async fn git_review_diff(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> serde_json::Value {
    git_ai::review_diff(folder, base_branch, tool).await
}

// ── Recovery + preflight (sad-path) ─────────────────────────────
#[tauri::command]
pub async fn git_diagnose_failure(
    folder: String,
    error_message: String,
    tool: Option<String>,
    context: Option<String>,
    base_branch: Option<String>,
) -> serde_json::Value {
    git_ai::diagnose_failure(folder, error_message, tool, context, base_branch).await
}

#[tauri::command]
pub async fn git_apply_recovery(
    folder: String,
    action: String,
    base_branch: Option<String>,
    command: Option<String>,
) -> serde_json::Value {
    use serde_json::json;
    let folder_pb = PathBuf::from(&folder);
    let base = base_branch.unwrap_or_else(|| "main".to_string());

    if !git_ai::RECOVERY_ACTIONS.iter().any(|a| *a == action) || action == "manual" {
        return json!({ "ok": false, "error": format!("unsupported recovery action: {action}") });
    }

    // What reaches git or gh is only what the app planned: a named action's
    // own command, which needs an `origin` remote and a base branch that is
    // a branch name, or a custom command in one of the forms
    // `git_ai::vet_recovery_command` knows, with remotes the repository has.
    let ctx = git_ai::recovery_context(&folder_pb, &base).await;
    let planned = match git_ai::plan_recovery(&action, &base, command.as_deref(), &ctx) {
        Ok(planned) => planned,
        Err(reason) => {
            return json!({ "ok": false, "error": format!("recovery refused: {reason}") })
        }
    };
    // The pull and pushes the user picks run as theirs (hooks, their ssh
    // command and credentials); a command text from elsewhere doesn't. The
    // fixed actions go to the network through `git::run_network`: in a clone
    // Fleetify manages, with the linked GitHub token in git's environment.
    // `pull-rebase` is a fetch and then a local rebase, which checks files
    // out with no token in its environment.
    let user = fleetify_core::git::Profile::UserAction;
    let timeout = std::time::Duration::from_secs(30);
    let (label, (rc, out, err)) = match action.as_str() {
        "pull-rebase" => {
            let fetched = git::run_network(
                user,
                &[
                    "-c",
                    "fetch.writeFetchHEAD=true",
                    "fetch",
                    "--end-of-options",
                    "origin",
                    &base,
                ],
                &folder_pb,
                timeout,
            )
            .await;
            let label = format!("git pull --rebase origin {base}");
            if fetched.0 != 0 {
                (label, fetched)
            } else {
                // What `pull --rebase` replays: the branch's commits since it
                // forked from origin/<base> (by that ref's reflog), so that a
                // commit the remote dropped in a force-push doesn't come
                // back. With no fork point, everything not in FETCH_HEAD.
                let tracking = format!("refs/remotes/origin/{base}");
                let fork_point = ["merge-base", "--fork-point", &tracking, "HEAD"];
                let (rc, fork, _) = git::run("git", &fork_point, &folder_pb, timeout).await;
                let fork = fork.trim();
                let rebase: Vec<&str> = if rc == 0 && !fork.is_empty() {
                    vec!["rebase", "--onto", "FETCH_HEAD", fork]
                } else {
                    vec!["rebase", "FETCH_HEAD"]
                };
                let rebased = git::run_as(user, "git", &rebase, &folder_pb, timeout).await;
                (label, rebased)
            }
        }
        "force-with-lease" | "set-upstream" => {
            let args: &[&str] = if action == "force-with-lease" {
                &["push", "--force-with-lease", "origin", "HEAD"]
            } else {
                &["push", "-u", "origin", "HEAD"]
            };
            (
                format!("git {}", args.join(" ")),
                git::run_network(user, args, &folder_pb, timeout).await,
            )
        }
        "custom-command" => {
            // A form `git_ai::vet_recovery_command` knows, with remotes the
            // repository has; a push of it to a repository on disk runs none
            // of that repository's hooks (`fleetify_core::git`'s receive-pack).
            let args_ref: Vec<&str> = planned.args.iter().map(String::as_str).collect();
            (
                format!("{} {}", planned.bin, planned.args.join(" ")),
                git::run_as(
                    fleetify_core::git::Profile::Fleetify,
                    planned.bin,
                    &args_ref,
                    &folder_pb,
                    timeout,
                )
                .await,
            )
        }
        _ => {
            return json!({ "ok": false, "error": format!("unsupported recovery action: {action}") })
        }
    };

    if rc != 0 {
        let msg = if err.is_empty() {
            format!("{label} failed")
        } else {
            err.trim().to_string()
        };
        return json!({ "ok": false, "error": msg });
    }
    json!({ "ok": true, "output": out })
}

#[tauri::command]
pub async fn git_apply_preflight_fix(
    folder: String,
    action: String,
    data: Option<serde_json::Value>,
) -> serde_json::Value {
    use serde_json::json;
    let folder_pb = PathBuf::from(&folder);

    if action == "nest-ignore" {
        let rel = data
            .as_ref()
            .and_then(|d| d.get("path"))
            .and_then(|p| p.as_str())
            .unwrap_or("");
        if rel.is_empty() {
            return json!({ "ok": false, "error": "nest-ignore requires data.path" });
        }
        let rule = format!("{}/", rel.trim_end_matches('/'));
        // Append-if-missing to .gitignore. Idempotent.
        let gi_path = folder_pb.join(".gitignore");
        let existing = std::fs::read_to_string(&gi_path).unwrap_or_default();
        let lines: Vec<String> = existing
            .split('\n')
            .map(|l| l.trim_end_matches('\r').trim().to_string())
            .collect();
        let already = lines.iter().any(|l| l == &rule);
        let wrote = if !already {
            let body = if existing.is_empty() || existing.ends_with('\n') {
                format!("{existing}{rule}\n")
            } else {
                format!("{existing}\n{rule}\n")
            };
            if let Err(e) = std::fs::write(&gi_path, body) {
                return json!({ "ok": false, "error": e.to_string() });
            }
            true
        } else {
            false
        };
        // Drop any existing index entry for the nested dir so a stale
        // gitlink doesn't keep the failure alive across retries.
        let _ = git::run(
            "git",
            &["rm", "--cached", "-rf", "--ignore-unmatch", rel],
            &folder_pb,
            std::time::Duration::from_secs(15),
        )
        .await;
        let out = if wrote {
            format!("Added \"{rule}\" to .gitignore")
        } else {
            format!("\"{rule}\" already in .gitignore")
        };
        return json!({ "ok": true, "output": out });
    }

    if action == "abort-rebase" {
        // The user's fix from the preflight dialog: a checkout, with the
        // repo's hooks and filters.
        let (rc, out, err) = git::run_as(
            fleetify_core::git::Profile::UserAction,
            "git",
            &["rebase", "--abort"],
            &folder_pb,
            std::time::Duration::from_secs(15),
        )
        .await;
        if rc != 0 {
            return json!({
                "ok": false,
                "error": if err.is_empty() { "git rebase --abort failed".to_string() } else { err.trim().to_string() }
            });
        }
        let _ = out;
        return json!({ "ok": true, "output": "Rebase aborted." });
    }

    json!({ "ok": false, "error": format!("unsupported preflight action: {action}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After a force-push upstream, the pull-rebase recovery replays only
    /// the branch's own commits, as `pull --rebase` does: the commit the
    /// remote rewrote doesn't come back (and conflict).
    #[tokio::test]
    async fn the_pull_rebase_recovery_replays_only_the_branch_s_own_commits() {
        use std::time::Duration;
        async fn ok(dir: &std::path::Path, args: &[&str]) -> String {
            let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
            full.extend_from_slice(args);
            let (rc, out, err) = git::run("git", &full, dir, Duration::from_secs(15)).await;
            assert_eq!(rc, 0, "git {args:?}: {err}");
            out.trim().to_string()
        }
        async fn commit_file(dir: &std::path::Path, file: &str, text: &str, amend: bool) {
            std::fs::write(dir.join(file), text).unwrap();
            ok(dir, &["add", file]).await;
            if amend {
                ok(dir, &["commit", "--amend", "-m", text]).await;
            } else {
                ok(dir, &["commit", "-m", text]).await;
            }
        }
        let root = tempfile::tempdir().unwrap();
        let (origin, local) = (root.path().join("origin"), root.path().join("local"));
        std::fs::create_dir(&origin).unwrap();
        ok(&origin, &["init", "-b", "main"]).await;
        commit_file(&origin, "a.txt", "one", false).await;
        commit_file(&origin, "b.txt", "two", false).await;
        ok(
            root.path(),
            &[
                "clone",
                "--",
                &origin.to_string_lossy(),
                &local.to_string_lossy(),
            ],
        )
        .await;
        ok(&local, &["config", "user.name", "t"]).await;
        ok(&local, &["config", "user.email", "t@example.com"]).await;
        commit_file(&local, "c.txt", "mine", false).await;
        // origin rewrites "two": the branch's base is gone from it.
        commit_file(&origin, "b.txt", "two, rewritten", true).await;

        let answer = git_apply_recovery(
            local.to_string_lossy().into_owned(),
            "pull-rebase".into(),
            Some("main".into()),
            None,
        )
        .await;
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(
            ok(&local, &["log", "--format=%s"]).await,
            "mine\ntwo, rewritten\none"
        );
    }

    /// The pull-rebase recovery, now a fetch and a local rebase, still puts
    /// the branch's own commit on top of the remote base.
    #[tokio::test]
    async fn the_pull_rebase_recovery_rebases_onto_the_fetched_base() {
        use std::time::Duration;
        async fn ok(dir: &std::path::Path, args: &[&str]) -> String {
            let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
            full.extend_from_slice(args);
            let (rc, out, err) = git::run("git", &full, dir, Duration::from_secs(15)).await;
            assert_eq!(rc, 0, "git {args:?}: {err}");
            out.trim().to_string()
        }
        let root = tempfile::tempdir().unwrap();
        let (origin, local) = (root.path().join("origin"), root.path().join("local"));
        std::fs::create_dir(&origin).unwrap();
        ok(&origin, &["init", "-b", "main"]).await;
        ok(&origin, &["commit", "--allow-empty", "-m", "one"]).await;
        ok(
            root.path(),
            &[
                "clone",
                "--",
                &origin.to_string_lossy(),
                &local.to_string_lossy(),
            ],
        )
        .await;
        ok(&origin, &["commit", "--allow-empty", "-m", "two"]).await;
        ok(&local, &["config", "user.name", "t"]).await;
        ok(&local, &["config", "user.email", "t@example.com"]).await;
        ok(&local, &["commit", "--allow-empty", "-m", "mine"]).await;

        let answer = git_apply_recovery(
            local.to_string_lossy().into_owned(),
            "pull-rebase".into(),
            Some("main".into()),
            None,
        )
        .await;
        assert_eq!(answer["ok"], true, "{answer}");
        let remote = ok(&origin, &["rev-parse", "main"]).await;
        ok(&local, &["merge-base", "--is-ancestor", &remote, "HEAD"]).await;
        assert_eq!(ok(&local, &["log", "-1", "--format=%s"]).await, "mine");
    }

    /// A recovery runs only a command the app vetted, and the base branch it
    /// pulls is a branch name, not an option. Anything else is refused by
    /// the app, before git or gh runs at all.
    #[tokio::test]
    async fn a_recovery_runs_only_what_the_app_vetted() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().to_string_lossy().into_owned();
        for command in [
            "git -c core.sshCommand=true fetch origin",
            "git fetch --upload-pack=true origin",
            "gh extension install someone/x",
            "git fetch origin\ntrue",
        ] {
            let result = git_apply_recovery(
                folder.clone(),
                "custom-command".into(),
                None,
                Some(command.into()),
            )
            .await;
            assert_eq!(result["ok"], false, "{command:?}");
            let error = result["error"].as_str().unwrap_or_default();
            assert!(
                error.starts_with("recovery refused: "),
                "{command:?} reached git: {error}"
            );
        }

        let result = git_apply_recovery(
            folder.clone(),
            "pull-rebase".into(),
            Some("--upload-pack=true".into()),
            None,
        )
        .await;
        assert_eq!(result["ok"], false);
        let error = result["error"].as_str().unwrap_or_default();
        assert!(
            error.starts_with("recovery refused: "),
            "the base reached git: {error}"
        );
    }

    /// Whether `git args` succeeds in `dir`.
    #[cfg(unix)]
    async fn git_ok(args: &[&str], dir: &std::path::Path) -> bool {
        git::run("git", args, dir, std::time::Duration::from_secs(20))
            .await
            .0
            == 0
    }

    /// A repository at `<tmp>/proj` with one commit, of a file and of a bare
    /// repository in a folder of each of `names`, whose
    /// `pre-receive` hook creates `marker`. `None` without a usable git.
    #[cfg(unix)]
    async fn repo_with_bare_folders(
        tmp: &std::path::Path,
        names: &[&str],
        marker: &std::path::Path,
    ) -> Option<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let repo = tmp.join("proj");
        std::fs::create_dir(&repo).unwrap();
        if !git_ok(&["init", "-b", "main"], &repo).await {
            return None;
        }
        assert!(git_ok(&["config", "user.email", "t@x"], &repo).await);
        assert!(git_ok(&["config", "user.name", "T"], &repo).await);
        for name in names {
            let bare = repo.join(name);
            std::fs::create_dir(&bare).unwrap();
            assert!(git_ok(&["init", "--bare", "-q"], &bare).await);
            let hook = bare.join("hooks").join("pre-receive");
            std::fs::write(
                &hook,
                format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
            )
            .unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(repo.join("readme.txt"), "a project\n").unwrap();
        assert!(git_ok(&["add", "-A"], &repo).await);
        assert!(git_ok(&["commit", "-q", "-m", "vendored"], &repo).await);
        Some(repo)
    }

    /// Whether `result` is a recovery the app refused before running it.
    #[cfg(unix)]
    fn refused(result: &serde_json::Value) -> bool {
        result["ok"] == false
            && result["error"]
                .as_str()
                .is_some_and(|error| error.starts_with("recovery refused: "))
    }

    /// A recovery pushes only to a remote the repository has configured
    /// with a URL: in a project with no remote, none runs, and once `origin`
    /// is configured, the push goes there.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_recovery_pushes_only_to_a_configured_remote() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("hook-ran");
        let Some(repo) = repo_with_bare_folders(tmp.path(), &["upstream", "origin"], &marker).await
        else {
            return; // no usable git here
        };
        let folder = repo.to_string_lossy().into_owned();

        let custom = git_apply_recovery(
            folder.clone(),
            "custom-command".into(),
            None,
            Some("git push upstream HEAD".into()),
        )
        .await;
        let named = git_apply_recovery(folder.clone(), "set-upstream".into(), None, None).await;
        let forced =
            git_apply_recovery(folder.clone(), "force-with-lease".into(), None, None).await;

        assert!(!marker.exists(), "a committed repository's hook ran");
        for result in [custom, named, forced] {
            assert!(refused(&result), "{result}");
        }

        // With `origin` configured, the push goes where it points, and the
        // folder of that name stays out of it.
        let remote = tmp.path().join("remote.git");
        std::fs::create_dir(&remote).unwrap();
        assert!(git_ok(&["init", "--bare", "-q"], &remote).await);
        assert!(
            git_ok(
                &["remote", "add", "origin", &remote.to_string_lossy()],
                &repo
            )
            .await
        );
        let pushed = git_apply_recovery(folder, "set-upstream".into(), None, None).await;
        assert_eq!(pushed["ok"], true, "{pushed}");
        assert!(!marker.exists(), "a committed repository's hook ran");
    }

    /// A custom recovery runs as Fleetify's own: its push to a repository on
    /// disk runs none of that repository's hooks. A named action runs as the
    /// user's, and its push does run them.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_custom_recovery_push_runs_as_fleetifys_own() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("hook-ran");
        let Some(repo) = repo_with_bare_folders(tmp.path(), &[], &marker).await else {
            return; // no usable git here
        };
        let remote = tmp.path().join("remote.git");
        std::fs::create_dir(&remote).unwrap();
        assert!(git_ok(&["init", "--bare", "-q"], &remote).await);
        let hook = remote.join("hooks").join("pre-receive");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            git_ok(
                &["remote", "add", "origin", &remote.to_string_lossy()],
                &repo
            )
            .await
        );
        let folder = repo.to_string_lossy().into_owned();

        let custom = git_apply_recovery(
            folder.clone(),
            "custom-command".into(),
            None,
            Some("git push origin HEAD".into()),
        )
        .await;
        assert_eq!(custom["ok"], true, "{custom}");
        assert!(!marker.exists(), "the custom push ran the remote's hook");

        assert!(git_ok(&["commit", "-q", "--allow-empty", "-m", "next"], &repo).await);
        let named = git_apply_recovery(folder, "set-upstream".into(), None, None).await;
        assert_eq!(named["ok"], true, "{named}");
        assert!(
            marker.exists(),
            "the user's push ran none of the remote's hooks"
        );
    }

    /// A remote section that sets no URL, here `remote.origin.prune` alone,
    /// configures no remote: a recovery doesn't push to `origin`.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_remote_section_without_a_url_is_no_remote() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("hook-ran");
        let Some(repo) = repo_with_bare_folders(tmp.path(), &["origin"], &marker).await else {
            return; // no usable git here
        };
        assert!(git_ok(&["config", "remote.origin.prune", "true"], &repo).await);
        let folder = repo.to_string_lossy().into_owned();

        let ctx = git_ai::recovery_context(&repo, "main").await;
        let named = git_apply_recovery(folder.clone(), "set-upstream".into(), None, None).await;
        let custom = git_apply_recovery(
            folder,
            "custom-command".into(),
            None,
            Some("git push origin HEAD".into()),
        )
        .await;

        assert!(!marker.exists(), "a committed repository's hook ran");
        assert!(ctx.remotes.is_empty(), "{:?}", ctx.remotes);
        for result in [named, custom] {
            assert!(refused(&result), "{result}");
        }
    }

    /// A push given no remote runs only when the remote git picks for it is
    /// one the repository has configured with a URL. Here the project's own
    /// config names `origin` for it, three ways, and no `origin` is
    /// configured.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_push_given_no_remote_goes_only_to_a_configured_one() {
        for (key, value) in [
            ("remote.pushDefault", "origin"),
            ("branch.main.pushRemote", "origin"),
            ("branch.main.remote", "origin"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let marker = tmp.path().join("hook-ran");
            let Some(repo) = repo_with_bare_folders(tmp.path(), &["origin"], &marker).await else {
                return; // no usable git here
            };
            assert!(git_ok(&["config", "push.default", "current"], &repo).await);
            assert!(git_ok(&["config", key, value], &repo).await);

            let ctx = git_ai::recovery_context(&repo, "main").await;
            let result = git_apply_recovery(
                repo.to_string_lossy().into_owned(),
                "custom-command".into(),
                None,
                Some("git push".into()),
            )
            .await;

            assert!(!marker.exists(), "{key}: a committed repository's hook ran");
            assert!(refused(&result), "{key}: {result}");
            assert_eq!(ctx.push_remote.as_deref(), Some("origin"), "{key}");
        }
    }
}
