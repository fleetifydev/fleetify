//! Finding git and gh, whether gh is signed in, and the main worktree of a
//! linked one.

use super::*;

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
pub(super) fn gh_bin() -> String {
    resolve_gh()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_else(|| "gh".into())
}

pub(super) async fn gh(args: &[&str], cwd: &Path) -> (i32, String, String) {
    gh_as(GitProfile::Fleetify, args, cwd).await
}

/// [`gh`], with `profile` for the git it runs.
pub(super) async fn gh_as(profile: GitProfile, args: &[&str], cwd: &Path) -> (i32, String, String) {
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
/// the user authed via `gh` rather than the Fleetify OAuth link, and by GitHub's
/// MCP servers when the user chose the GitHub CLI.
///
/// gh's own sign-in: not run through [`gh`], which sets `GH_TOKEN` to the
/// Fleetify OAuth link's token, and `gh auth token` would print that instead.
pub async fn gh_auth_token() -> Option<String> {
    resolve_gh()?;
    let mut cmd = tokio_command(gh_bin());
    cmd.args(["auth", "token"])
        .stdin(std::process::Stdio::null())
        .env("GH_PROMPT_DISABLED", "1");
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if tok.is_empty() {
        None
    } else {
        Some(tok)
    }
}
