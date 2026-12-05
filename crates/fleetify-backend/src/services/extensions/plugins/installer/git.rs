//! Cloning a plugin's repository.

use super::*;

pub(super) struct RunOutput {
    pub(super) ok: bool,
    #[allow(dead_code)]
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// `git clone --depth 1 --single-branch -- <repo_url> <dest>`, run so it
/// can't hang or outlive its timeout: the update sweep runs it unattended.
/// No terminal prompt (a private or deleted repo fails instead of waiting
/// on a credential question; the system credential helper still serves
/// private repos), and the clone is killed when its 90 s are up, rather
/// than writing on into a staging dir the caller has already removed. The
/// URL follows `--`, and the destination goes in as a path, not a string.
pub(super) async fn clone_shallow(repo_url: &str, dest: &std::path::Path) -> RunOutput {
    let cmd = fleetify_core::git::tokio_command(
        None,
        &["clone", "--depth", "1", "--single-branch", "--"],
    )
    .await;
    let mut cmd = match cmd {
        Ok(cmd) => cmd,
        Err(e) => {
            return RunOutput {
                ok: false,
                stdout: String::new(),
                stderr: e.to_string(),
            }
        }
    };
    cmd.arg(repo_url)
        .arg(dest)
        .stdin(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(90), cmd.output()).await {
        Ok(Ok(o)) => RunOutput {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Ok(Err(e)) => RunOutput {
            ok: false,
            stdout: String::new(),
            stderr: e.to_string(),
        },
        Err(_) => RunOutput {
            ok: false,
            stdout: String::new(),
            stderr: "git clone timed out".into(),
        },
    }
}
