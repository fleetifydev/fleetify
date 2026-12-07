//! Create PR through the gh CLI.

use super::*;

/// The gh CLI path of `create_pr`. Validates and
/// initialises the repo, carves the feature branch, auto-commits any
/// pending changes with an AI-generated message, ensures an `origin`
/// remote (creating a GitHub repo when missing), pushes, runs the AI
/// PR-summary fallback when body is empty, and finally invokes
/// `gh pr create`. Every step gets a trace line in the error message
/// and a tracing breadcrumb so the user can diagnose without log
/// spelunking. `attribution` gates the Fleetify commit trailer and PR footer.
// 9 args is two over the default 7; refactor to a struct is out of scope for this cleanup.
#[allow(clippy::too_many_arguments)]
pub async fn create_pr_via_gh(
    folder: &Path,
    title: &str,
    body: Option<&str>,
    base: Option<&str>,
    draft: bool,
    feature_branch: Option<&str>,
    tool: Option<&str>,
    attribution: bool,
    profile: GitProfile,
) -> Value {
    const HANDLER_VERSION: &str = "rust-v1-2026-05-20";
    if title.trim().is_empty() {
        return json!({
            "ok": false, "code": "NO_TITLE",
            "error": format!("[{HANDLER_VERSION}] title required")
        });
    }
    if !folder.exists() {
        return json!({
            "ok": false, "code": "NO_FOLDER",
            "error": format!("[{HANDLER_VERSION}] folder doesn't exist: {}", folder.display())
        });
    }

    let mut trace: Vec<String> = Vec::new();
    let mut note = |label: &str, ok: bool, detail: &str| {
        let line = trace_line(label, ok, detail);
        tracing::info!(target: "createPR/gh", "{line}");
        trace.push(line);
    };
    let step_fail = |label: &str, msg: &str, trace: &[String]| -> Value {
        pr_failure(HANDLER_VERSION, "GH_STEP_FAILED", label, msg, trace)
    };

    note("folder", true, &folder.display().to_string());

    if let Some(top) = enclosing_repo(folder).await {
        note("inside-repo", false, &top.display().to_string());
        return inside_repo_failure(folder, &top);
    }

    // 1. git init (if needed) + write .gitignore template.
    let owns_repo = folder.join(".git").exists();
    note(
        "owns-repo",
        true,
        if owns_repo {
            "yes"
        } else {
            "no — will git init"
        },
    );
    if !owns_repo {
        let (rc, out, err) = run(
            "git",
            &["init", "-b", "main"],
            folder,
            Duration::from_secs(15),
        )
        .await;
        note(
            "git init -b main",
            rc == 0,
            if rc == 0 { out.trim() } else { err.trim() },
        );
        if rc != 0 {
            // Fall back to legacy `git init` for older versions that
            // don't support -b.
            let (rc2, _, err2) = run("git", &["init"], folder, Duration::from_secs(15)).await;
            note("git init (legacy)", rc2 == 0, err2.trim());
            if rc2 != 0 {
                return step_fail("git init", err2.trim(), &trace);
            }
            // Force the default branch to "main" so subsequent steps
            // can assume that name.
            let (cur_rc, cur_out, _) = run(
                "git",
                &["symbolic-ref", "--short", "HEAD"],
                folder,
                Duration::from_secs(5),
            )
            .await;
            if cur_rc == 0 && cur_out.trim() != "main" {
                let _ = run(
                    "git",
                    &["branch", "-m", cur_out.trim(), "main"],
                    folder,
                    Duration::from_secs(5),
                )
                .await;
            }
        }
        let wrote = write_gitignore_if_missing(folder);
        note(
            ".gitignore",
            true,
            if wrote { "created" } else { "exists, skipped" },
        );
    }

    // 2. Seed git identity when missing.
    let (name_rc, name_out, _) = run(
        "git",
        &["config", "--get", "user.name"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    let (email_rc, email_out, _) = run(
        "git",
        &["config", "--get", "user.email"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    if name_rc != 0 || name_out.trim().is_empty() || email_rc != 0 || email_out.trim().is_empty() {
        let (ident_name, ident_email) = resolve_git_identity(folder).await;
        if name_rc != 0 || name_out.trim().is_empty() {
            let _ = run(
                "git",
                &["config", "user.name", &ident_name],
                folder,
                Duration::from_secs(5),
            )
            .await;
            note("seed user.name", true, &ident_name);
        }
        if email_rc != 0 || email_out.trim().is_empty() {
            let _ = run(
                "git",
                &["config", "user.email", &ident_email],
                folder,
                Duration::from_secs(5),
            )
            .await;
            note("seed user.email", true, &ident_email);
        }
    }

    // 3. Initial commit if HEAD doesn't exist.
    let (head_rc, _, _) = run(
        "git",
        &["rev-parse", "--verify", "HEAD"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    let had_head = head_rc == 0;
    note(
        "rev-parse HEAD",
        true,
        if had_head { "exists" } else { "missing" },
    );
    if !had_head {
        // Force HEAD onto refs/heads/main BEFORE the baseline commit.
        // Pre-existing `.git` folders inherit the user's
        // `init.defaultBranch` config — commonly `master` on older
        // installs — and our `git commit` would land the baseline on
        // that branch. `git push --all` then ships `master` to the
        // freshly created GitHub repo as the default branch, and
        // `gh pr create --base main` 404s with "Base ref must be a
        // branch". Re-pointing HEAD on an empty repo costs nothing
        // and makes the rest of the flow assume `main`, matching the
        // fresh-init branch we already pass to `git init -b main`.
        let (sr_rc, _, sr_err) = run(
            "git",
            &["symbolic-ref", "HEAD", "refs/heads/main"],
            folder,
            Duration::from_secs(5),
        )
        .await;
        note(
            "symbolic-ref HEAD → main",
            sr_rc == 0,
            if sr_rc == 0 { "ok" } else { sr_err.trim() },
        );
        if let Some(fb) = feature_branch {
            // Baseline on main carries ONLY the .gitignore so the PR diff is
            // the actual work, not gitignore noise. The feature branch (carved
            // next) then captures everything else. `--allow-empty` covers a
            // repo with no .gitignore to stage.
            let _ = run_as(
                profile,
                "git",
                &["add", ".gitignore"],
                folder,
                Duration::from_secs(10),
            )
            .await;
            let baseline_msg = with_fleetify_trailer("chore: initialize repository", attribution);
            let (rc, _, err) = run_as(
                profile,
                "git",
                &["commit", "--allow-empty", "-m", &baseline_msg],
                folder,
                Duration::from_secs(30),
            )
            .await;
            note("baseline commit (main)", rc == 0, err.trim());
            if rc != 0 {
                return step_fail("baseline commit", err.trim(), &trace);
            }
            let (rc, _, err) = run(
                "git",
                &["checkout", "-B", fb],
                folder,
                Duration::from_secs(10),
            )
            .await;
            note(&format!("checkout -B {fb}"), rc == 0, err.trim());
            if rc != 0 {
                return step_fail(&format!("checkout -B {fb}"), err.trim(), &trace);
            }
            // The work files stay UNCOMMITTED on the feature branch — the
            // auto-commit step below commits them with a conventional AI
            // message (so a fresh repo's first PR reads `feat: …` rather than a
            // static "Initial commit").
        } else {
            let (_, _, _) = run_as(
                profile,
                "git",
                &["add", "-A"],
                folder,
                Duration::from_secs(120),
            )
            .await;
            let init_msg = with_fleetify_trailer("Initial commit", attribution);
            let (rc, _, err) = run_as(
                profile,
                "git",
                &["commit", "--allow-empty", "-m", &init_msg],
                folder,
                Duration::from_secs(30),
            )
            .await;
            note("initial commit", rc == 0, err.trim());
            if rc != 0 {
                return step_fail("initial commit", err.trim(), &trace);
            }
        }
    } else if let Some(fb) = feature_branch {
        // Does a remote exist yet? Decides whether this is the repo's FIRST PR
        // (local-only history → re-baseline so the PR has a diff) or an
        // established repo (carve the feature branch off the current HEAD).
        let (origin_rc, _, _) = run(
            "git",
            &["remote", "get-url", "origin"],
            folder,
            Duration::from_secs(5),
        )
        .await;
        if origin_rc != 0 {
            // FIRST PR for a local-only repo. The work is committed on `main`
            // (or pending in the tree), so a branch carved off HEAD would equal
            // main → "No commits between". Re-baseline: `main` carries ONLY the
            // .gitignore; the feature branch then captures ALL the content as
            // the work. File CONTENT is preserved in the working tree — only the
            // purely-local commit history is rebuilt.
            let (rc, _, err) = run(
                "git",
                &["checkout", "--orphan", "__fleet_base__"],
                folder,
                Duration::from_secs(10),
            )
            .await;
            note("orphan base", rc == 0, err.trim());
            if rc != 0 {
                return step_fail("orphan base", err.trim(), &trace);
            }
            // Unstage everything the orphan carried over, then keep only the
            // .gitignore for the baseline commit on main.
            let _ = run(
                "git",
                &["rm", "-rf", "--cached", "."],
                folder,
                Duration::from_secs(60),
            )
            .await;
            let _ = run_as(
                profile,
                "git",
                &["add", ".gitignore"],
                folder,
                Duration::from_secs(10),
            )
            .await;
            let baseline_msg = with_fleetify_trailer("chore: initialize repository", attribution);
            let (rc, _, err) = run_as(
                profile,
                "git",
                &["commit", "--allow-empty", "-m", &baseline_msg],
                folder,
                Duration::from_secs(30),
            )
            .await;
            note("baseline commit (main)", rc == 0, err.trim());
            if rc != 0 {
                return step_fail("baseline commit", err.trim(), &trace);
            }
            // Force the baseline to become `main` (replacing the old local main).
            let (rc, _, err) = run(
                "git",
                &["branch", "-M", "main"],
                folder,
                Duration::from_secs(10),
            )
            .await;
            note("git branch -M main", rc == 0, err.trim());
            if rc != 0 {
                return step_fail("branch -M main", err.trim(), &trace);
            }
            // Carve the feature branch off the baseline; the work files are now
            // untracked → the auto-commit step below commits them.
            let (rc, _, err) = run(
                "git",
                &["checkout", "-b", fb],
                folder,
                Duration::from_secs(10),
            )
            .await;
            note(&format!("checkout -b {fb}"), rc == 0, err.trim());
            if rc != 0 {
                return step_fail(&format!("checkout -b {fb}"), err.trim(), &trace);
            }
        } else {
            // Established repo — carve off HEAD only when not already on it.
            let (rc, cur_out, _) = run(
                "git",
                &["rev-parse", "--abbrev-ref", "HEAD"],
                folder,
                Duration::from_secs(5),
            )
            .await;
            let cur = cur_out.trim().to_string();
            note("current branch", rc == 0, &cur);
            if rc == 0 && cur != fb {
                let (rc, _, err) = run(
                    "git",
                    &["checkout", "-B", fb],
                    folder,
                    Duration::from_secs(10),
                )
                .await;
                note(&format!("checkout -B {fb}"), rc == 0, err.trim());
                if rc != 0 {
                    return step_fail(&format!("checkout -B {fb}"), err.trim(), &trace);
                }
            }
        }
    }

    // 4. Auto-commit pending working-tree changes.
    //
    // Make sure Fleetify's own worktree dir is ignored FIRST. `git add -A`
    // below stages everything it can see, and in a repo that never had a
    // `.gitignore` that included `.fleetify-worktrees/<session id>` — an
    // embedded git repository — so the user's PR shipped a gitlink pointing at
    // a local path ("warning: adding embedded git repository"). The ignore has
    // to land on the MAIN checkout, which is where the dir lives: for a
    // worktree session `folder` is the worktree itself.
    let ignore_root = main_worktree_root(folder).await;
    fleetify_backend::services::worktree::ensure_worktrees_ignored(&ignore_root);

    let (_, dirty_out, _) = run(
        "git",
        &["status", "--porcelain"],
        folder,
        Duration::from_secs(10),
    )
    .await;
    let is_dirty = !dirty_out.trim().is_empty();
    if is_dirty {
        let n = dirty_out.lines().count();
        note("working tree dirty", true, &format!("{n} entries"));
        let (rc, _, err) = run_as(
            profile,
            "git",
            &["add", "-A"],
            folder,
            Duration::from_secs(120),
        )
        .await;
        note("git add -A (pre-push)", rc == 0, err.trim());
        if rc != 0 {
            return step_fail("git add", err.trim(), &trace);
        }
        // AI-generated commit message via shell::git_ai. Falls back to
        // a static description when claude/codex/gemini CLIs aren't
        // available — never blocks the PR on a missing CLI.
        let is_initial = !owns_repo && !had_head;
        let msg = match crate::shell::git_ai::generate_commit_message(
            folder.to_string_lossy().into_owned(),
            tool.map(String::from),
            is_initial,
        )
        .await
        .get("message")
        .and_then(|v| v.as_str())
        {
            Some(m) if !m.trim().is_empty() => m.to_string(),
            _ => "Working session updates".to_string(),
        };
        note("commit message", true, &msg);
        let commit_msg = with_fleetify_trailer(&msg, attribution);
        let (rc, _, err) = run_as(
            profile,
            "git",
            &["commit", "-m", &commit_msg],
            folder,
            Duration::from_secs(60),
        )
        .await;
        note("auto-commit", rc == 0, err.trim());
        if rc != 0 {
            return step_fail("auto-commit", err.trim(), &trace);
        }
    } else {
        note("working tree clean", true, "nothing to auto-commit");
    }

    // 4b. Bail BEFORE touching the remote when the feature branch has no
    // commits ahead of `main` — nothing to PR. Returning here avoids leaving a
    // freshly-created GitHub repo + a stuck `origin` behind on an empty diff.
    if let Some(fb) = feature_branch {
        let (rc, ahead, _) = run(
            "git",
            &["rev-list", "--count", &format!("main..{fb}")],
            folder,
            Duration::from_secs(10),
        )
        .await;
        if rc == 0 && ahead.trim() == "0" {
            note("no diff", false, "branch has no commits ahead of main");
            return json!({
                "ok": false,
                "code": "NO_DIFF",
                "error": "No changes to open a pull request — the session has no edits to commit. Make some changes first, then try again."
            });
        }
    }

    // 5. Ensure `origin` remote — create the GitHub repo on the fly
    //    when missing.
    let (probe_rc, probe_out, probe_err) = run(
        "git",
        &["remote", "get-url", "origin"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    let has_remote = probe_rc == 0 && !probe_out.trim().is_empty();
    // The trace line drops the credentials the origin URL can hold
    // (`trace_line`).
    note(
        "probe origin",
        has_remote,
        if has_remote {
            probe_out.trim()
        } else {
            probe_err.trim()
        },
    );
    if !has_remote {
        // Repo-level bootstrap (repo name + `gh repo create` + origin) must
        // target the MAIN checkout, never a linked worktree — a worktree's
        // `.git` is a file pointer that `gh repo create --source` rejects, and
        // its basename is a UUID, not the project name. Branch/commit/push
        // below stay on `folder` (the worktree); origin is shared via the
        // common `.git`, so the push from the worktree still works. No-op for
        // a normal checkout (bootstrap_dir == folder).
        let bootstrap_dir = main_worktree_root(folder).await;
        // Derive a repo name from the bootstrap-dir basename — clamp to a
        // safe charset + length.
        let basename = bootstrap_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("fleet-project");
        let mut repo_name: String = basename
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if repo_name.len() > 80 {
            repo_name.truncate(80);
        }
        if repo_name.is_empty() {
            repo_name = "fleet-project".into();
        }
        // Avoid colliding with a repo the user already owns: `gh repo view
        // <name>` returns rc==0 when it exists. Append -1, -2, … until free,
        // so a second "test_a" project opens "test_a-1" instead of failing on
        // (or silently reusing) the existing repo.
        {
            let base_name = repo_name.clone();
            let mut attempt = 0u32;
            loop {
                let (view_rc, _, _) =
                    gh_as(profile, &["repo", "view", &repo_name], &bootstrap_dir).await;
                if view_rc != 0 {
                    break; // doesn't exist → free to create
                }
                attempt += 1;
                if attempt > 30 {
                    break; // safety: let gh repo create surface any leftover collision
                }
                repo_name = format!("{base_name}-{attempt}");
            }
        }
        note("repo name", true, &repo_name);
        let (rc, out, err) = gh_as(
            profile,
            &[
                "repo",
                "create",
                &repo_name,
                "--source",
                ".",
                "--private",
                "--remote",
                "origin",
            ],
            &bootstrap_dir,
        )
        .await;
        note(
            "gh repo create",
            rc == 0,
            if rc == 0 { out.trim() } else { err.trim() },
        );
        if rc != 0 {
            return step_fail(
                "gh repo create",
                if err.trim().is_empty() {
                    "Couldn't create the GitHub repo automatically. Run `gh auth status` to verify you're signed in."
                } else {
                    err.trim()
                },
                &trace,
            );
        }
        let (rc, out, err) = run_as(
            profile,
            "git",
            &["push", "-u", "origin", "--all"],
            folder,
            Duration::from_secs(120),
        )
        .await;
        note(
            "push --all",
            rc == 0,
            if rc == 0 { out.trim() } else { err.trim() },
        );
        if rc != 0 {
            return step_fail("git push --all", err.trim(), &trace);
        }
    } else {
        let (rc, _, err) = run_network(
            profile,
            &["push", "-u", "origin", "HEAD"],
            folder,
            Duration::from_secs(60),
        )
        .await;
        note("push HEAD", rc == 0, err.trim());
        if rc != 0 {
            return step_fail("git push", err.trim(), &trace);
        }
        // A retry after a bootstrap whose first push failed finds origin set
        // up but empty, and GitHub refuses a PR into a base it doesn't have.
        // The base goes too, only when origin has none (`ls-remote` exits 2),
        // never over one: the lease with no value refuses the push if the
        // base appeared in the meantime.
        if let Some(b) = base.filter(|b| !b.is_empty()) {
            let local_ref = format!("refs/heads/{b}");
            let (rc_local, _, _) = run_as(
                profile,
                "git",
                &["rev-parse", "--verify", "--quiet", &local_ref],
                folder,
                Duration::from_secs(10),
            )
            .await;
            let (rc_ls, _, _) = if rc_local == 0 {
                run_network(
                    profile,
                    &["ls-remote", "--exit-code", "--heads", "origin", &local_ref],
                    folder,
                    Duration::from_secs(30),
                )
                .await
            } else {
                (0, String::new(), String::new())
            };
            if rc_ls == 2 {
                let lease = format!("--force-with-lease={local_ref}:");
                let refspec = format!("{local_ref}:{local_ref}");
                let (rc, _, err) = run_network(
                    profile,
                    &["push", &lease, "origin", &refspec],
                    folder,
                    Duration::from_secs(60),
                )
                .await;
                note("push base", rc == 0, err.trim());
            }
        }
    }

    // 5b. Upfront PR existence probe. `gh pr view --json number,url,state`
    // resolves the PR for the current branch — if one exists and is
    // open, we skip the 12-25s AI summary + the noisy "FAIL · gh pr
    // create" recovery branch and return `existed:true` straight away.
    // The renderer's optimistic Merge flip handles the rest.
    {
        let (rc_view, out_view, _) = gh_as(
            profile,
            &["pr", "view", "--json", "number,url,state"],
            folder,
        )
        .await;
        if rc_view == 0 {
            if let Ok(v) = serde_json::from_str::<Value>(out_view.trim()) {
                let num = v.get("number").and_then(|x| x.as_i64());
                let state = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
                let url = v
                    .get("url")
                    .and_then(|x| x.as_str())
                    .map(String::from)
                    .unwrap_or_default();
                if let Some(n) = num {
                    if state.eq_ignore_ascii_case("OPEN") {
                        note(
                            "existed PR (pre-check)",
                            true,
                            &format!("#{n} — already open, skipping create"),
                        );
                        return json!({
                            "ok": true, "prNumber": n, "prUrl": url, "existed": true
                        });
                    }
                }
            }
        }
    }

    // 6. AI-generate PR title/body when body is empty.
    let mut final_title = title.to_string();
    let mut final_body = body.unwrap_or("").to_string();
    if final_body.is_empty() && tool.is_some() {
        let summary = crate::shell::git_ai::generate_pr_summary(
            folder.to_string_lossy().into_owned(),
            base.map(String::from),
            tool.map(String::from),
        )
        .await;
        if summary.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(t) = summary.get("title").and_then(|v| v.as_str()) {
                if !t.is_empty() {
                    final_title = t.to_string();
                }
            }
            if let Some(b) = summary.get("body").and_then(|v| v.as_str()) {
                if !b.is_empty() {
                    final_body = b.to_string();
                }
            }
            note(
                "ai PR summary",
                true,
                &format!(
                    "title={}c body={}c",
                    final_title.chars().count(),
                    final_body.chars().count()
                ),
            );
        } else {
            note(
                "ai PR summary",
                false,
                summary
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown"),
            );
        }
    }

    let body_with_footer = with_fleetify_footer(&final_body, attribution);

    // 7. gh pr create.
    let mut args: Vec<String> = vec![
        "pr".into(),
        "create".into(),
        "--title".into(),
        final_title.clone(),
        "--body".into(),
        body_with_footer.clone(),
    ];
    if let Some(b) = base {
        args.push("--base".into());
        args.push(b.into());
    }
    if draft {
        args.push("--draft".into());
    }
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let (rc, out, err) = gh_as(profile, &argv, folder).await;
    note(
        "gh pr create",
        rc == 0,
        if rc == 0 { out.trim() } else { err.trim() },
    );
    if rc != 0 {
        // Parse a "PR already exists" hint out of stderr.
        let combined = format!("{err}\n{out}");
        if let Some(cap) = combined.find("/pull/") {
            let after = &combined[cap..];
            let end = after
                .find(|c: char| !c.is_ascii_digit() && c != '/' && c != 'l' && c != 'u' && c != 'p')
                .unwrap_or(after.len());
            let pr_path = &after[..end];
            if let Some(num_str) = pr_path.strip_prefix("/pull/") {
                let num_str: String = num_str.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(num) = num_str.parse::<i64>() {
                    // Find the full URL containing this segment.
                    let url = combined
                        .lines()
                        .find_map(|l| {
                            if l.contains(&format!("/pull/{num}")) {
                                Some(l.trim().to_string())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_default();
                    // Tag the trace so the recovery is visible — the
                    // "FAIL · gh pr create" line above made this case
                    // look broken even when the renderer ultimately
                    // flips to Merge.
                    note(
                        "existed PR",
                        true,
                        &format!("#{num} — already open, recovered"),
                    );
                    return json!({
                        "ok": true, "prNumber": num, "prUrl": url, "existed": true
                    });
                }
            }
        }
        // No diff between head and base — GitHub refuses an empty PR. Map the
        // raw GraphQL "No commits between …" error to a clear, actionable one.
        if combined.contains("No commits between") {
            note("no diff", false, "branch has no commits ahead of base");
            return json!({
                "ok": false,
                "code": "NO_DIFF",
                "error": "No changes to open a pull request — this branch has no commits ahead of the base. Make some edits in the session (or commit pending changes), then try again."
            });
        }
        return pr_failure(
            HANDLER_VERSION,
            "GH_FAILED",
            "gh pr create",
            if err.trim().is_empty() {
                "gh pr create failed"
            } else {
                err.trim()
            },
            &trace,
        );
    }
    let url = out
        .lines()
        .last()
        .map(str::trim)
        .filter(|s| s.starts_with("http"))
        .unwrap_or("")
        .to_string();
    let pr_number = parse_pr_number(&url);
    json!({ "ok": true, "prNumber": pr_number, "prUrl": url })
}
