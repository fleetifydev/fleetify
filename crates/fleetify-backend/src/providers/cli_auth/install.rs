//! Where the agents whose installers leave their binary off a GUI app's
//! PATH put it. Detection, login and the bridges' spawns all resolve these
//! binaries here, so they agree.

use fleetify_core::user_home;

use super::*;

/// Resolve the `agy` binary: PATH first, then where the official installers
/// put it without updating a running GUI's PATH (`~/.local/bin/agy` from
/// install.sh, `%LOCALAPPDATA%\agy\bin\agy.exe` from install.ps1). Shared
/// with the Settings scan, so detection and spawn agree.
pub fn resolve_agy_bin() -> Option<String> {
    if let Ok(p) = which::which("agy") {
        return Some(p.to_string_lossy().into_owned());
    }
    let candidate = if cfg!(windows) {
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(|d| PathBuf::from(d).join("agy").join("bin").join("agy.exe"))
    } else {
        Some(user_home().join(".local").join("bin").join("agy"))
    };
    candidate
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Resolve the Cursor CLI binary path. Tries PATH (`cursor-agent`, then the
/// generic `agent` alias), then the off-PATH locations the installer writes:
/// `%LOCALAPPDATA%\cursor-agent\cursor-agent.cmd` on Windows (the installer
/// does NOT add this dir to PATH — verified), `~/.local/bin/{cursor-agent,agent}`
/// on Unix. Returns an absolute path, or `None` when not installed (the caller
/// surfaces an install hint). Shared with `routers::providers` scan detection.
pub fn resolve_cursor_bin() -> Option<String> {
    if let Ok(p) = which::which("cursor-agent") {
        return Some(p.to_string_lossy().into_owned());
    }
    // `agent` is a generic name other CLIs claim too (Grok's installer links
    // `~/.local/bin/agent` to the Grok binary), so it only counts when it
    // resolves into Cursor's own install.
    if let Ok(p) = which::which("agent") {
        if is_cursor_install(&p) {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = std::path::Path::new(&local)
            .join("cursor-agent")
            .join("cursor-agent.cmd");
        if p.exists() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    for name in ["cursor-agent", "agent"] {
        let p = std::path::Path::new(&home)
            .join(".local")
            .join("bin")
            .join(name);
        if p.exists() && (name == "cursor-agent" || is_cursor_install(&p)) {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

/// Does `path` (after following symlinks) live in Cursor's install, e.g.
/// `~/.local/share/cursor-agent/versions/<v>/cursor-agent` or
/// `%LOCALAPPDATA%\cursor-agent\agent.cmd`?
fn is_cursor_install(path: &std::path::Path) -> bool {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    real.components().any(|c| {
        c.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case("cursor-agent")
    })
}

/// Resolve the standalone GitHub Copilot CLI binary (`copilot`, installed via
/// `npm install -g @github/copilot`). Tries PATH first — the `which` crate
/// honours Windows PATHEXT, so it finds the `.cmd`/`.ps1` shims npm writes —
/// then the common install dirs a GUI-launched process's minimal PATH
/// frequently misses (npm global bin, Homebrew, `~/.local/bin`, and the winget
/// shim dir). Returns an absolute path, or `None` when not installed. Shared by
/// the bridge spawn and `routers::providers` scan detection so they agree
/// (mirrors `cursor::resolve_cursor_bin`).
pub fn resolve_copilot_bin() -> Option<String> {
    // 1. PATH (PATHEXT-aware on Windows via the `which` crate).
    if let Ok(p) = which::which("copilot") {
        return Some(p.to_string_lossy().into_owned());
    }
    // 2. Off-PATH install locations a GUI process's minimal PATH often lacks.
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let npm = std::path::Path::new(&appdata).join("npm");
            for f in ["copilot.cmd", "copilot.ps1", "copilot.exe", "copilot"] {
                candidates.push(npm.join(f));
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let winget = std::path::Path::new(&local)
                .join("Microsoft")
                .join("WinGet");
            // winget's shim dir (present only when it links the package).
            candidates.push(winget.join("Links").join("copilot.exe"));
            // `winget install GitHub.Copilot` drops the real exe under
            // WinGet\Packages\GitHub.Copilot_<hash>\copilot.exe and does NOT
            // always create a Links shim (verified on a live install), so scan
            // the package dir directly. The `<hash>` suffix varies, hence the
            // prefix match + a one-level descent (winget sometimes nests by
            // version).
            if let Ok(entries) = std::fs::read_dir(winget.join("Packages")) {
                for entry in entries.flatten() {
                    if !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("GitHub.Copilot")
                    {
                        continue;
                    }
                    let dir = entry.path();
                    candidates.push(dir.join("copilot.exe"));
                    if let Ok(sub) = std::fs::read_dir(&dir) {
                        for s in sub.flatten() {
                            candidates.push(s.path().join("copilot.exe"));
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        for base in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
            candidates.push(std::path::Path::new(base).join("copilot"));
        }
        if let Ok(home) = std::env::var("HOME") {
            let h = std::path::Path::new(&home);
            candidates.push(h.join(".local").join("bin").join("copilot"));
            candidates.push(h.join(".npm-global").join("bin").join("copilot"));
            candidates.push(h.join("node_modules").join(".bin").join("copilot"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Resolve the Grok Build CLI binary path across operating systems. xAI's
/// installer targets differ: the native installer writes `~/.grok/bin/grok`
/// (`grok.exe` on Windows), while the `curl … | bash` path writes
/// `~/.local/bin/grok`. A GUI-launched app's inherited PATH often lacks both
/// dirs, so we probe the known install locations first, then fall back to PATH
/// (`which grok`), then the bare name `"grok"` (handled by the caller's spawn).
/// Returns an absolute path when found, else `None` (caller surfaces a hint).
pub fn resolve_grok_bin() -> Option<String> {
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let home = std::path::Path::new(&home);
        let exe = if cfg!(windows) { "grok.exe" } else { "grok" };
        // `.grok/bin` (current native installer, incl. Windows) before the
        // legacy `.local/bin` (curl|bash) target.
        for dir in [
            home.join(".grok").join("bin"),
            home.join(".local").join("bin"),
        ] {
            let p = dir.join(exe);
            if p.exists() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(p) = which::which("grok") {
        return Some(p.to_string_lossy().into_owned());
    }
    None
}

/// Resolve the `hermes` binary. Honors the `HERMES_ACP_COMMAND` override,
/// then PATH, then the off-PATH locations the installers write to without
/// updating a running GUI's PATH. Returns `None` if nothing is found.
pub fn resolve_hermes_bin() -> Option<String> {
    if let Ok(cmd) = std::env::var("HERMES_ACP_COMMAND") {
        if !cmd.trim().is_empty() {
            return Some(cmd);
        }
    }
    if let Ok(p) = which::which("hermes") {
        return Some(p.to_string_lossy().to_string());
    }
    if let Ok(p) = which::which("hermes-acp") {
        return Some(p.to_string_lossy().to_string());
    }
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = std::path::Path::new(&local).join("hermes");
        candidates.push(
            base.join("hermes-agent")
                .join("venv")
                .join("Scripts")
                .join("hermes.exe"),
        );
        candidates.push(base.join("Scripts").join("hermes.exe"));
        candidates.push(base.join("hermes.exe"));
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        let h = std::path::Path::new(&home);
        candidates.push(h.join(".local").join("bin").join("hermes"));
        candidates.push(
            h.join(".hermes")
                .join("hermes-agent")
                .join("venv")
                .join("bin")
                .join("hermes"),
        );
        candidates.push(std::path::PathBuf::from("/usr/local/bin/hermes"));
    }
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().to_string())
}

/// Resolve an agent's binary the way its bridge does, so detection, login
/// and spawn agree. `None` when it isn't installed. The Antigravity SDK is a
/// Python module, not a binary: see [`detect_install`].
pub fn resolve_bin(id: &str, bin: &str) -> Option<String> {
    match id {
        "antigravity-cli" => resolve_agy_bin(),
        "cursor-cli" => resolve_cursor_bin(),
        "github-copilot" => resolve_copilot_bin(),
        "hermes-agent" => resolve_hermes_bin(),
        "grok-build" => resolve_grok_bin(),
        _ if bin.is_empty() => None,
        _ => which::which(bin)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                installer_paths(id, &fleetify_core::user_home())
                    .into_iter()
                    .find(|p| is_runnable(p))
                    .map(|p| p.to_string_lossy().into_owned())
            }),
    }
}

/// The sign-in command for a person to type in their own terminal: the
/// catalog's `login_hint`, its binary spelled out as the full path Fleetify
/// found it at when that isn't on the PATH (OpenClaw's rootless installer
/// leaves `~/.openclaw/bin` off it), so the command works as shown.
pub fn terminal_login_hint(spec: &ProviderSpec, resolved: Option<&str>) -> String {
    let on_path = !spec.bin.is_empty() && which::which(spec.bin).is_ok();
    hint_with_path(
        spec.login_hint,
        spec.bin,
        if on_path { None } else { resolved },
    )
}

/// `hint` with its leading `bin` replaced by `off_path`, when there is one.
pub(super) fn hint_with_path(hint: &str, bin: &str, off_path: Option<&str>) -> String {
    let (Some(path), Some(rest)) = (off_path, hint.strip_prefix(bin)) else {
        return hint.to_string();
    };
    if bin.is_empty() || !(rest.is_empty() || rest.starts_with(' ')) {
        return hint.to_string();
    }
    format!("{}{rest}", shell_word(path))
}

/// `path` as one word a terminal runs: quoted when it holds a space or a
/// shell metacharacter (behind PowerShell's call operator on Windows).
pub(super) fn shell_word(path: &str) -> String {
    shell_word_for(path, cfg!(windows))
}

/// [`shell_word`] for a POSIX shell or PowerShell. Only characters neither
/// interprets stay bare; anything else is single-quoted, which both take
/// literally (a POSIX shell would read a bare `\`, PowerShell a `$` inside
/// double quotes).
pub(super) fn shell_word_for(path: &str, windows: bool) -> String {
    let plain =
        |c: char| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c) || (windows && c == '\\');
    if path.chars().all(plain) {
        path.to_string()
    } else if windows {
        format!("& '{}'", path.replace('\'', "''"))
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// A file this user can run: on Unix, one with an execute bit, so a stale
/// non-executable candidate doesn't shadow a working one after it.
pub(super) fn is_runnable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Where an agent's own installer puts its binary, for when that dir isn't
/// on the PATH a desktop app inherits (a GUI login session often lacks
/// `~/.local/bin`, and Kilo's installer uses `~/.kilo/bin`).
pub(super) fn installer_paths(id: &str, home: &Path) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        match id {
            "oh-my-pi" => vec![local.join("omp").join("omp.exe")],
            "qwen-code" => vec![local.join("qwen-code").join("bin").join("qwen.cmd")],
            "goose" => vec![home.join(".local").join("bin").join("goose.exe")],
            "kilo-cli" => vec![home.join(".kilo").join("bin").join("kilo.exe")],
            "pi-agent" => vec![home.join(".pi").join("agent").join("pi.cmd")],
            _ => Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        let local_bin = home.join(".local").join("bin");
        match id {
            "kilo-cli" => vec![home.join(".kilo/bin/kilo"), local_bin.join("kilo")],
            "kiro-cli" => vec![local_bin.join("kiro-cli")],
            "oh-my-pi" => vec![local_bin.join("omp")],
            "goose" => vec![local_bin.join("goose")],
            "qwen-code" => vec![local_bin.join("qwen")],
            "pi-agent" => vec![home.join(".pi/agent/bin/pi"), local_bin.join("pi")],
            "openclaw" => vec![
                home.join(".openclaw/bin/openclaw"),
                local_bin.join("openclaw"),
            ],
            _ => Vec::new(),
        }
    }
}

/// The path that proves `spec` is installed: its binary, or for the
/// Antigravity SDK the Python interpreter that can import it.
pub async fn detect_install(spec: &ProviderSpec) -> Option<String> {
    if spec.id == "antigravity-sdk" {
        let probe = python_module_installed("google.antigravity").await;
        return if probe.installed { probe.path } else { None };
    }
    resolve_bin(spec.id, spec.bin)
}

/// Shape of the python_module_installed probe result.
pub struct PythonProbe {
    pub installed: bool,
    pub path: Option<String>,
}

/// Resolve the first Python interpreter on PATH that actually executes
/// successfully (exit-success on `--version`). This filters out the
/// Microsoft Store stub on Windows (`python3.exe` / `python.exe` in
/// `%LOCALAPPDATA%\Microsoft\WindowsApps\`) which is on PATH and passes
/// `which::which` but exits non-zero when run without the Store package
/// installed behind it.
pub(super) async fn working_python_path() -> Option<String> {
    for name in &["python3", "python", "py"] {
        let Ok(path) = which::which(name) else {
            continue;
        };
        let path = path.to_string_lossy().into_owned();
        if runs_version(&path, VERSION_PROBE_TIMEOUT).await {
            return Some(path);
        }
    }
    None
}

/// Longest a `--version` probe may take.
pub(super) const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether `program --version` exits successfully within `timeout`. Stdin
/// is closed and the child is killed when time runs out, so a program
/// that waits for input or hangs can't stall the caller (the providers
/// scan runs this for the Antigravity SDK's Python).
pub(super) async fn runs_version(program: &str, timeout: Duration) -> bool {
    let status = tokio_command(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(tokio::time::timeout(timeout, status).await, Ok(Ok(s)) if s.success())
}

/// Probe whether `module` is importable under the first Python we can
/// resolve. Honours FLEETIFY_EMBEDDED_PYTHON for forward-compat with a
/// bundled interpreter. 5-second timeout — startup + stdlib import is
/// sub-second on real machines. It runs in the user's private helper folder
/// ([`fleetify_core::helper_cwd`]); when that can't be had, the module
/// counts as missing.
pub async fn python_module_installed(module: &str) -> PythonProbe {
    let python_path: Option<String> = match std::env::var("FLEETIFY_EMBEDDED_PYTHON") {
        Ok(p) if std::path::Path::new(&p).exists() => Some(p),
        _ => working_python_path().await,
    };
    let Some(py) = python_path else {
        return PythonProbe {
            installed: false,
            path: None,
        };
    };
    let cwd = match fleetify_core::helper_cwd::helper_cwd() {
        Ok(cwd) => cwd,
        Err(e) => {
            tracing::warn!("python module probe: helper folder: {e}");
            return PythonProbe {
                installed: false,
                path: Some(py),
            };
        }
    };
    let installed = tokio::time::timeout(
        Duration::from_secs(5),
        module_probe_command(&py, module, &cwd).status(),
    )
    .await
    .map(|r| r.map(|s| s.success()).unwrap_or(false))
    .unwrap_or(false);
    PythonProbe {
        installed,
        path: Some(py),
    }
}

/// The command that imports `module` under the Python `py`, in `cwd`, and
/// exits 0 when that works.
///
/// It runs in isolated mode (`-I`): no module comes from the folder it runs
/// in, nor from `PYTHONPATH` or the other `PYTHON*` variables. Isolated mode
/// also leaves out the user's site-packages, where Fleetify's own installer
/// puts the Antigravity SDK (`pip install --user`), so the script adds them
/// back before it imports `module`.
pub(super) fn module_probe_command(py: &str, module: &str, cwd: &Path) -> tokio::process::Command {
    let script = format!(
        "import site\n\
         site.addsitedir(site.getusersitepackages())\n\
         import {module}\n"
    );
    let mut cmd = tokio_command(py);
    cmd.args(["-I", "-c", &script])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // Without it a timed-out import kept running in the background.
        .kill_on_drop(true);
    cmd
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Grok's installer links `~/.local/bin/agent` to the Grok binary; that
    /// must not read as Cursor being installed.
    #[test]
    fn agent_alias_counts_only_inside_cursors_install() {
        let t = tempfile::tempdir().unwrap();
        let grok = t.path().join(".grok/downloads/grok-linux-x86_64");
        std::fs::create_dir_all(grok.parent().unwrap()).unwrap();
        std::fs::write(&grok, "").unwrap();
        let grok_alias = t.path().join("grok-agent");
        std::os::unix::fs::symlink(&grok, &grok_alias).unwrap();
        assert!(!is_cursor_install(&grok_alias));

        let cursor = t
            .path()
            .join(".local/share/cursor-agent/versions/2026.05.28/cursor-agent");
        std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        std::fs::write(&cursor, "").unwrap();
        let cursor_alias = t.path().join("cursor-alias");
        std::os::unix::fs::symlink(&cursor, &cursor_alias).unwrap();
        assert!(is_cursor_install(&cursor_alias));
    }
}
