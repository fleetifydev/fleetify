//! Git / gh helpers — faithful with `electron/main.cjs`'s gitExec/ghExec
//! handlers. Each #[tauri::command] in `shell::ipc` is a thin wrapper
//! around a pure helper here (testable with real git in a tempdir).

use std::path::{Path, PathBuf};
use std::time::Duration;

use fleetify_backend::services::clone::{self, CloneAuth};
use fleetify_core::git::Profile as GitProfile;
use fleetify_core::process::tokio_command;
use serde_json::{json, Value};

/// Run `git` or `gh` and return (exit_code, stdout, stderr).
/// 8s default timeout — matches the Electron `gitExec` cap.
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
    static TEST_AUTH: std::cell::RefCell<Option<Result<(String, String), clone::Withheld>>> =
        const { std::cell::RefCell::new(None) };
}

/// [`run_as`], and with `auth`, git gets the token through its environment
/// and the output loses it.
async fn run_with_auth(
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
async fn command_for(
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

/// The error envelope for a branch or base name git doesn't take, or would
/// take for an option (see `fleetify_core::git::is_valid_branch_name`);
/// `None` for a good one. The names come from the renderer, and from the
/// repo's own config (`fleetify.baseBranch`).
pub(crate) fn bad_branch_name(name: &str) -> Option<Value> {
    if fleetify_core::git::is_valid_branch_name(name) {
        None
    } else {
        Some(json!({
            "ok": false,
            "error": format!("'{name}' isn't a valid git branch name"),
        }))
    }
}

/// Whose action Create PR's commits, pushes and gh calls run as: the user's
/// for the Create PR button and the PR dialog, Fleetify's for the PR the
/// strip opens on its own.
fn pr_profile(user_initiated: bool) -> GitProfile {
    if user_initiated {
        GitProfile::UserAction
    } else {
        GitProfile::Fleetify
    }
}

/// The error envelope when the working tree git uses for `folder` isn't
/// `folder` (or, with `or_above`, a folder that holds it). A repository's
/// `core.worktree` can point git anywhere, and `git add` then stages what it
/// finds there. `None` when it's the folder, or there's no repo yet.
async fn foreign_worktree(folder: &Path, or_above: bool) -> Option<Value> {
    let (rc, out, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    if rc != 0 || out.trim().is_empty() {
        return None;
    }
    let top = fleetify_core::canonicalize_or_keep(Path::new(out.trim()));
    let here = fleetify_core::canonicalize_or_keep(folder);
    let fine = if or_above {
        here.starts_with(&top)
    } else {
        here == top
    };
    (!fine).then(|| {
        json!({
            "ok": false,
            "code": "FOREIGN_WORKTREE",
            "error": format!(
                "This repository's git config puts its working tree at {}, not in {}. Fleetify commits nothing from there.",
                top.display(),
                folder.display()
            ),
        })
    })
}

/// The filter of the repo's own (by driver name) a checkout from `HEAD` to
/// `from` in `folder` would need halfway through: one that applies to a file
/// the checkout rewrites, by the attributes of the tree now or of `from`
/// (the checkout applies `from`'s). Deleted files aren't counted: removing
/// one runs no filter. (A changed file in the working tree stops the
/// checkout before it writes anything, and comparing one without its filter
/// would count every file the filter applies to.) `None` when there's none,
/// or the repo has no filter of its own.
async fn own_filter_in_the_way(folder: &Path, from: &str) -> Option<String> {
    let drivers = fleetify_core::git::own_filters(Some(folder)).await.ok()?;
    if drivers.is_empty() {
        return None;
    }
    // Paths as diff prints them are the top's, whatever the folder.
    let (rc, top, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    let top = top.trim();
    if rc != 0 || top.is_empty() {
        return None;
    }
    let top = Path::new(top);
    let committed = [
        "diff",
        "--no-relative",
        "--name-only",
        "-z",
        "--diff-filter=d",
        "HEAD",
        "--end-of-options",
        from,
        "--",
    ];
    let (_, rewritten, _) = git(&committed, top).await;
    let mut paths = String::new();
    for path in rewritten.split('\0').filter(|p| !p.is_empty()) {
        paths.push_str(path);
        paths.push('\0');
    }
    if paths.is_empty() {
        return None;
    }
    if let Some(found) = filter_named(top, &paths, &drivers, None).await {
        return Some(found);
    }
    // `from`'s own attributes, read from a scratch index of its tree.
    let (rc, git_dir, _) = git(&["rev-parse", "--absolute-git-dir"], top).await;
    if rc != 0 || git_dir.trim().is_empty() {
        return None;
    }
    let index = Path::new(git_dir.trim()).join(format!(
        "fleetify-carve-index-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let found = filter_named(top, &paths, &drivers, Some((&index, from))).await;
    let _ = std::fs::remove_file(&index);
    found
}

/// The first of `drivers` that `check-attr` names as the filter of one of
/// `paths` (NUL-separated) in `top`: by the working tree's attributes, or,
/// with `tree`, by those of that tree, read into the given scratch index.
async fn filter_named(
    top: &Path,
    paths: &str,
    drivers: &[String],
    tree: Option<(&Path, &str)>,
) -> Option<String> {
    use tokio::io::AsyncWriteExt;
    if let Some((index, from)) = tree {
        let read = ["read-tree", "--end-of-options", from];
        let mut command = fleetify_core::git::tokio_command(Some(top), &read)
            .await
            .ok()?;
        let ok = command
            .env("GIT_INDEX_FILE", index)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .ok()?
            .success();
        if !ok {
            return None;
        }
    }
    let attrs: &[&str] = if tree.is_some() {
        &["check-attr", "--cached", "-z", "--stdin", "filter"]
    } else {
        &["check-attr", "-z", "--stdin", "filter"]
    };
    let mut command = fleetify_core::git::tokio_command(Some(top), attrs)
        .await
        .ok()?;
    if let Some((index, _)) = tree {
        command.env("GIT_INDEX_FILE", index);
    }
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let input = paths.to_owned();
    // Written while git reads it; git answers once stdin closes.
    let write = async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    };
    let (_, out) = tokio::join!(write, child.wait_with_output());
    let out = String::from_utf8_lossy(&out.ok()?.stdout).into_owned();
    // `<path>\0filter\0<value>\0` for each path.
    let fields: Vec<&str> = out.split('\0').collect();
    fields
        .chunks(3)
        .filter(|t| t.len() == 3)
        .find(|t| drivers.iter().any(|d| d == t[2]))
        .map(|t| t[2].to_string())
}

/// Whether gh, for `args`, may run git in the folder: everything but its
/// version, its sign-in and its raw API calls, which then skip reading the
/// folder's config for [`child_env`](fleetify_core::git::child_env).
fn gh_runs_git(args: &[&str]) -> bool {
    !matches!(
        args.first().copied(),
        Some("--version" | "version" | "auth" | "api")
    )
}

/// Whether `bin` (a name or a path) is `name`, with or without an extension.
fn is_program(bin: &str, name: &str) -> bool {
    Path::new(bin)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
}

async fn git(args: &[&str], cwd: &Path) -> (i32, String, String) {
    run("git", args, cwd, Duration::from_secs(8)).await
}

/// [`git`] for an action the user starts ([`GitProfile::UserAction`]).
async fn user_git(args: &[&str], cwd: &Path) -> (i32, String, String) {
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
const NETWORK_GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// The MAIN repo working-tree root for `folder`. For a linked git worktree
/// this is the PRIMARY checkout (resolved via the shared common git dir),
/// never the worktree — repo-level bootstrap (gh repo create, repo naming,
/// origin setup) must target it, because a worktree's `.git` is a file pointer
/// that `gh repo create --source` rejects. For a normal checkout it returns
/// `folder` unchanged.
pub async fn main_worktree_root(folder: &Path) -> std::path::PathBuf {
    let (rc, out, _) = git(
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        folder,
    )
    .await;
    if rc == 0 {
        let common = out.trim();
        if !common.is_empty() {
            if let Some(parent) = std::path::Path::new(common).parent() {
                if !parent.as_os_str().is_empty() {
                    return parent.to_path_buf();
                }
            }
        }
    }
    folder.to_path_buf()
}

/// True when `folder` is a LINKED git worktree (its `.git` is a file pointer)
/// rather than a primary checkout (`.git` is a directory). Used to skip
/// post-merge local base-checkout/branch-delete that fails in a worktree
/// because the base branch is checked out in the main repo.
pub fn is_linked_worktree(folder: &Path) -> bool {
    folder.join(".git").is_file()
}

/// Resolve `git` to an absolute path. Used as a fallback by `has_git`
/// when the bare `Command::new("git")` spawn fails (host PATH stripped,
/// per-user install, scoop / choco shim, …). Walks PATH+PATHEXT first,
/// then a per-OS list of common install locations including per-user
/// directories that GUI-launched apps often miss.
pub fn resolve_git() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    let pathexts: Vec<String> = if cfg!(windows) {
        // PATHEXT order matters: `.EXE` first so we land on git.exe
        // even on hosts where PATHEXT lists `.COM` ahead of it.
        let raw = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
        let mut out: Vec<String> = raw
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        // Ensure `.EXE` is in the list even if PATHEXT was overridden
        // to something exotic — Git for Windows always ships git.exe.
        if !out.iter().any(|e| e.eq_ignore_ascii_case(".exe")) {
            out.insert(0, ".EXE".into());
        }
        out
    } else {
        // Unix: no extension append needed; one pass with the empty
        // suffix covers `/usr/bin/git`, `/opt/homebrew/bin/git`, etc.
        vec![String::new()]
    };

    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for ext in &pathexts {
                let candidate = dir.join(format!("git{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    // OS-specific fallbacks for common install locations the host
    // PATH might not cover (per-user installs, package managers that
    // don't auto-PATH, GUI launches with stripped PATH on macOS, …).
    let fallbacks: Vec<std::path::PathBuf> = if cfg!(target_os = "macos") {
        vec![
            "/opt/homebrew/bin/git".into(),
            "/usr/local/bin/git".into(),
            "/usr/bin/git".into(),
            "/Library/Developer/CommandLineTools/usr/bin/git".into(),
            "/Applications/Xcode.app/Contents/Developer/usr/bin/git".into(),
        ]
    } else if cfg!(target_os = "linux") {
        vec![
            "/usr/bin/git".into(),
            "/usr/local/bin/git".into(),
            "/snap/bin/git".into(),
            "/opt/local/bin/git".into(),
        ]
    } else if cfg!(windows) {
        let mut list: Vec<std::path::PathBuf> = vec![
            // Git for Windows — default all-users install.
            r"C:\Program Files\Git\cmd\git.exe".into(),
            r"C:\Program Files\Git\bin\git.exe".into(),
            r"C:\Program Files\Git\mingw64\bin\git.exe".into(),
            r"C:\Program Files (x86)\Git\cmd\git.exe".into(),
            r"C:\Program Files (x86)\Git\bin\git.exe".into(),
        ];
        // Per-user installer ("current user only" option in the
        // Git for Windows wizard, or winget's user scope).
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            list.push(PathBuf::from(format!(r"{local}\Programs\Git\cmd\git.exe")));
            list.push(PathBuf::from(format!(r"{local}\Programs\Git\bin\git.exe")));
        }
        // Scoop — both the shim and the actual binary.
        if let Ok(home) = std::env::var("USERPROFILE") {
            list.push(PathBuf::from(format!(r"{home}\scoop\shims\git.exe")));
            list.push(PathBuf::from(format!(
                r"{home}\scoop\apps\git\current\cmd\git.exe"
            )));
            list.push(PathBuf::from(format!(
                r"{home}\scoop\apps\git\current\bin\git.exe"
            )));
        }
        // Chocolatey — `choco install git` puts a shim in this dir.
        list.push(r"C:\ProgramData\chocolatey\bin\git.exe".into());
        // GitHub Desktop bundles its own git.
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            list.push(PathBuf::from(format!(
                r"{local}\GitHubDesktop\app-current\resources\app\git\cmd\git.exe"
            )));
        }
        list
    } else {
        vec![]
    };
    fallbacks.into_iter().find(|p| p.is_file())
}

pub async fn has_git() -> Value {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());

    // Tier 1 — let the OS resolve `git` via its native PATH lookup.
    // On Windows, Rust's `Command::new` auto-appends `.exe`; on Unix,
    // `execvp` searches PATH. This is the simplest, broadest check
    // and catches every host where git is on the active PATH.
    let (rc, ver, _) = run("git", &["--version"], &cwd, Duration::from_secs(5)).await;
    if rc == 0 {
        return json!({
            "ok": true,
            "version": ver.lines().next().unwrap_or("").trim(),
            "path": "git",
        });
    }

    // Tier 2 — manual PATH+PATHEXT walk + common install dirs. Catches
    // the cases Rust's auto-resolve misses: scoop's `git.cmd` shim,
    // per-user installs not on PATH, GitHub Desktop's bundled git,
    // macOS GUI launches without `/opt/homebrew/bin`, etc.
    if let Some(bin) = resolve_git() {
        let bin_str = bin.to_str().unwrap_or("git");
        let (rc, ver, _) = run(bin_str, &["--version"], &cwd, Duration::from_secs(5)).await;
        if rc == 0 {
            return json!({
                "ok": true,
                "version": ver.lines().next().unwrap_or("").trim(),
                "path": bin_str,
            });
        }
    }

    // Tier 3 — ask the OS itself. `where` on Windows / `which` on
    // Unix walks PATH using the host's authoritative rules and
    // understands shims (scoop, choco, Cygwin, …) better than any
    // hand-rolled walk can. The first line of output is the winning
    // candidate.
    let probe_bin = if cfg!(windows) { "where" } else { "which" };
    let (rc, out, _) = run(probe_bin, &["git"], &cwd, Duration::from_secs(3)).await;
    if rc == 0 {
        if let Some(first) = out.lines().next().map(str::trim).filter(|s| !s.is_empty()) {
            let (rc2, ver, _) = run(first, &["--version"], &cwd, Duration::from_secs(5)).await;
            if rc2 == 0 {
                return json!({
                    "ok": true,
                    "version": ver.lines().next().unwrap_or("").trim(),
                    "path": first,
                });
            }
        }
    }

    json!({ "ok": false })
}

/// Resolve the `gh` binary to an absolute path so every spawn (sync via
/// `run` / async via `gh` / PTY-driven from `ipc::gh_auth_login_capture`)
/// behaves the same across Windows / macOS / Linux:
///   * **Windows** — `CreateProcess` only auto-appends `.exe`; iterate
///     `PATHEXT` so scoop / winget / choco `.cmd` shims still resolve.
///   * **macOS**   — GUI-launched apps (Finder, Dock, Tauri bundle) get a
///     stripped PATH that omits `/opt/homebrew/bin` (Apple Silicon) and
///     `/usr/local/bin` (Intel Homebrew). Fall back to those dirs.
///   * **Linux**   — desktop-entry / systemd launches frequently miss
///     `/snap/bin`; the fallback covers Snap-installed gh as well.
///
/// Returns `None` when gh isn't found anywhere we know to look — callers
/// surface a friendly install hint instead of spawning a 127 exit.
/// True when the gh CLI is installed AND authenticated. Used by the host
/// router (`git_host`) to decide whether the gh backend is usable.
pub async fn gh_is_ready(folder: &Path) -> bool {
    if resolve_gh().is_none() {
        return false;
    }
    let (rc, _, _) = run("gh", &["auth", "status"], folder, Duration::from_secs(5)).await;
    rc == 0
}

pub fn resolve_gh() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    let pathexts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        vec![String::new()]
    };

    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for ext in &pathexts {
                let candidate = dir.join(format!("gh{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    let fallbacks: &[&str] = if cfg!(target_os = "macos") {
        &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"]
    } else if cfg!(target_os = "linux") {
        &["/usr/bin/gh", "/usr/local/bin/gh", "/snap/bin/gh"]
    } else if cfg!(windows) {
        &[
            r"C:\Program Files\GitHub CLI\gh.exe",
            r"C:\Program Files (x86)\GitHub CLI\gh.exe",
        ]
    } else {
        &[]
    };
    for f in fallbacks {
        let p = PathBuf::from(f);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Resolved gh path as `String` for callers that just need an argv[0].
/// Falls back to the bare name (relying on host PATH) when resolution
/// fails — preserves the previous behaviour for environments where the
/// scanner can't see gh but the process spawn somehow still does.
fn gh_bin() -> String {
    resolve_gh()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_else(|| "gh".into())
}

async fn gh(args: &[&str], cwd: &Path) -> (i32, String, String) {
    gh_as(GitProfile::Fleetify, args, cwd).await
}

/// [`gh`], with `profile` for the git it runs.
async fn gh_as(profile: GitProfile, args: &[&str], cwd: &Path) -> (i32, String, String) {
    // If the user authed via "Connect with GitHub" (the Fleetify OAuth
    // broker), their token is in the keychain — inject it as GH_TOKEN
    // so `gh` uses it instead of (or in addition to) its own login.
    // gh respects GH_TOKEN with higher priority than its keyring, so
    // every PR / repo / merge call goes through the chosen auth path
    // automatically:
    //   • OAuth picked  → keychain payload present → GH_TOKEN set → gh authed.
    //   • CLI picked    → no payload → no env var → gh uses its own auth.
    //   • Skip / unset  → same as CLI; mid-flow picker still pops on Create PR.
    let token: Option<String> = crate::shell::github_link::get_link().await.and_then(|l| {
        l.get("access_token")
            .and_then(|v| v.as_str())
            .map(String::from)
    });

    let mut cmd = tokio_command(gh_bin());
    // The git gh runs runs no command the folder's git config names.
    if gh_runs_git(args) {
        match fleetify_core::git::child_env("git", profile, Some(cwd)).await {
            Ok(envs) => cmd.envs(envs),
            Err(e) => return (-1, String::new(), e.to_string()),
        };
    }
    cmd.args(args)
        .current_dir(cwd)
        // No one can answer an interactive prompt (gh's own, or one from the
        // git it runs): fail fast instead of hanging until the timeout.
        .stdin(std::process::Stdio::null())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(t) = token {
        cmd.env("GH_TOKEN", t);
    }
    let fut = async {
        match cmd.output().await {
            Ok(o) => (
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout).to_string(),
                String::from_utf8_lossy(&o.stderr).to_string(),
            ),
            Err(e) => (-1, String::new(), e.to_string()),
        }
    };
    match tokio::time::timeout(Duration::from_secs(20), fut).await {
        Ok(r) => r,
        Err(_) => (-1, String::new(), "gh timed out".to_string()),
    }
}

/// List every repo the authenticated user can reach — repos they own,
/// repos they collaborate on, AND repos in their organizations — as the raw
/// GitHub REST `/user/repos` JSON array.
///
/// We deliberately do NOT use `gh repo list`: with no `<owner>` argument it
/// only returns repos *owned by the authenticated account* and silently
/// drops every organization repo, so org members never saw their org repos
/// in the picker. The REST endpoint with an explicit `affiliation` filter
/// returns all three classes in one call. Auth is whatever `gh()` resolves —
/// the OAuth keychain token (injected as `GH_TOKEN`) or gh's own login.
///
/// Returns `(rc, stdout, stderr)`; rc != 0 means gh failed (often unauthed).
/// The stdout uses REST field names (`full_name`, `html_url`, …) — the caller
/// maps them into the renderer's `GhRepo` shape via `parse_gh_api_repos`.
/// Requires the gh binary — callers gate on `resolve_gh()`.
pub async fn gh_repo_list() -> (i32, String, String) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    gh(
        &[
            "api",
            "user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100",
        ],
        &cwd,
    )
    .await
}

/// The authenticated `gh` CLI's GitHub token (`gh auth token`), or `None` when
/// gh is absent / not signed in. Used to authenticate private HTTPS clones when
/// the user authed via `gh` rather than the Fleetify OAuth link.
pub async fn gh_auth_token() -> Option<String> {
    resolve_gh()?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let (rc, out, _err) = gh(&["auth", "token"], &cwd).await;
    if rc != 0 {
        return None;
    }
    let tok = out.trim().to_string();
    if tok.is_empty() {
        None
    } else {
        Some(tok)
    }
}

/// Parse `git rev-list --left-right --count <base>...origin/<base>` output
/// ("<ahead>\t<behind>") into the number of commits the local base branch is
/// BEHIND its remote — but ONLY when a pure fast-forward is possible (no
/// local-only commits ahead). Returns 0 when the base is diverged (ahead > 0,
/// where `git pull --ff-only` would reject the sync, so the UI must not offer
/// it) or on any parse failure. Pure (no git/IO) so it unit-tests directly.
fn behind_if_fast_forward(left_right: &str) -> i64 {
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

    let (mut plus, mut minus) = (0i64, 0i64);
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
    let (branch_res, diff_res) = tokio::join!(
        git(&["rev-parse", "--abbrev-ref", "HEAD"], folder),
        git(&["diff", "HEAD", "--numstat"], folder),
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
    let (mut plus, mut minus) = (0i64, 0i64);
    if rc_w == 0 {
        for line in wnum.lines() {
            let mut it = line.split_whitespace();
            if let (Some(p), Some(m)) = (it.next(), it.next()) {
                plus += p.parse::<i64>().unwrap_or(0);
                minus += m.parse::<i64>().unwrap_or(0);
            }
        }
    }

    json!({ "branch": branch_v, "plus": plus, "minus": minus })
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

/// The NOAUTH dev stub identity (see [`crate::shell::auth`]): a synthetic
/// "John Doe <john.doe@fleetify.local>" the desktop UI signs in as when
/// `FLEETIFY_NOAUTH=1`. It is NOT a real committer and must never reach a
/// repo's git config — otherwise every commit made in that working tree
/// (the snapshot-before-archive in `sidebar.tsx`, agent commits, and the
/// developer's own commits) is attributed to "John Doe". GitHub's
/// squash-merge then folds that author into a phantom `Co-authored-by:`
/// trailer, which is why merged PRs showed "3 people".
const NOAUTH_STUB_EMAIL: &str = "john.doe@fleetify.local";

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
    // and isn't ours to replace at the repo level.)
    let had_name = !git(&["config", "--local", "--get", "user.name"], folder)
        .await
        .1
        .trim()
        .is_empty();
    let had_email = !git(&["config", "--local", "--get", "user.email"], folder)
        .await
        .1
        .trim()
        .is_empty();

    // Delegate to fleet-backend's faithful auto-init (init -b main +
    // identity seed + .gitignore + initial commit).
    let _ = fleetify_backend::services::worktree::ensure_git_repo(&path).await;

    // Apply the caller's identity ONLY to seed a repo that had no local
    // identity of its own, and NEVER write the NOAUTH "John Doe" stub —
    // the two rules that keep "John Doe" out of real commit history.
    let is_noauth_stub = matches!(
        email.map(str::trim),
        Some(e) if e.eq_ignore_ascii_case(NOAUTH_STUB_EMAIL)
    );
    if !is_noauth_stub {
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

/// Browser target for "Open PR": the exact `/pull/<n>` page when the
/// caller knows the PR number, the repo's `/pulls` list as the last
/// resort (no PR exists yet, or resolution failed). Built without the
/// credentials an origin remote can hold (`https://user:token@…`): the page
/// is opened in the browser and handed back to the renderer.
fn pr_page_url(repo_url: &str, pr_number: Option<i64>) -> String {
    let repo_url = without_credentials(repo_url);
    match pr_number {
        Some(n) => format!("{repo_url}/pull/{n}"),
        None => format!("{repo_url}/pulls"),
    }
}

/// `url` without its username and password, when it has any. A URL that
/// doesn't parse loses them the way free text does
/// ([`redact_url_credentials`]).
pub(crate) fn without_credentials(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Ok(_) => url.to_string(),
        Err(_) => redact_url_credentials(url),
    }
}

/// `text` without the userinfo (`user:token@`, `token@`) of the URLs in it:
/// every `scheme://userinfo@host` becomes `scheme://host`. For free text that
/// can quote a remote URL, such as `git remote -v` output. An scp-style
/// `git@host:path` has no `://` and stays as it is. The userinfo ends at the
/// last `@` before the authority ends (at `/`, `?`, `#` or whitespace), so a
/// password holding an `@` goes too.
pub(crate) fn redact_url_credentials(text: &str) -> String {
    let mut redacted = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (head, tail) = rest.split_at(start + "://".len());
        redacted.push_str(head);
        let authority_end = tail
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(tail.len());
        rest = match tail[..authority_end].rfind('@') {
            Some(userinfo_end) => &tail[userinfo_end + 1..],
            None => tail,
        };
    }
    redacted.push_str(rest);
    redacted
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
fn open_pr_page(target: String) -> Value {
    match fleetify_backend::open_external::open_url(&target) {
        Ok(()) => json!({ "ok": true, "url": target }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

// ── Fleetify attribution helpers ─────────────────────────────────
// `enabled` is the user's Settings → General → Attribution choice (config
// key `gitAttribution`, on by default), read once per IPC command. When it is
// off, both helpers return the trimmed input unchanged.
const FLEETIFY_CO_AUTHOR: &str = "Co-Authored-By: Fleetify <noreply@fleetify.dev>";
const FLEETIFY_PR_FOOTER: &str = "\n\n---\nCreated with [Fleetify](https://fleetify.dev)";

/// True when `message` already has a `Co-Authored-By: Fleetify <…>` trailer,
/// matched case-insensitively on the key and name whatever the address, so a
/// commit never credits Fleetify twice.
fn has_fleetify_co_author(message: &str) -> bool {
    message.lines().any(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .strip_prefix("co-authored-by:")
            .is_some_and(|rest| rest.trim_start().starts_with("fleetify <"))
    })
}

fn with_fleetify_trailer(message: &str, enabled: bool) -> String {
    let trimmed = message.trim_end();
    if !enabled || has_fleetify_co_author(trimmed) {
        return trimmed.to_string();
    }
    format!("{trimmed}\n\n{FLEETIFY_CO_AUTHOR}")
}

fn with_fleetify_footer(body: &str, enabled: bool) -> String {
    let trimmed = body.trim_end();
    if !enabled || trimmed.contains("fleetify.dev") || trimmed.contains("github.com/fleetifyai") {
        return trimmed.to_string();
    }
    format!("{trimmed}{FLEETIFY_PR_FOOTER}")
}

/// Pull the signed-in user's name + email from `gh api /user` so the
/// dispatcher's commits are attributed to them. Falls back to a
/// generic placeholder when gh isn't authed (`init` still needs SOME
/// identity to commit).
async fn resolve_git_identity(folder: &Path) -> (String, String) {
    let fallback = ("Fleet User".to_string(), "fleet@fleetify.dev".to_string());
    let (rc, out, _) = gh(&["api", "/user"], folder).await;
    if rc == 0 && !out.is_empty() {
        if let Ok(u) = serde_json::from_str::<Value>(out.trim()) {
            let login = u
                .get("login")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let name = u
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if !login.is_empty() {
                        login.clone()
                    } else {
                        fallback.0.clone()
                    }
                });
            let email = u
                .get("email")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if !login.is_empty() {
                        format!("{login}@users.noreply.github.com")
                    } else {
                        fallback.1.clone()
                    }
                });
            return (name, email);
        }
    }
    fallback
}

/// Conservative .gitignore — only writes when the folder has none.
/// Same pattern set as the Python `gitignore_template.writeGitignoreIfMissing`.
fn write_gitignore_if_missing(folder: &Path) -> bool {
    let path = folder.join(".gitignore");
    if path.exists() {
        return false;
    }
    let body = "# Auto-generated by Fleetify on first commit.\n\
                # Drop anything below before committing if you actually want it in git.\n\
                \n\
                # OS\n.DS_Store\nThumbs.db\n\n\
                # Editors\n.vscode/\n.idea/\n*.swp\n\n\
                # Node\nnode_modules/\nnpm-debug.log*\n\n\
                # Python\n__pycache__/\n*.pyc\n.venv/\nvenv/\n.pytest_cache/\n\n\
                # Build outputs\ndist/\nbuild/\ntarget/\n.next/\n.nuxt/\n.turbo/\n\n\
                # Env\n.env\n.env.local\n.env.*.local\n\n\
                # Fleetify\n.fleetify-worktrees/\n";
    std::fs::write(&path, body).is_ok()
}

/// Why the PR the strip would open on its own must wait for the user's
/// Create PR instead: the repo runs a commit or push hook, which Fleetify's
/// own calls don't, or keeps files in LFS, whose objects a push without
/// git-lfs's hook doesn't upload. `None` when neither applies.
async fn needs_user_pr(folder: &Path) -> Option<&'static str> {
    const HOOKS: [&str; 4] = ["pre-commit", "prepare-commit-msg", "commit-msg", "pre-push"];
    let (_, top, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    let top = Path::new(top.trim());
    // The repo's own hooks folder: the last `core.hooksPath` not set on the
    // command line (Fleetify's calls set one), else `hooks` in the git dir.
    let (_, scoped, _) = git(
        &[
            "config",
            "--type=path",
            "--show-scope",
            "--get-all",
            "core.hooksPath",
        ],
        folder,
    )
    .await;
    let configured = scoped
        .lines()
        .filter(|l| !l.starts_with("command"))
        .filter_map(|l| l.split_once('\t').map(|(_, v)| v.trim()))
        .rfind(|v| !v.is_empty())
        .map(|v| {
            let v = Path::new(v);
            if v.is_absolute() || top.as_os_str().is_empty() {
                v.to_path_buf()
            } else {
                top.join(v)
            }
        });
    let hooks = match configured {
        Some(dir) => Some(dir),
        None => {
            let (rc, common, _) = git(
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
                folder,
            )
            .await;
            (rc == 0 && !common.trim().is_empty()).then(|| Path::new(common.trim()).join("hooks"))
        }
    };
    if let Some(dir) = hooks {
        if HOOKS.iter().any(|h| is_runnable(&dir.join(h))) {
            return Some(
                "This repository runs its own commit or push hooks, which a PR Fleetify opens on its own skips. Use Create PR to open it with them.",
            );
        }
    }
    let lfs_attrs = !top.as_os_str().is_empty()
        && std::fs::read_to_string(top.join(".gitattributes"))
            .is_ok_and(|a| a.contains("filter=lfs"));
    let (_, lfs_config, _) = git(
        &["config", "--show-scope", "--get-regexp", r"^filter\.lfs\."],
        folder,
    )
    .await;
    let lfs_config = lfs_config.lines().any(|l| !l.starts_with("command"));
    if lfs_attrs || lfs_config {
        return Some(
            "This repository keeps files in Git LFS, which a PR Fleetify opens on its own can't upload. Use Create PR to open it.",
        );
    }
    None
}

/// Whether `path` is a hook git would run: a file, executable on Unix.
fn is_runnable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Orchestrator (faithful with `git:createPR` in electron/main.cjs):
///   1. Probe `gh --version` + `gh auth status` → gh path.
///   2. Else check `shell::github_link::get_link()` → REST link path.
///   3. Else NO_AUTH.
// `method` honours the caller's preferred auth path: "gh" / "cli" → only
// gh CLI, "oauth" / "link" → only the Fleetify OAuth link, None → legacy
// gh-first / link-fallback. The renderer feeds this from
// `localStorage["fleet:github-auth-method"]` so the onboarding choice is
// honoured exactly — picking "Use GitHub CLI" never silently routes
// through OAuth, and vice versa.
// `attribution` is the user's `gitAttribution` setting: whether the commits
// this flow makes (both paths) and the PR footer (gh path) credit Fleetify.
// `user_initiated` is true for the Create PR button and the PR dialog only:
// their commits, pushes and gh calls run as the user's action. The PR the
// strip opens on its own runs as Fleetify's (`pr_profile`).
// 10 args is three over the default 7; refactor to a struct is out of scope for this cleanup.
#[allow(clippy::too_many_arguments)]
pub async fn create_pr(
    folder: &Path,
    title: &str,
    body: Option<&str>,
    base: Option<&str>,
    draft: bool,
    feature_branch: Option<&str>,
    tool: Option<&str>,
    method: Option<&str>,
    attribution: bool,
    user_initiated: bool,
) -> Value {
    for name in [base, feature_branch].into_iter().flatten() {
        if let Some(bad) = Some(name)
            .filter(|n| !n.is_empty())
            .and_then(bad_branch_name)
        {
            return bad;
        }
    }
    // Its `git add -A` takes the whole working tree, which must be the
    // folder's. (A folder in a repo without its own `.git` is refused below.)
    if folder.join(".git").exists() {
        if let Some(refusal) = foreign_worktree(folder, false).await {
            return refusal;
        }
    }
    // The PR the strip opens on its own runs no hook and uploads no LFS
    // object; a repo that relies on either gets its PR from the user's click.
    if !user_initiated {
        if let Some(why) = needs_user_pr(folder).await {
            return json!({ "ok": false, "code": "NEEDS_USER_PR", "error": why });
        }
    }
    let profile = pr_profile(user_initiated);
    let want_gh = matches!(method, Some("gh") | Some("cli"));
    let want_oauth = matches!(method, Some("oauth") | Some("link"));

    // Probe both auth states once — both paths need them, and the
    // probes are cheap (1 process spawn + 1 keyring read).
    let gh_authed = async {
        let (rc, _, _) = run("gh", &["--version"], folder, Duration::from_secs(3)).await;
        if rc != 0 {
            return false;
        }
        let (rc, _, _) = run("gh", &["auth", "status"], folder, Duration::from_secs(5)).await;
        rc == 0
    }
    .await;
    let link = super::github_link::get_link().await;
    let oauth_token = link
        .as_ref()
        .and_then(|l| l.get("access_token").and_then(|v| v.as_str()))
        .map(String::from);

    // Caller asked for a specific method — honour it strictly. If the
    // requested method has no live auth, error with a code the renderer
    // can route into the mid-flow picker.
    if want_gh {
        if !gh_authed {
            return json!({
                "ok": false,
                "code": "GH_NOT_AUTHED",
                "error": "GitHub CLI isn't signed in. Run `gh auth login` or switch to GitHub OAuth."
            });
        }
        tracing::info!(target: "createPR", "dispatch-gh (requested)");
        return create_pr_via_gh(
            folder,
            title,
            body,
            base,
            draft,
            feature_branch,
            tool,
            attribution,
            profile,
        )
        .await;
    }
    if want_oauth {
        let Some(token) = oauth_token else {
            return json!({
                "ok": false,
                "code": "OAUTH_NOT_LINKED",
                "error": "No GitHub OAuth link on this machine. Connect with GitHub or switch to the CLI."
            });
        };
        tracing::info!(target: "createPR", "dispatch-link (requested)");
        let preflight = ensure_repo_for_link(
            folder,
            title,
            base,
            feature_branch,
            tool,
            attribution,
            profile,
        )
        .await;
        if let Some(err) = preflight {
            return err;
        }
        return super::github_pr::create_pr_via_link(
            folder,
            &token,
            title,
            body.unwrap_or(""),
            base,
            draft,
            profile,
        )
        .await;
    }

    // No preference — legacy gh-first then link fallback.
    if gh_authed {
        tracing::info!(target: "createPR", "dispatch-gh (fallback)");
        return create_pr_via_gh(
            folder,
            title,
            body,
            base,
            draft,
            feature_branch,
            tool,
            attribution,
            profile,
        )
        .await;
    }
    if let Some(token) = oauth_token {
        tracing::info!(target: "createPR", "dispatch-link (fallback)");
        let preflight = ensure_repo_for_link(
            folder,
            title,
            base,
            feature_branch,
            tool,
            attribution,
            profile,
        )
        .await;
        if let Some(err) = preflight {
            return err;
        }
        return super::github_pr::create_pr_via_link(
            folder,
            &token,
            title,
            body.unwrap_or(""),
            base,
            draft,
            profile,
        )
        .await;
    }
    tracing::info!(target: "createPR", "no-auth");
    json!({
        "ok": false,
        "code": "NO_AUTH",
        "error": "No GitHub authentication available. Connect GitHub in Settings → Integrations or install the gh CLI."
    })
}

/// The repo `folder` sits inside when it isn't that repo's root: `git init`
/// there would nest a new repo in the existing one, and the PR flow would
/// then create a GitHub repo for the subfolder. A session opened on a
/// subfolder (or, under `tauri dev`, a fallback to the process cwd,
/// `src-tauri/`) did exactly that. `None` when the folder is a repo root
/// or isn't in a repo at all.
async fn enclosing_repo(folder: &Path) -> Option<PathBuf> {
    if folder.join(".git").exists() {
        return None;
    }
    let (rc, out, _) = run(
        "git",
        &["rev-parse", "--show-toplevel"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    if rc != 0 {
        return None;
    }
    let top = PathBuf::from(out.trim());
    let same = match (std::fs::canonicalize(&top), std::fs::canonicalize(folder)) {
        (Ok(a), Ok(b)) => a == b,
        _ => top == folder,
    };
    (!same).then_some(top)
}

fn inside_repo_failure(folder: &Path, top: &Path) -> Value {
    json!({
        "ok": false,
        "code": "INSIDE_REPO",
        "error": format!(
            "{} is inside the git repository {}; open the repository's root folder to create a pull request",
            folder.display(),
            top.display()
        )
    })
}

/// Pre-flight a folder before the link-path REST flow: `git init`,
/// identity seed, initial commit (when no HEAD), feature-branch
/// carve, and auto-commit of dirty working tree. Same pattern as
/// the gh path's bootstrap steps. Returns Some(error-Value) on
/// failure, None on success.
async fn ensure_repo_for_link(
    folder: &Path,
    title: &str,
    base: Option<&str>,
    feature_branch: Option<&str>,
    tool: Option<&str>,
    attribution: bool,
    profile: GitProfile,
) -> Option<Value> {
    let _ = (title, base);
    if !folder.exists() {
        return Some(json!({
            "ok": false,
            "code": "NO_FOLDER",
            "error": format!("folder doesn't exist: {}", folder.display())
        }));
    }
    if let Some(top) = enclosing_repo(folder).await {
        return Some(inside_repo_failure(folder, &top));
    }
    // git init when missing.
    if !folder.join(".git").exists() {
        let (rc, _, err) = run(
            "git",
            &["init", "-b", "main"],
            folder,
            Duration::from_secs(15),
        )
        .await;
        if rc != 0 {
            // legacy fallback
            let (rc2, _, err2) = run("git", &["init"], folder, Duration::from_secs(15)).await;
            if rc2 != 0 {
                return Some(json!({
                    "ok": false, "code": "INIT_FAILED",
                    "error": format!("git init: {}", if err.trim().is_empty() { err2.trim() } else { err.trim() })
                }));
            }
        }
        write_gitignore_if_missing(folder);
    }
    // identity seed (idempotent).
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
        }
        if email_rc != 0 || email_out.trim().is_empty() {
            let _ = run(
                "git",
                &["config", "user.email", &ident_email],
                folder,
                Duration::from_secs(5),
            )
            .await;
        }
    }
    // Initial commit if no HEAD. When a feature branch is requested we
    // do the same baseline-split the gh path does: empty commit on main,
    // carve the feature branch off it, then snapshot everything onto the
    // feature branch. Without the split, deferred-init sessions (no .git
    // at session-create time per `attach_git_setup`) would land every
    // file on main and the carved branch would diff as empty against it
    // — producing a PR with no changes.
    let (head_rc, _, _) = run(
        "git",
        &["rev-parse", "--verify", "HEAD"],
        folder,
        Duration::from_secs(5),
    )
    .await;
    if head_rc != 0 {
        // Pin HEAD to refs/heads/main BEFORE any commit so a host's
        // `init.defaultBranch=master` doesn't bake the baseline onto a
        // branch the rest of the flow doesn't know about.
        let _ = run(
            "git",
            &["symbolic-ref", "HEAD", "refs/heads/main"],
            folder,
            Duration::from_secs(5),
        )
        .await;
        if let Some(fb) = feature_branch {
            // Baseline on main carries ONLY the .gitignore so the PR diff is the
            // real work, not gitignore noise. The feature branch (carved next)
            // captures everything else; the dirty-commit step below writes a
            // conventional AI message. Parity with create_pr_via_gh. The
            // `--allow-empty` covers a repo with no .gitignore to stage.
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
            if rc != 0 {
                return Some(json!({
                    "ok": false, "code": "INITIAL_COMMIT_FAILED",
                    "error": err.trim()
                }));
            }
            let (rc, _, err) = run(
                "git",
                &["checkout", "-B", fb],
                folder,
                Duration::from_secs(10),
            )
            .await;
            if rc != 0 {
                return Some(json!({
                    "ok": false, "code": "CARVE_FAILED",
                    "error": err.trim()
                }));
            }
            // Work files stay UNCOMMITTED on the feature branch → committed with
            // a conventional AI message by the dirty-commit step below (no more
            // static "Initial commit" / `--allow-empty` churn).
        } else {
            // No feature branch: stage the .gitignore as a chore baseline on the
            // current (main) branch; the dirty-commit step commits the rest with
            // a conventional message.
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
            if rc != 0 {
                return Some(json!({
                    "ok": false, "code": "INITIAL_COMMIT_FAILED",
                    "error": err.trim()
                }));
            }
        }
    } else if let Some(fb) = feature_branch {
        // Repo already has commits — carve only when we're not on it.
        let (rc, cur_out, _) = run(
            "git",
            &["rev-parse", "--abbrev-ref", "HEAD"],
            folder,
            Duration::from_secs(5),
        )
        .await;
        if rc == 0 && cur_out.trim() != fb {
            let (rc, _, err) = run(
                "git",
                &["checkout", "-B", fb],
                folder,
                Duration::from_secs(10),
            )
            .await;
            if rc != 0 {
                return Some(json!({
                    "ok": false, "code": "CARVE_FAILED",
                    "error": err.trim()
                }));
            }
        }
    }
    // Auto-commit dirty working tree (same AI message as gh path).
    let (_, dirty_out, _) = run(
        "git",
        &["status", "--porcelain"],
        folder,
        Duration::from_secs(10),
    )
    .await;
    if !dirty_out.trim().is_empty() {
        let (rc, _, err) = run_as(
            profile,
            "git",
            &["add", "-A"],
            folder,
            Duration::from_secs(120),
        )
        .await;
        if rc != 0 {
            return Some(json!({
                "ok": false, "code": "ADD_FAILED",
                "error": err.trim()
            }));
        }
        let msg_val = super::ai_git::generate_commit_message(
            folder.to_string_lossy().into_owned(),
            tool.map(String::from),
            false,
        )
        .await;
        let msg = msg_val
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| "Working session updates".to_string());
        let commit_msg = with_fleetify_trailer(&msg, attribution);
        let (rc, _, err) = run_as(
            profile,
            "git",
            &["commit", "-m", &commit_msg],
            folder,
            Duration::from_secs(60),
        )
        .await;
        if rc != 0 {
            return Some(json!({
                "ok": false, "code": "COMMIT_FAILED",
                "error": err.trim()
            }));
        }
    }
    None
}

/// One line of `create_pr_via_gh`'s trace, which is logged and handed back
/// to the renderer when a step fails: `ok · <label> · <detail>`, the detail
/// cut to 200 characters. The detail goes without the credentials a remote
/// URL in it can hold (`https://user:token@…`), removed before the cut so
/// that a URL cut short keeps none of them.
fn trace_line(label: &str, ok: bool, detail: &str) -> String {
    let status = if ok { "ok" } else { "FAIL" };
    let detail: String = redact_url_credentials(detail).chars().take(200).collect();
    if detail.is_empty() {
        format!("{status} · {label}")
    } else {
        format!("{status} · {label} · {detail}")
    }
}

/// The reply when `create_pr_via_gh` stops: `code`, and an error with the
/// handler version, what failed (`label`), its message and the trace so far.
/// The message is git or gh output, so it goes without the credentials a
/// URL in it can hold ([`redact_url_credentials`]), as the trace lines do
/// ([`trace_line`]).
fn pr_failure(version: &str, code: &str, label: &str, msg: &str, trace: &[String]) -> Value {
    json!({
        "ok": false,
        "code": code,
        "error": format!(
            "[{version}] {label}: {}\n\nTrace:\n{}",
            redact_url_credentials(msg),
            trace.join("\n")
        ),
    })
}

/// Full faithful port of `createPRViaGh` from main.cjs. Validates and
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
        // AI-generated commit message via shell::ai_git. Falls back to
        // a static description when claude/codex/gemini CLIs aren't
        // available — never blocks the PR on a missing CLI.
        let is_initial = !owns_repo && !had_head;
        let msg = match super::ai_git::generate_commit_message(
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
        let summary = super::ai_git::generate_pr_summary(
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

/// Build the `gh pr list` argv for the repo-wide OPEN-PR store (`pr-store.ts` —
/// the Merge-box cross-PR switcher + branch-picker badges). State is **open**,
/// NOT `all`: the store only ever DISPLAYS open PRs (`openPrs`), and `--state
/// all` spends the `--limit` budget on closed/merged PRs first (gh sorts
/// newest-created first), so in a repo with a long PR history the older OPEN
/// PRs fall outside the newest-N window and silently never reach the switcher
/// (e.g. with 200+ total PRs and `--limit 100`, open PR #2 is dropped). Mirrors
/// the REST path's `state=open` (`github_pr::build_list_prs_request`).
fn list_prs_argv(limit_str: &str) -> Vec<&str> {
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
const PR_VIEW_FIELDS: &str =
    "number,url,state,mergeable,mergeStateStatus,isDraft,baseRefName,headRefName,\
                              statusCheckRollup,comments";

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
fn gh_rerun_err(err: &str) -> Value {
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
fn parse_pr_number(url: &str) -> Option<u64> {
    url.rsplit_once("/pull/")
        .and_then(|(_, rest)| rest.split('/').next())
        .and_then(|n| n.parse::<u64>().ok())
}

async fn detect_default_branch(folder: &Path) -> Option<String> {
    // 1. User-set per-repo override (`git config fleetify.baseBranch`) —
    //    the "Create new main branch" picker action writes this so the
    //    UI / Create-PR / branch carve all converge on the chosen base
    //    without touching the actual remote `HEAD` ref or collaborators'
    //    clones. Only honour it when the branch still exists locally.
    let (rc, out, _) = git(&["config", "--get", "fleetify.baseBranch"], folder).await;
    if rc == 0 && fleetify_core::git::is_valid_branch_name(out.trim()) {
        let candidate = out.trim().to_string();
        let (rc_v, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{candidate}"),
            ],
            folder,
        )
        .await;
        if rc_v == 0 {
            return Some(candidate);
        }
    }
    // 2. Server-declared default via origin/HEAD.
    let (rc, out, _) = git(
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        folder,
    )
    .await;
    if rc == 0 && !out.trim().is_empty() {
        let v = out.trim();
        let name = v
            .split_once('/')
            .map(|(_, b)| b.to_string())
            .unwrap_or_else(|| v.to_string());
        if fleetify_core::git::is_valid_branch_name(&name) {
            return Some(name);
        }
    }
    // 3. Local fallbacks.
    for c in ["main", "master"] {
        let (rc2, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{c}"),
            ],
            folder,
        )
        .await;
        if rc2 == 0 {
            return Some(c.into());
        }
    }
    None
}

/// Create (or reuse) a branch and pin it as this clone's logical base
/// via `git config fleetify.baseBranch`. Drives the "Create new main
/// branch" picker action: nondestructive — does not push, rename, or
/// touch `refs/remotes/origin/HEAD`, so collaborators / the GitHub
/// repo's default branch stay exactly as they were.
///
/// • If `new_branch` already exists, just promote it.
/// • Otherwise carve it from the currently-detected base (or `HEAD`
///   if there isn't one yet — a fresh repo with no remote).
pub async fn set_base_branch(folder: &Path, new_branch: &str) -> Value {
    let trimmed = new_branch.trim();
    if trimmed.is_empty() {
        return json!({ "ok": false, "error": "branch name is required" });
    }
    // Git's branch-name rules, checked here so the user gets a clear
    // message instead of git's terse one, and so no name reaches git as an
    // option.
    if let Some(bad) = bad_branch_name(trimmed) {
        return bad;
    }

    let (rc_exists, _, _) = git(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{trimmed}"),
        ],
        folder,
    )
    .await;
    if rc_exists != 0 {
        // Carve from the currently-detected base, or HEAD as a last
        // resort. Falling back to HEAD covers the "fresh init, no remote,
        // no main yet" case — gives the user *something* to branch off.
        let from = detect_default_branch(folder)
            .await
            .unwrap_or_else(|| "HEAD".to_string());
        let (rc, _, err) = git(&["branch", "--end-of-options", trimmed, &from], folder).await;
        if rc != 0 {
            return json!({
                "ok": false,
                "error": format!("git branch {trimmed} {from}: {}", err.trim())
            });
        }
    }
    let (rc_cfg, _, err) = git(&["config", "fleetify.baseBranch", trimmed], folder).await;
    if rc_cfg != 0 {
        return json!({
            "ok": false,
            "error": format!("git config fleetify.baseBranch: {}", err.trim())
        });
    }
    json!({ "ok": true, "base": trimmed })
}

/// `git fetch origin` + checkout base + ff-pull + return to original branch
/// (parity with main.cjs's syncMain — refreshes the local base branch
/// without leaving the user stranded on it).
pub async fn sync_main(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    let prev = current_branch_str(folder)
        .await
        .unwrap_or_else(|| "HEAD".to_string());
    // All the network work happens here, before any checkout. A `pull`
    // between the two checkouts went to the network again under the 8 s
    // local cap; on a timeout the restoring checkout then ran while the
    // pull was still going.
    // Sync is the user's (their click, or the one their Merge leads to):
    // their ssh command, credentials and hooks, as in a terminal.
    let user = GitProfile::UserAction;
    let (rcf, _o, errf) =
        run_network(user, &["fetch", "origin"], folder, NETWORK_GIT_TIMEOUT).await;
    if rcf != 0 {
        return json!({ "ok": false, "error": format!("fetch: {}", errf.trim()) });
    }
    let (rcc, _o, errc) = user_git(&["checkout", "--end-of-options", base, "--"], folder).await;
    if rcc != 0 {
        return json!({ "ok": false, "error": format!("checkout {base}: {}", errc.trim()) });
    }
    let upstream = format!("origin/{base}");
    let (rcp, _o, errp) = user_git(
        &["merge", "--ff-only", "--end-of-options", &upstream],
        folder,
    )
    .await;
    let restore = ["checkout", "--end-of-options", &prev, "--"];
    if rcp != 0 {
        let _ = user_git(&restore, folder).await;
        return json!({ "ok": false, "error": format!("merge --ff-only {upstream}: {}", errp.trim()) });
    }
    let _ = user_git(&restore, folder).await;
    json!({ "ok": true, "base": base, "prevBranch": prev })
}

/// Best-effort `git fetch origin <base>` (fetch-only, NO checkout) so the
/// renderer's `baseBehind` indicator reflects the latest remote without the
/// heavier `sync_main` (which checks out + pulls). Drives the on-focus refresh
/// behind the standalone "Sync <base>" action. Failure is reported but
/// non-fatal — an offline / no-remote repo just leaves baseBehind unchanged.
pub async fn fetch_base(folder: &Path, base: &str) -> Value {
    if let Some(bad) = bad_branch_name(base) {
        return bad;
    }
    let (rc, _o, err) = run_network(
        GitProfile::Fleetify,
        &["fetch", "--end-of-options", "origin", base],
        folder,
        Duration::from_secs(8),
    )
    .await;
    if rc != 0 {
        return json!({ "ok": false, "error": err.trim() });
    }
    json!({ "ok": true })
}

/// Carve a new feature branch from `base`. Best-effort fetches the
/// latest `origin/<base>` first so the new branch starts at the freshest
/// commit instead of a stale local base — equivalent semantically to
/// "merge main into the new branch" without needing the local base to
/// be clean or fast-forward-able. Falls back to the local base when
/// origin is missing / offline / the fetch fails. `--no-track` keeps
/// the feature branch from latching onto origin/main and pulling main
/// commits on a later `git pull`.
pub async fn carve_next_round(folder: &Path, branch: &str, base: &str) -> Value {
    // Try to refresh the base from origin. Failure is non-fatal — `origin`
    // may not exist yet (fresh repo, no remote), the fetch may time out,
    // or the user may be offline. We just decide downstream whether to
    // carve from origin/<base> (if rev-parse confirms the ref landed) or
    // fall back to local <base>.
    if let Some(bad) = bad_branch_name(branch).or_else(|| bad_branch_name(base)) {
        return bad;
    }
    let _ = run_network(
        GitProfile::Fleetify,
        &["fetch", "--end-of-options", "origin", base],
        folder,
        Duration::from_secs(8),
    )
    .await;
    let (rc_ref, _, _) = git(
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{base}"),
        ],
        folder,
    )
    .await;
    let fetched_remote = rc_ref == 0;
    let from = if fetched_remote {
        format!("origin/{base}")
    } else {
        base.to_string()
    };

    // This runs on its own, so a filter of the repo's own doesn't run, and a
    // checkout that rewrites a file it applies to would stop halfway.
    if let Some(driver) = own_filter_in_the_way(folder, &from).await {
        return json!({
            "ok": false,
            "error": format!(
                "The filter \"{driver}\" comes from this repository's own git config, and \
                 Fleetify runs no command from a repository's config on its own. Starting the \
                 next round would check out files it applies to, so Fleetify stopped before \
                 changing anything. Switch to the new branch from a terminal."
            ),
        });
    }
    let (rc, _o, err) = git(
        &[
            "checkout",
            "--no-track",
            "-b",
            branch,
            "--end-of-options",
            &from,
            "--",
        ],
        folder,
    )
    .await;
    if rc == 0 {
        json!({
            "ok": true,
            "branch": branch,
            "base": base,
            "fetchedRemote": fetched_remote,
        })
    } else {
        json!({ "ok": false, "error": err.trim() })
    }
}

/// Detect common pre-PR issues (parity with preflightCheck). Reports but
/// does not fix; the renderer surfaces fixes through `applyPreflightFix`
/// (Phase 2 follow-up).
pub async fn preflight_check(folder: &Path) -> Value {
    let mut issues: Vec<Value> = Vec::new();
    let path = folder.to_string_lossy().to_string();
    if !fleetify_backend::services::worktree::is_git_repo(&path).await {
        issues.push(json!({
            "type": "not-a-repo",
            "message": "Not a git repository.",
            "suggestion": "Run gitEnsureRepo to initialize."
        }));
        return json!({ "ok": false, "issues": issues });
    }
    let (rc_top, root, _) = git(&["rev-parse", "--show-toplevel"], folder).await;
    if rc_top == 0 {
        let g = std::path::Path::new(root.trim()).join(".git");
        if g.join("REBASE_HEAD").exists()
            || g.join("rebase-merge").is_dir()
            || g.join("rebase-apply").is_dir()
        {
            issues.push(json!({
                "type": "mid-rebase",
                "message": "Repository is in the middle of a rebase.",
                "suggestion": "Run `git rebase --continue` or `git rebase --abort`."
            }));
        }
        if g.join("MERGE_HEAD").exists() {
            issues.push(json!({
                "type": "mid-merge",
                "message": "Repository is in the middle of a merge.",
                "suggestion": "Run `git merge --continue` or `git merge --abort`."
            }));
        }
    }
    if current_branch_str(folder).await.is_none() {
        issues.push(json!({
            "type": "detached-head",
            "message": "HEAD is detached.",
            "suggestion": "Check out a branch before creating a PR."
        }));
    }
    let (rc_h, _o, _e) = git(&["rev-parse", "HEAD"], folder).await;
    if rc_h != 0 {
        issues.push(json!({
            "type": "nested-no-commits",
            "message": "No commits in this repository yet.",
            "suggestion": "Commit at least one file before creating a PR."
        }));
    }
    json!({ "ok": issues.is_empty(), "issues": issues })
}

pub(crate) async fn current_branch_str(folder: &Path) -> Option<String> {
    let (rc, out, _) = git(&["rev-parse", "--abbrev-ref", "HEAD"], folder).await;
    let v = out.trim().to_string();
    if rc != 0 || v.is_empty() || v == "HEAD" {
        None
    } else {
        Some(v)
    }
}

/// `git@github.com:foo/bar.git` → `https://github.com/foo/bar.git` (parity
/// with the Electron `gitContextHandlers` shape; HTTPS already passes through).
fn ssh_to_https(url: &str) -> String {
    let u = url.trim();
    if let Some(rest) = u.strip_prefix("git@") {
        if let Some((host, path)) = rest.split_once(':') {
            return format!("https://{host}/{path}");
        }
    }
    u.to_string()
}

#[cfg(test)]
mod tests {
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
        let server =
            fleetify_backend::services::git_http_test::GitHttpServer::start(root, TOKEN).await;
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

        let refused =
            ensure_repo_for_link(&sub, "t", None, None, None, false, GitProfile::UserAction)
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
        let trap =
            fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("w"));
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
        let trap =
            fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("t"));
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
        let r =
            crate::shell::ipc::git_apply_recovery(folder, "set-upstream".into(), None, None).await;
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
        let trap =
            fleetify_core::git::trap::TrapRepo::create_without_filters(&tmp.path().join("t"));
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
            if fleetify_backend::services::worktree::is_git_repo(&tmp.path().to_string_lossy())
                .await
            {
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
}
