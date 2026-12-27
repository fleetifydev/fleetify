//! Running git and gh: Fleetify's own calls, the user's actions, network
//! calls with the clone token, and the child environment they get.

use super::*;

/// Run `git` or `gh` and return (exit_code, stdout, stderr).
/// 8s default timeout.
///
/// Git runs as `fleetify_core::git` builds Fleetify's own calls, and `gh`,
/// which runs git itself, gets the same settings in its environment: neither
/// runs a command the folder's git config names (an fsmonitor, a hook, a
/// filter, an external diff, an ssh command…). The actions the user starts
/// go through [`run_as`] with [`GitProfile::UserAction`] instead.
pub async fn run(bin: &str, args: &[&str], cwd: &Path, timeout: Duration) -> (i32, String, String) {
    run_as(GitProfile::Fleetify, bin, args, cwd, timeout).await
}

/// [`run`], with `profile` for a git program, and for the git a `gh` runs.
///
/// [`GitProfile::UserAction`] is for what the user clicks: Commit & push,
/// Pull, Sync (and the one their Merge leads to), a checkout they pick,
/// Merge's local cleanup, Create PR's commits, pushes and gh calls when they
/// start it ([`pr_profile`]), the pull and push recovery actions, and the
/// preflight dialog's rebase abort. Everything Fleetify does on its own
/// stays [`GitProfile::Fleetify`]: the git card's reads and the
/// refresh-on-focus `fetch_base`, carving the next round, the PR the strip
/// opens on its own, the snapshot before a delete, setting up a repo, the
/// remote branch delete after a merge, and a custom recovery command.
pub(crate) async fn run_as(
    profile: GitProfile,
    bin: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
) -> (i32, String, String) {
    run_with_auth(profile, bin, args, cwd, timeout, None).await
}

/// [`run_as`] for a git call that goes to the network (a fetch or a push) in
/// `folder`, with the `profile` its caller would use. In a clone Fleetify
/// manages that passes the clone service's checks (`clone::clone_auth`), git
/// also gets the linked GitHub token through its environment, as the clone
/// service's own fetch does: in no URL, on no command line, and gone from
/// the output. When the checks keep the token home and git then fails to
/// sign in, the error says why. Anywhere else git uses the user's own
/// credentials, as before.
pub(crate) async fn run_network(
    profile: GitProfile,
    args: &[&str],
    folder: &Path,
    timeout: Duration,
) -> (i32, String, String) {
    match network_auth(folder).await {
        Ok(auth) => run_with_auth(profile, "git", args, folder, timeout, auth.as_ref()).await,
        Err(withheld) => {
            let (rc, out, err) = run_with_auth(profile, "git", args, folder, timeout, None).await;
            let err = if rc != 0 && clone::is_auth_failure(&err) {
                format!("{}\n{}", err.trim_end(), withheld.hint())
            } else {
                err
            };
            (rc, out, err)
        }
    }
}

/// The token for a network call in `folder` (`clone::clone_auth`). A test
/// can stand one in for the calls on its own thread instead ([`TEST_AUTH`]):
/// only a clone of a real `https://github.com/` repository gets one.
async fn network_auth(folder: &Path) -> Result<Option<CloneAuth>, clone::Withheld> {
    #[cfg(test)]
    if let Some(test) = TEST_AUTH.with(|t| t.borrow().clone()) {
        return test.map(|(token, url)| Some(CloneAuth::for_tests(&token, &url)));
    }
    clone::clone_auth(folder).await
}

#[cfg(test)]
thread_local! {
    /// What [`network_auth`] answers for the network calls a test makes on
    /// this thread, when set: the token and the URL it is for, or why it
    /// stays home.
    pub(super) static TEST_AUTH: std::cell::RefCell<Option<Result<(String, String), clone::Withheld>>> =
        const { std::cell::RefCell::new(None) };
}

/// [`run_as`], and with `auth`, git gets the token through its environment
/// and the output loses it.
pub(super) async fn run_with_auth(
    profile: GitProfile,
    bin: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
    auth: Option<&CloneAuth>,
) -> (i32, String, String) {
    let is_git = is_program(bin, "git");
    let fut = async {
        let mut cmd = match command_for(profile, bin, args, cwd, auth).await {
            Ok(cmd) => cmd,
            Err(e) => return (-1, String::new(), e.to_string()),
        };
        let out = cmd.output().await;
        match out {
            Ok(o) => {
                let mut stderr = String::from_utf8_lossy(&o.stderr).to_string();
                let failed = !o.status.success();
                if let Some(why) =
                    fleetify_core::git::explain_failure(&stderr).filter(|_| is_git && failed)
                {
                    stderr = format!("{}\n{why}", stderr.trim_end());
                }
                (
                    o.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&o.stdout).to_string(),
                    stderr,
                )
            }
            Err(e) => (-1, String::new(), e.to_string()),
        }
    };
    let (rc, out, err) = match tokio::time::timeout(timeout, fut).await {
        Ok(r) => r,
        Err(_) => (-1, String::new(), format!("{bin} timed out")),
    };
    match auth {
        Some(auth) => (rc, auth.redact(&out), auth.redact(&err)),
        None => (rc, out, err),
    }
}

/// The command [`run_with_auth`] runs. An error when git's config, which
/// the builder reads first, couldn't be read.
pub(super) async fn command_for(
    profile: GitProfile,
    bin: &str,
    args: &[&str],
    cwd: &Path,
    auth: Option<&CloneAuth>,
) -> std::io::Result<tokio::process::Command> {
    let mut cmd = if is_program(bin, "git") {
        fleetify_core::git::tokio_command_as(bin, profile, Some(cwd), args).await?
    } else {
        let mut cmd = tokio_command(bin);
        cmd.args(args).current_dir(cwd);
        if is_program(bin, "gh") && gh_runs_git(args) {
            cmd.envs(fleetify_core::git::child_env("git", profile, Some(cwd)).await?);
        }
        cmd
    };
    // Nothing can answer a prompt here: fail fast instead of waiting out the
    // timeout on a credential or passphrase question.
    cmd.stdin(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    if let (true, Some(auth)) = (is_program(bin, "git"), auth) {
        cmd.envs(auth.env());
    }
    Ok(cmd)
}

/// Whether gh, for `args`, may run git in the folder: everything but its
/// version, its sign-in and its raw API calls, which then skip reading the
/// folder's config for [`child_env`](fleetify_core::git::child_env).
pub(super) fn gh_runs_git(args: &[&str]) -> bool {
    !matches!(
        args.first().copied(),
        Some("--version" | "version" | "auth" | "api")
    )
}

/// Whether `bin` (a name or a path) is `name`, with or without an extension.
pub(super) fn is_program(bin: &str, name: &str) -> bool {
    Path::new(bin)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
}

pub(super) async fn git(args: &[&str], cwd: &Path) -> (i32, String, String) {
    run("git", args, cwd, Duration::from_secs(8)).await
}

/// [`git`] for an action the user starts ([`GitProfile::UserAction`]).
pub(super) async fn user_git(args: &[&str], cwd: &Path) -> (i32, String, String) {
    run_as(
        GitProfile::UserAction,
        "git",
        args,
        cwd,
        Duration::from_secs(8),
    )
    .await
}

/// Budget for git commands that go over the network (fetch): the 8 s local
/// default cut ordinary fetches of a big repo or on a slow link short.
pub(super) const NETWORK_GIT_TIMEOUT: Duration = Duration::from_secs(120);
