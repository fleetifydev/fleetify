//! Pull requests after they exist: open in the browser, list, checks, ready,
//! merge, and deleting the remote branch.

use super::*;

/// Browser target for "Open PR": the exact `/pull/<n>` page when the
/// caller knows the PR number, the repo's `/pulls` list as the last
/// resort (no PR exists yet, or resolution failed). Built without the
/// credentials an origin remote can hold (`https://user:token@…`): the page
/// is opened in the browser and handed back to the renderer.
pub(super) fn pr_page_url(repo_url: &str, pr_number: Option<i64>) -> String {
    let repo_url = without_credentials(repo_url);
    match pr_number {
        Some(n) => format!("{repo_url}/pull/{n}"),
        None => format!("{repo_url}/pulls"),
    }
}

pub async fn open_pr(folder: &Path, pr_number: Option<i64>) -> Value {
    let (rc, remote, _) = git(&["remote", "get-url", "origin"], folder).await;
    if rc != 0 {
        return json!({ "ok": false, "error": "no origin remote" });
    }
    let mut url = ssh_to_https(remote.trim());
    if let Some(stripped) = url.strip_suffix(".git") {
        url = stripped.to_string();
    }
    // Callers that know the PR number (BranchStrip's Open buttons, the
    // PR dialog) land on the exact /pull/<n> page. Number-less callers
    // (Cmd+Shift+G shortcut, legacy paths) get one `gh pr view` attempt
    // to resolve the current branch's PR before the /pulls fallback.
    let target = if pr_number.is_some() {
        pr_page_url(&url, pr_number)
    } else {
        let (grc, gout, _) = gh(&["pr", "view", "--json", "url", "-q", ".url"], folder).await;
        let resolved = gout.trim();
        if grc == 0 && resolved.starts_with("http") {
            resolved.to_string()
        } else {
            pr_page_url(&url, None)
        }
    };
    open_pr_page(target)
}

/// Opens the PR page at `target` in the browser. It is built from the
/// repository's remote URL or from `gh` output, so the repository controls
/// it: `open_external` refuses anything but a clean web link.
pub(super) fn open_pr_page(target: String) -> Value {
    match fleetify_backend::open_external::open_url(&target) {
        Ok(()) => json!({ "ok": true, "url": target }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

/// Build the `gh pr list` argv for the repo-wide OPEN-PR store (`pr-store.ts` —
/// the Merge-box cross-PR switcher + branch-picker badges). State is **open**,
/// NOT `all`: the store only ever DISPLAYS open PRs (`openPrs`), and `--state
/// all` spends the `--limit` budget on closed/merged PRs first (gh sorts
/// newest-created first), so in a repo with a long PR history the older OPEN
/// PRs fall outside the newest-N window and silently never reach the switcher
/// (e.g. with 200+ total PRs and `--limit 100`, open PR #2 is dropped). Mirrors
/// the REST path's `state=open` (`github_pr::build_list_prs_request`).
pub(super) fn list_prs_argv(limit_str: &str) -> Vec<&str> {
    vec![
        "pr",
        "list",
        "--state",
        "open",
        "--limit",
        limit_str,
        "--json",
        "number,state,headRefName,isDraft,mergeable",
    ]
}

/// `gh pr list --state open --limit N`. Feeds the repo-wide open-PR store so the
/// Merge-box switcher + branch-picker badges see EVERY open PR, not just the
/// newest N across all states (which silently dropped older open PRs).
pub async fn list_prs(folder: &Path, limit: u32) -> Value {
    let limit_str = limit.to_string();
    let argv = list_prs_argv(&limit_str);
    let (rc, out, err) = gh(&argv, folder).await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    match serde_json::from_str::<Value>(out.trim()) {
        Ok(v) => json!({ "ok": true, "prs": v }),
        Err(e) => json!({ "ok": false, "error": format!("parse: {e}") }),
    }
}

/// `--json` field set for `gh pr view` in [`get_pr_status`].
///
/// Every entry MUST be a valid `gh pr view --json` field name. The issue-comment
/// field is `comments` (an array) — NOT `commentsCount`, which is a
/// renderer-OUTPUT name only. Requesting `commentsCount` makes `gh pr view`
/// exit non-zero with `Unknown JSON field: "commentsCount"`, so EVERY status
/// poll returned `ok:false` and the BranchStrip's Merge button stayed pinned on
/// "Loading PR status…" for anyone on the gh-CLI auth path (the REST/OAuth path
/// was unaffected). The count is derived from `comments.len()` in the mapping
/// below. Keep this in sync with `map_pr_status` (REST) which sources the count
/// from the pull object's numeric `comments`.
pub(super) const PR_VIEW_FIELDS: &str =
    "number,url,state,mergeable,mergeStateStatus,isDraft,baseRefName,headRefName,\
                              statusCheckRollup,comments,title,additions,deletions";

/// Strip a trailing `?query` / `#fragment` from a URL path segment.
fn trim_id_segment(s: &str) -> &str {
    s.split(['?', '#']).next().unwrap_or(s)
}

/// Parse a GitHub Actions check details URL of the shape
/// `…/actions/runs/<run_id>/job/<job_id>` into `(run_id, job_id)`. Any URL that
/// doesn't match (legacy commit statuses, third-party CI targets, malformed) →
/// `(None, None)` — such checks aren't rerunnable via the Actions API.
pub(crate) fn parse_actions_run_job(url: &str) -> (Option<u64>, Option<u64>) {
    const MARKER: &str = "/actions/runs/";
    let Some(idx) = url.find(MARKER) else {
        return (None, None);
    };
    let mut parts = url[idx + MARKER.len()..].split('/');
    let run_id = parts
        .next()
        .and_then(|s| trim_id_segment(s).parse::<u64>().ok());
    let job_id = match parts.next() {
        Some("job") | Some("jobs") => parts
            .next()
            .and_then(|s| trim_id_segment(s).parse::<u64>().ok()),
        _ => None,
    };
    (run_id, job_id)
}

/// Order-preserving u64 de-dupe (coalesces per-job run ids before the bulk
/// `rerun-failed-jobs` fan-out).
pub(crate) fn dedupe_ids(ids: &[u64]) -> Vec<u64> {
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Classify a `gh api` re-run failure into our `{ok:false,code}` shape.
pub(super) fn gh_rerun_err(err: &str) -> Value {
    let lo = err.to_lowercase();
    if lo.contains("403") || lo.contains("forbidden") || lo.contains("not accessible") {
        json!({ "ok": false, "code": "ACTIONS_FORBIDDEN",
                "error": "GitHub denied the re-run (insufficient Actions permissions)." })
    } else if lo.contains("404") || lo.contains("not found") {
        json!({ "ok": false, "code": "NOT_FOUND",
                "error": "Workflow run or job not found — it may have expired." })
    } else {
        json!({ "ok": false, "code": "GH", "error": err.trim() })
    }
}

/// gh path: re-run one failed Actions job. `gh api` fills {owner}/{repo} from
/// the repo at `folder`.
pub async fn rerun_check_job(folder: &Path, job_id: u64) -> Value {
    let path = format!("repos/{{owner}}/{{repo}}/actions/jobs/{job_id}/rerun");
    let (rc, _out, err) = gh(&["api", "-X", "POST", path.as_str()], folder).await;
    if rc == 0 {
        json!({ "ok": true, "rerun": 1 })
    } else {
        gh_rerun_err(&err)
    }
}

/// gh path: re-run the failed jobs of each distinct workflow run.
pub async fn rerun_failed_checks(folder: &Path, run_ids: &[u64]) -> Value {
    let mut ok = 0u32;
    let mut last_err: Option<Value> = None;
    for run_id in dedupe_ids(run_ids) {
        let path = format!("repos/{{owner}}/{{repo}}/actions/runs/{run_id}/rerun-failed-jobs");
        let (rc, _out, err) = gh(&["api", "-X", "POST", path.as_str()], folder).await;
        if rc == 0 {
            ok += 1;
        } else {
            last_err = Some(gh_rerun_err(&err));
        }
    }
    if ok > 0 {
        json!({ "ok": true, "rerun": ok })
    } else {
        last_err.unwrap_or_else(
            || json!({ "ok": false, "code": "NO_RUNS", "error": "no rerunnable workflow runs" }),
        )
    }
}

/// Normalize a checks array — gh's `statusCheckRollup` OR REST's `check_runs` —
/// into the renderer's `checks` object: aggregate counts plus a per-check
/// `runs[]` (`{name,status,conclusion,bucket,url}`) that drives the CI ring +
/// details popover. One pass handles three item shapes:
///   • gh CheckRun      — name / status / conclusion / detailsUrl
///   • gh StatusContext  — context / state / targetUrl  (`__typename == "StatusContext"`)
///   • REST check_run   — name / status / conclusion / html_url
/// `bucket` ∈ {passing, failing, pending} is the icon/ring-color driver and the
/// source of the counts (so the ring + popover never disagree).
pub(crate) fn normalize_check_runs(items: &[Value]) -> Value {
    let (mut passing, mut failing, mut pending) = (0u32, 0u32, 0u32);
    let mut runs = Vec::with_capacity(items.len());
    for c in items {
        let is_status_ctx = c.get("__typename").and_then(|v| v.as_str()) == Some("StatusContext");
        let name = c
            .get("name")
            .and_then(|v| v.as_str())
            .or_else(|| c.get("context").and_then(|v| v.as_str()))
            .unwrap_or("check")
            .to_string();
        let url = c
            .get("detailsUrl")
            .and_then(|v| v.as_str())
            .or_else(|| c.get("targetUrl").and_then(|v| v.as_str()))
            .or_else(|| c.get("html_url").and_then(|v| v.as_str()))
            .map(str::to_string);
        let (bucket, status, conclusion): (&str, String, Option<String>) = if is_status_ctx {
            let state = c
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_uppercase();
            let bucket = match state.as_str() {
                "SUCCESS" => "passing",
                "FAILURE" | "ERROR" => "failing",
                _ => "pending", // PENDING / EXPECTED
            };
            (bucket, "COMPLETED".to_string(), Some(state))
        } else {
            let status = c
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_uppercase();
            let concl = c
                .get("conclusion")
                .and_then(|v| v.as_str())
                .map(|s| s.to_uppercase());
            // Bucket by conclusion: it is only set once a run completes, so its
            // presence means "done" regardless of the `status` string (gh sends
            // status+conclusion; the renderer/tests may send conclusion alone).
            // No conclusion yet ⇒ still pending (queued / in_progress).
            let bucket = match concl.as_deref() {
                Some("SUCCESS") | Some("NEUTRAL") | Some("SKIPPED") => "passing",
                Some("FAILURE")
                | Some("TIMED_OUT")
                | Some("CANCELLED")
                | Some("STARTUP_FAILURE")
                | Some("ACTION_REQUIRED") => "failing",
                _ => "pending",
            };
            (bucket, status, concl)
        };
        let (run_id, job_id) = match url.as_deref() {
            Some(u) => parse_actions_run_job(u),
            None => (None, None),
        };
        let rerunnable = job_id.is_some();
        match bucket {
            "passing" => passing += 1,
            "failing" => failing += 1,
            _ => pending += 1,
        }
        runs.push(json!({
            "name": name,
            "status": status,
            "conclusion": conclusion,
            "bucket": bucket,
            "url": url,
            "runId": run_id,
            "jobId": job_id,
            "rerunnable": rerunnable,
        }));
    }
    json!({
        "passing": passing,
        "failing": failing,
        "pending": pending,
        "total": items.len(),
        "runs": runs,
    })
}

pub async fn get_pr_status(folder: &Path, pr_number: Option<u64>) -> Value {
    // `gh pr view <n>` is deterministic when we already know the
    // number. `gh pr view` WITHOUT a number relies on gh's branch
    // resolution / default-repo heuristic and was observed to be
    // flaky in this app's workflow — sometimes returning empty even
    // when a PR clearly exists for the current branch. The poll's
    // null path then overwrote the BranchStrip's pr state and the
    // strip flickered Create PR ↔ Merge every 15s.
    //
    // For the no-number case we switch to `gh pr list --head <branch>`
    // which filters by head ref explicitly. That's deterministic and
    // doesn't depend on gh's default-repo config. We pick the open
    // PR (preferring OPEN > MERGED > CLOSED) and re-fetch its full
    // shape via `gh pr view <number>` so the renderer still gets the
    // same `checks` summary.
    let field_set = PR_VIEW_FIELDS;
    let resolved_number: Option<u64> = match pr_number {
        Some(n) => Some(n),
        None => {
            let Some(branch) = current_branch_str(folder).await else {
                return json!({ "ok": false, "error": "no current branch" });
            };
            let (rc_l, out_l, err_l) = gh(
                &[
                    "pr",
                    "list",
                    "--head",
                    &branch,
                    "--state",
                    "all",
                    "--limit",
                    "10",
                    "--json",
                    "number,state",
                ],
                folder,
            )
            .await;
            if rc_l != 0 {
                // gh failed — could be transient (network, rate limit,
                // default-repo not set, etc.). Report as a real error so
                // the renderer can hold the current pr state instead of
                // mistakenly clearing it. Earlier this returned
                // `ok:true, pr:null` which the poll treated as "PR was
                // deleted" → Create PR/Merge flicker every 15s.
                return json!({
                    "ok": false,
                    "error": format!("gh pr list --head failed: {}", err_l.trim()),
                });
            }
            let arr: Value = serde_json::from_str(out_l.trim()).unwrap_or(Value::Null);
            let prs = arr.as_array().cloned().unwrap_or_default();
            if prs.is_empty() {
                // gh succeeded AND returned an empty list — branch
                // genuinely has no PR. Safe to clear pr state.
                return json!({ "ok": true, "pr": Value::Null });
            }
            // Prefer OPEN; fall back to whatever's freshest in the list
            // (gh returns newest first).
            prs.iter()
                .find(|p| {
                    p.get("state")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("OPEN"))
                })
                .or_else(|| prs.first())
                .and_then(|p| p.get("number").and_then(|v| v.as_u64()))
        }
    };
    let Some(n) = resolved_number else {
        return json!({ "ok": true, "pr": Value::Null });
    };
    let n_str = n.to_string();
    let argv: Vec<&str> = vec!["pr", "view", &n_str, "--json", field_set];
    let (rc, out, err) = gh(&argv, folder).await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    let raw: Value = match serde_json::from_str(out.trim()) {
        Ok(v) => v,
        Err(e) => return json!({ "ok": false, "error": format!("parse: {e}") }),
    };
    let Some(number) = raw.get("number").and_then(|v| v.as_i64()) else {
        return json!({ "ok": false, "error": "missing pr.number" });
    };

    // statusCheckRollup → counts + per-check runs[] (CI ring + popover).
    // mergeStateStatus carries GitHub's branch-protection-aware merge state
    // (BLOCKED/BEHIND/CLEAN/UNSTABLE/…) so the Merge gate reflects TRUE
    // mergeability, not just our own check counts.
    let rollup: &[Value] = raw
        .get("statusCheckRollup")
        .and_then(|v| v.as_array())
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let checks = normalize_check_runs(rollup);

    let pr = json!({
        "number": number,
        "url": raw.get("url"),
        "state": raw.get("state"),
        "mergeable": raw.get("mergeable"),
        "mergeStateStatus": raw.get("mergeStateStatus"),
        "isDraft": raw.get("isDraft").and_then(|v| v.as_bool()).unwrap_or(false),
        "baseRefName": raw.get("baseRefName"),
        "headRefName": raw.get("headRefName"),
        "checks": checks,
        "commentsCount": raw.get("comments").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0),
        // the session's details panel shows the PR as GitHub names it, and its size
        "title": raw.get("title"),
        "additions": raw.get("additions"),
        "deletions": raw.get("deletions"),
    });
    json!({ "ok": true, "pr": pr })
}

/// `gh pr ready <number>` — flips a draft PR to "ready for review".
/// Used by the BranchStrip's Merge handler so a single click can
/// undraft + squash-merge in sequence.
///
/// Idempotent: `gh` exits non-zero when the PR is already ready, so we
/// treat that stderr ("already ... ready for review") as success.
/// Lets `onMerge` call this unconditionally without caring whether
/// the local `pr.isDraft` flag is fresh or stale.
pub async fn pr_ready(folder: &Path, pr_number: u64) -> Value {
    let n = pr_number.to_string();
    let (rc, _o, err) = gh(&["pr", "ready", &n], folder).await;
    if rc == 0 {
        tracing::info!(target: "merge/gh", "ok · gh pr ready · #{n}");
        return json!({ "ok": true });
    }
    let e = err.trim();
    let lower = e.to_lowercase();
    if lower.contains("ready for review") || lower.contains("already") {
        tracing::info!(target: "merge/gh", "ok · gh pr ready · #{n} (already ready)");
        return json!({ "ok": true, "noop": true });
    }
    tracing::info!(target: "merge/gh", "FAIL · gh pr ready · #{n} · {e}");
    json!({ "ok": false, "error": e })
}

pub async fn merge_pr(folder: &Path, pr_number: u64, method: &str) -> Value {
    let flag = match method {
        "rebase" => "--rebase",
        "squash" => "--squash",
        _ => "--merge",
    };
    let n = pr_number.to_string();
    let worktree = is_linked_worktree(folder);
    let mut args: Vec<&str> = vec!["pr", "merge", n.as_str(), flag];
    if !worktree {
        args.push("--delete-branch");
    }
    tracing::info!(
        target: "merge/gh",
        "ok · merge · #{n} {flag}{}",
        if worktree {
            " (worktree → no --delete-branch; next-round cleans up)"
        } else {
            " --delete-branch"
        }
    );
    // The user's Merge: gh's local checkout of the base and branch delete
    // run with the repo's hooks and filters, as in a terminal.
    let (rc, _o, err) = gh_as(GitProfile::UserAction, &args, folder).await;
    if rc == 0 {
        tracing::info!(target: "merge/gh", "ok · gh pr merge · merged #{n}");
        json!({ "ok": true })
    } else {
        tracing::info!(target: "merge/gh", "FAIL · gh pr merge · {}", err.trim());
        json!({ "ok": false, "error": err.trim() })
    }
}

/// Merges the PR on GitHub and touches nothing else: no checkout here, and
/// its branch stays, there and here. For a caller that cleans up itself.
pub async fn merge_pr_only(folder: &Path, pr_number: u64, method: &str) -> Value {
    let flag = match method {
        "rebase" => "--rebase",
        "squash" => "--squash",
        _ => "--merge",
    };
    let n = pr_number.to_string();
    let (rc, _o, err) = gh(&["pr", "merge", &n, flag], folder).await;
    if rc == 0 {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// True when a remote-branch delete failed only because the ref was already
/// gone — the desired end state, so treat it as success (idempotent).
pub fn remote_delete_is_noop(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    s.contains("remote ref does not exist") || s.contains("couldn't find remote ref")
}

/// Delete a remote branch for gh / credential-helper users. Plain `git push
/// origin --delete` (gh configures git's credential helper at `gh auth
/// login`). Idempotent: an already-deleted ref is success.
pub async fn delete_remote_branch_gh(folder: &Path, branch: &str) -> Value {
    if branch.trim().is_empty() {
        return json!({ "ok": true, "noop": true });
    }
    if let Some(bad) = bad_branch_name(branch) {
        return bad;
    }
    let (rc, _o, err) = run_network(
        GitProfile::Fleetify,
        &["push", "--delete", "--end-of-options", "origin", branch],
        folder,
        Duration::from_secs(8),
    )
    .await;
    if rc == 0 || remote_delete_is_noop(&err) {
        json!({ "ok": true })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// `https://github.com/foo/bar/pull/42` → Some(42); anything else → None.
pub(super) fn parse_pr_number(url: &str) -> Option<u64> {
    url.rsplit_once("/pull/")
        .and_then(|(_, rest)| rest.split('/').next())
        .and_then(|n| n.parse::<u64>().ok())
}
