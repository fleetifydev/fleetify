//! Installers for the agent CLIs, Ollama and the Python runtime.

// ── shell:* installers ────────────────────────────────────────────
// `installProvider(toolKey)` shells out to `npm install -g <pkg>`.
// `installOllama()` runs the platform's official installer; on any
// failure we open https://ollama.com/download in the browser so the
// user has a path forward.

const NPM_PROVIDER_PKG: &[(&str, &str)] = &[
    // Key is the provider id ("claude-code"); the npm package name keeps its
    // own spelling. The installed binary is still `claude`.
    ("claude-code", "@anthropic-ai/claude-code"),
    ("codex-cli", "@openai/codex"),
    ("kimi-code", "@moonshot-ai/kimi-code"),
    // OpenCode and GitHub Copilot both ship cross-platform npm packages —
    // `npm install -g` is the documented all-OS install for each.
    ("opencode", "opencode-ai"),
    ("github-copilot", "@github/copilot"),
    ("kilo-cli", "@kilocode/cli"),
    ("cline-cli", "cline"),
    ("qwen-code", "@qwen-code/qwen-code"),
    ("pi-agent", "@earendil-works/pi-coding-agent"),
];

/// npm packages whose documented install skips their lifecycle scripts
/// (Pi: `npm install -g --ignore-scripts …`).
const NPM_IGNORE_SCRIPTS: &[&str] = &["pi-agent"];

/// Agents that ship their own installer script: `(id, Windows PowerShell,
/// macOS/Linux sh)`. Each runs unattended — Goose's `CONFIGURE=false` and
/// OpenClaw's `-NoOnboard` skip the setup wizards they'd otherwise open in a
/// terminal nobody sees, and OpenClaw's rootless `install-cli.sh` brings its
/// own Node under `~/.openclaw` instead of upgrading the system's through
/// sudo — and matches the catalog's `install_hints`.
const SCRIPT_PROVIDER_INSTALLERS: &[(&str, &str, &str)] = &[
    (
        "goose",
        "$env:CONFIGURE='false'; irm https://raw.githubusercontent.com/aaif-goose/goose/main/download_cli.ps1 | iex",
        "curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | CONFIGURE=false bash",
    ),
    (
        "kiro-cli",
        "irm 'https://cli.kiro.dev/install.ps1' | iex",
        "curl -fsSL https://cli.kiro.dev/install | bash",
    ),
    (
        "oh-my-pi",
        "irm https://omp.sh/install.ps1 | iex",
        "curl -fsSL https://omp.sh/install | sh",
    ),
    (
        "openclaw",
        "& ([scriptblock]::Create((iwr -useb https://openclaw.ai/install.ps1))) -NoOnboard",
        "curl -fsSL --proto '=https' --tlsv1.2 https://openclaw.ai/install-cli.sh | bash",
    ),
];

/// `script` run so a failed download fails the install: in `curl … | sh`,
/// a `curl` error leaves the shell an empty script, which exits 0.
fn with_pipefail(script: &str) -> String {
    format!("set -o pipefail; {script}")
}

/// Map a spawned shell-installer's `Output` into the renderer's
/// `{success, ...}` envelope. Shared by the script-based CLI installers
/// (Cursor, Hermes) that ship outside npm.
fn shell_installer_result(
    res: std::io::Result<std::process::Output>,
    label: &str,
) -> serde_json::Value {
    match res {
        Ok(o) if o.status.success() => serde_json::json!({
            "success": true,
            "out": String::from_utf8_lossy(&o.stdout).trim().to_string()
        }),
        Ok(o) => serde_json::json!({
            "success": false,
            "error": String::from_utf8_lossy(&o.stderr).trim().to_string()
        }),
        Err(e) => serde_json::json!({
            "success": false,
            "error": format!("{label} installer spawn failed: {e}")
        }),
    }
}

#[tauri::command]
pub async fn shell_install_provider(tool_key: String) -> serde_json::Value {
    // Antigravity SDK installs via pip — a different runner than every
    // other provider in the catalog. We invoke `pip install --user
    // google-antigravity` against the SAME Python interpreter the bridge
    // will later spawn for dispatch, so install + dispatch agree on the
    // site-packages set. `--user` is what makes this work without an
    // elevated shell on Windows AND without tripping PEP 668's "externally
    // managed" guard on recent macOS / Debian / Ubuntu Pythons.
    if tool_key == "antigravity-sdk" {
        // System Python only. `FLEETIFY_EMBEDDED_PYTHON` is a
        // manual override the bridge already honours; we honour it here
        // too so the two halves can never disagree on the interpreter.
        let python: Option<String> = match std::env::var("FLEETIFY_EMBEDDED_PYTHON") {
            Ok(p) if std::path::Path::new(&p).exists() => Some(p),
            _ => ["python3", "python"]
                .iter()
                .find_map(|name| which::which(name).ok().map(|p| p.display().to_string())),
        };
        let Some(py) = python else {
            return serde_json::json!({
                "success": false,
                "error": "No Python interpreter found. Install Python 3.10+ first, then click Install again."
            });
        };
        let res = fleetify_core::process::tokio_command(&py)
            .args([
                "-m",
                "pip",
                "install",
                "--user",
                "--upgrade",
                "google-antigravity",
            ])
            .output()
            .await;
        return match res {
            Ok(o) if o.status.success() => serde_json::json!({
                "success": true,
                "out": String::from_utf8_lossy(&o.stdout).trim().to_string()
            }),
            Ok(o) => serde_json::json!({
                "success": false,
                "error": String::from_utf8_lossy(&o.stderr).trim().to_string()
            }),
            Err(e) => serde_json::json!({
                "success": false,
                "error": format!("pip spawn failed: {e}. Python path: {py}")
            }),
        };
    }
    // Antigravity ships as a Go binary outside npm — its installer is a
    // per-OS shell script (irm on Windows, curl|bash elsewhere). Mirror
    // the `shell_install_ollama` pattern so the renderer's Install button
    // works for it without an npm package.
    if tool_key == "antigravity-cli" {
        let res = if cfg!(windows) {
            fleetify_core::process::tokio_command("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "iex (irm https://antigravity.google/cli/install.ps1)",
                ])
                .output()
                .await
        } else {
            fleetify_core::process::tokio_command("sh")
                .args([
                    "-c",
                    "curl -fsSL https://antigravity.google/cli/install.sh | bash",
                ])
                .output()
                .await
        };
        return match res {
            Ok(o) if o.status.success() => serde_json::json!({
                "success": true,
                "out": String::from_utf8_lossy(&o.stdout).trim().to_string()
            }),
            Ok(o) => serde_json::json!({
                "success": false,
                "error": String::from_utf8_lossy(&o.stderr).trim().to_string()
            }),
            Err(e) => serde_json::json!({
                "success": false,
                "error": format!("antigravity installer spawn failed: {e}")
            }),
        };
    }
    // Cursor CLI ships a shell installer (no npm). Windows runs the
    // PowerShell one-liner with the win32 flag; macOS/Linux run the
    // curl|bash script. Commands mirror the catalog's cursor `install_hints`
    // so the Install button and the Settings-displayed command agree.
    if tool_key == "cursor-cli" {
        let res = if cfg!(windows) {
            fleetify_core::process::tokio_command("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "irm 'https://cursor.com/install?win32=true' | iex",
                ])
                .output()
                .await
        } else {
            fleetify_core::process::tokio_command("sh")
                .args(["-c", "curl https://cursor.com/install -fsS | bash"])
                .output()
                .await
        };
        return shell_installer_result(res, "cursor-cli");
    }
    // Hermes Agent installs via the official scripts at
    // hermes-agent.nousresearch.com (irm|iex on Windows, curl|bash on
    // Unix). Mirrors the catalog's hermes `install_hints`.
    if tool_key == "hermes-agent" {
        let res = if cfg!(windows) {
            fleetify_core::process::tokio_command("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "iex (irm https://hermes-agent.nousresearch.com/install.ps1)",
                ])
                .output()
                .await
        } else {
            fleetify_core::process::tokio_command("sh")
                .args([
                    "-c",
                    "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
                ])
                .output()
                .await
        };
        return shell_installer_result(res, "hermes-agent");
    }
    // Grok Build installs via xAI's scripts (irm|iex on Windows, curl|bash
    // on Unix), per its getting-started guide. Mirrors the catalog's grok
    // `install_hints`; without this branch Install answered "unknown
    // provider".
    if tool_key == "grok-build" {
        let res = if cfg!(windows) {
            fleetify_core::process::tokio_command("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "irm https://x.ai/cli/install.ps1 | iex",
                ])
                .output()
                .await
        } else {
            fleetify_core::process::tokio_command("sh")
                .args(["-c", "curl -fsSL https://x.ai/cli/install.sh | bash"])
                .output()
                .await
        };
        return shell_installer_result(res, "grok-build");
    }
    if let Some((_, windows, unix)) = SCRIPT_PROVIDER_INSTALLERS
        .iter()
        .find(|(id, _, _)| *id == tool_key)
    {
        let res = if cfg!(windows) {
            fleetify_core::process::tokio_command("powershell")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    windows,
                ])
                .output()
                .await
        } else {
            fleetify_core::process::tokio_command("bash")
                .args(["-c", &with_pipefail(unix)])
                .output()
                .await
        };
        return shell_installer_result(res, &tool_key);
    }
    let pkg = NPM_PROVIDER_PKG
        .iter()
        .find(|(k, _)| *k == tool_key)
        .map(|(_, p)| *p);
    let Some(pkg) = pkg else {
        return serde_json::json!({
            "success": false,
            "error": format!("unknown provider: {tool_key}")
        });
    };
    // Windows resolves `npm.cmd`; Unix resolves `npm` (no shell needed —
    // tokio::process honors PATHEXT on Windows for explicit `.cmd`).
    let bin = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let mut args = vec!["install", "--global"];
    if NPM_IGNORE_SCRIPTS.contains(&tool_key.as_str()) {
        args.push("--ignore-scripts");
    }
    args.push(pkg);
    let res = fleetify_core::process::tokio_command(bin)
        .args(&args)
        .output()
        .await;
    match res {
        Ok(o) if o.status.success() => serde_json::json!({
            "success": true,
            "out": String::from_utf8_lossy(&o.stdout).trim().to_string()
        }),
        Ok(o) => serde_json::json!({
            "success": false,
            "error": String::from_utf8_lossy(&o.stderr).trim().to_string()
        }),
        Err(e) => serde_json::json!({
            "success": false,
            "error": format!("npm spawn failed: {e}. Install Node.js / npm first.")
        }),
    }
}

#[tauri::command]
pub async fn shell_install_ollama() -> serde_json::Value {
    let download_url = "https://ollama.com/download";
    let res = if cfg!(windows) {
        fleetify_core::process::tokio_command("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "iex (irm https://ollama.com/install.ps1)",
            ])
            .output()
            .await
    } else {
        fleetify_core::process::tokio_command("sh")
            .args(["-c", "curl -fsSL https://ollama.com/install.sh | sh"])
            .output()
            .await
    };
    match res {
        Ok(o) if o.status.success() => serde_json::json!({ "ok": true }),
        _ => {
            let _ = fleetify_backend::open_external::open_url(download_url);
            serde_json::json!({
                "ok": false,
                "error": "installer did not complete; opened ollama.com/download"
            })
        }
    }
}

/// Probe whether Python is installed and report its version. Used by
/// the renderer to render a "Python required" affordance on the
/// Antigravity SDK tile before offering Setup.
#[tauri::command]
pub async fn shell_check_python_runtime() -> serde_json::Value {
    // Share the locator with `bridges::antigravity_sdk::resolve_python`
    // so the renderer's probe and the bridge's spawn agree on the same
    // interpreter — across PATH lookup, Windows Store reparse-shim
    // filtering, and platform-specific install-prefix fallbacks
    // (Homebrew, pyenv, %LOCALAPPDATA%\Programs\Python, etc.).
    let Some(py_path) = fleetify_backend::services::python_runtime::locate_python() else {
        return serde_json::json!({ "installed": false, "version": null, "path": null });
    };
    let py = py_path.display().to_string();
    // 3s timeout — `--version` is instant on every healthy Python; a
    // hang here usually means Windows Store python launcher, which we
    // treat as not-installed for our purposes (it never resolves a
    // real interpreter without an interactive install dialog).
    let res = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        fleetify_core::process::tokio_command(&py)
            .arg("--version")
            .output(),
    )
    .await;
    let version: Option<String> = match res {
        Ok(Ok(o)) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let s = if s.is_empty() {
                String::from_utf8_lossy(&o.stderr).trim().to_string()
            } else {
                s
            };
            s.strip_prefix("Python ").map(|v| v.to_string()).or(Some(s))
        }
        _ => None,
    };
    serde_json::json!({
        "installed": version.is_some(),
        "version": version,
        "path": py
    })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    /// A download that fails must fail the install, not leave the shell an
    /// empty script that "succeeds".
    #[cfg(unix)]
    #[test]
    fn a_failed_download_fails_the_script_install() {
        let run = |script: &str| {
            fleetify_core::process::command("bash")
                .args(["-c", script])
                .status()
                .unwrap()
                .success()
        };
        assert!(run("false | sh"), "without pipefail the empty script wins");
        assert!(!run(&with_pipefail("false | sh")));
        assert!(run(&with_pipefail("echo true | sh")));
    }
}
