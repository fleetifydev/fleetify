//! Runs what [`super::recovery`] plans, and the fixes the preflight dialog
//! offers.

use super::*;

/// Runs the recovery the user picked for a failed git step: one of
/// [`RECOVERY_ACTIONS`], or a command text the app vets first. Behind the
/// `git_apply_recovery` command.
pub async fn apply_recovery(
    folder: String,
    action: String,
    base_branch: Option<String>,
    command: Option<String>,
) -> Value {
    let folder_pb = PathBuf::from(&folder);
    let base = base_branch.unwrap_or_else(|| "main".to_string());

    if !RECOVERY_ACTIONS.iter().any(|a| *a == action) || action == "manual" {
        return json!({ "ok": false, "error": format!("unsupported recovery action: {action}") });
    }

    // What reaches git or gh is only what the app planned: a named action's
    // own command, which needs an `origin` remote and a base branch that is
    // a branch name, or a custom command in one of the forms
    // `vet_recovery_command` knows, with remotes the repository has.
    let ctx = recovery_context(&folder_pb, &base).await;
    let planned = match plan_recovery(&action, &base, command.as_deref(), &ctx) {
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
    let timeout = Duration::from_secs(30);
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
            // A form `vet_recovery_command` knows, with remotes the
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

/// Applies a fix the preflight dialog offers. Behind the
/// `git_apply_preflight_fix` command.
pub async fn apply_preflight_fix(folder: String, action: String, data: Option<Value>) -> Value {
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
            Duration::from_secs(15),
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
            Duration::from_secs(15),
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
mod tests;
