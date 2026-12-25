//! The GitHub link (Fleetify cloud OAuth) and `gh auth login`.

use tauri::Emitter;

use std::sync::{Mutex, OnceLock};

use crate::shell::{git, github_link};

// ── GitHub link (Fleetify cloud OAuth fallback) ──────────────────
#[tauri::command]
pub async fn github_get_link() -> serde_json::Value {
    match github_link::get_link().await {
        Some(l) => serde_json::json!({ "ok": true, "link": github_link::public_link(&l) }),
        None => serde_json::json!({ "ok": true, "link": null }),
    }
}

#[tauri::command]
pub async fn github_begin_oauth(app: tauri::AppHandle, mode: Option<String>) -> serde_json::Value {
    // "connect" (default) → link identity / instant relink.
    // "install" → add another org/account via the install picker.
    let mode = mode.unwrap_or_else(|| "connect".to_string());
    let r = github_link::begin_oauth(app, &mode).await;
    // Refresh the backend clone token now that a link may exist.
    github_link::push_clone_token().await;
    // A link may now exist → the auto-detected PR-auth backend can change.
    crate::shell::integrations_cache::invalidate_auth_method();
    r
}

#[tauri::command]
pub async fn github_cancel_oauth() -> serde_json::Value {
    github_link::cancel_oauth().await
}

#[tauri::command]
pub async fn github_refresh_link(app: tauri::AppHandle) -> serde_json::Value {
    let r = github_link::refresh_link(app).await;
    github_link::push_clone_token().await;
    // Token rotated — re-resolve the PR-auth backend on the next op.
    crate::shell::integrations_cache::invalidate_auth_method();
    r
}

#[tauri::command]
pub async fn github_disconnect(app: tauri::AppHandle) -> serde_json::Value {
    github_link::disconnect(app).await;
    // Clear the backend clone token — no link anymore.
    github_link::push_clone_token().await;
    // Link gone → drop the cached auth method so PR ops re-resolve.
    crate::shell::integrations_cache::invalidate_auth_method();
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn github_open_installation() -> serde_json::Value {
    github_link::open_installation().await
}

#[tauri::command]
pub async fn github_list_repos(app: tauri::AppHandle) -> serde_json::Value {
    github_link::list_repos(app).await
}

#[tauri::command]
pub async fn github_list_installations(app: tauri::AppHandle) -> serde_json::Value {
    github_link::list_installations(app).await
}

// ── gh auth login + GitHub auth check ─────────────────────────────
// `window.electronAPI.checkGithubAuth()` → `{ ok, login? , error? }`.
// Launch `gh auth login --web` in a fresh shell window so the user can
// complete the device-code flow interactively. Tauri-spawned processes
// don't surface stdin/stdout to the user, so the shell window is the
// least-friction way to let `gh` drive its own prompts. The renderer
// polls `git_has_gh_cli` afterwards to detect when auth finishes.
#[tauri::command]
pub async fn gh_auth_login_launch() -> serde_json::Value {
    let cmdline = "gh auth login --web --hostname github.com --git-protocol https";
    let spawn_result = if cfg!(windows) {
        // `start` gives the inner `cmd` a new console, window included; only
        // this outer `cmd`, which exits at once, runs without one.
        fleetify_core::process::tokio_command("cmd")
            .args([
                "/c",
                "start",
                "\"GitHub authentication\"",
                "cmd",
                "/k",
                cmdline,
            ])
            .spawn()
    } else if cfg!(target_os = "macos") {
        fleetify_core::process::tokio_command("osascript")
            .args([
                "-e",
                &format!("tell application \"Terminal\" to do script \"{cmdline}\""),
            ])
            .spawn()
    } else {
        // Best-effort Linux: try x-terminal-emulator, then xterm.
        fleetify_core::process::tokio_command("x-terminal-emulator")
            .args(["-e", "bash", "-c", &format!("{cmdline}; exec bash")])
            .spawn()
            .or_else(|_| {
                fleetify_core::process::tokio_command("xterm")
                    .args(["-e", "bash", "-c", &format!("{cmdline}; exec bash")])
                    .spawn()
            })
    };
    match spawn_result {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({
            "ok": false,
            "error": format!("failed to launch terminal: {e}")
        }),
    }
}

// In-process gh-auth flow that surfaces the one-time device code in the
// app itself. Spawns `gh auth login --web` under a real PTY with its prompts
// off, since nobody sees them, parses output for the code + verification
// URL, and emits `gh-auth-event` updates as it progresses:
//   • { phase: "code", code: "XXXX-XXXX" } — one-time device code
//   • { phase: "url",  url:  "https://…" } — verification URL
//   • { phase: "log",  line: "…" }         — verbatim line (debug)
//   • { phase: "done", ok, login?, error? } — process exit + resolved user
// The renderer should listen to `gh-auth-event` to drive its UI and treat
// the `done` payload as the source of truth. gh opens no browser with its
// prompts off: the renderer does, on `url`. The currently-running child
// is stashed in `GH_AUTH_CHILD` so `gh_auth_login_cancel` can kill it.
static GH_AUTH_CHILD: OnceLock<Mutex<Option<Box<dyn portable_pty::Child + Send + Sync>>>> =
    OnceLock::new();
fn gh_auth_child_slot() -> &'static Mutex<Option<Box<dyn portable_pty::Child + Send + Sync>>> {
    GH_AUTH_CHILD.get_or_init(|| Mutex::new(None))
}

#[tauri::command]
pub async fn gh_auth_login_capture(app: tauri::AppHandle) -> serde_json::Value {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    // Kill any leftover child from a previous (cancelled) run so we never
    // race two `gh auth login` processes against the same OAuth slot.
    if let Ok(mut g) = gh_auth_child_slot().lock() {
        if let Some(mut prev) = g.take() {
            let _ = prev.kill();
        }
    }

    // Resolve gh once so portable-pty gets an absolute path. CommandBuilder
    // on Windows would only auto-append ".exe" via CreateProcess; macOS
    // GUI launches strip /opt/homebrew/bin from PATH. Doing the lookup
    // ourselves (via the shared resolver in shell::git) makes the spawn
    // behave the same on Win / macOS / Linux.
    let gh_bin = match git::resolve_gh() {
        Some(p) => p,
        None => {
            let err = "GitHub CLI (gh) wasn't found. Install it from \
                       https://cli.github.com/ and re-open Fleet.";
            let _ = app.emit(
                "gh-auth-event",
                serde_json::json!({
                    "phase": "done",
                    "ok": false,
                    "error": err,
                }),
            );
            return serde_json::json!({ "ok": false, "error": err });
        }
    };

    let app_inner = app.clone();
    let gh_bin_inner = gh_bin.clone();
    let pump = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty: {e}"))?;

        let mut cmd = CommandBuilder::new(gh_bin_inner.as_os_str());
        cmd.args([
            "auth",
            "login",
            "--web",
            "--hostname",
            "github.com",
            "--git-protocol",
            "https",
            // gh adds this itself when it asks about git. Without it GitHub
            // refuses a push that changes a workflow file.
            "--scopes",
            "workflow",
        ]);
        // gh checks $TERM to decide whether to colorize / animate. Force a
        // sane value so its prompts render predictably regardless of the
        // host shell's environment (and so ConPTY-spawned children on
        // Windows don't fall back to a TERM-less "dumb" mode).
        cmd.env("TERM", "xterm-256color");
        // Else gh asks first how git should sign in, and waits for an answer
        // that nobody can give.
        cmd.env("GH_PROMPT_DISABLED", "1");
        // What every child the app starts gets (`fleetify_core::process`).
        crate::shell::pty::apply_child_env_defaults(&mut cmd);

        let child = pair.slave.spawn_command(cmd).map_err(|e| {
            format!("Couldn't launch gh: {e}. Is the GitHub CLI installed and on PATH?")
        })?;
        drop(pair.slave);

        // Stash the child so gh_auth_login_cancel can reach it.
        if let Ok(mut slot) = gh_auth_child_slot().lock() {
            *slot = Some(child);
        }

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("clone reader: {e}"))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("take writer: {e}"))?;

        let mut buf = [0u8; 4096];
        let mut carry = String::new();
        let mut emitted_code = false;

        loop {
            match std::io::Read::read(&mut reader, &mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    carry.push_str(&String::from_utf8_lossy(&buf[..n]));
                    // gh asks where the cursor is and waits 5 s for the answer,
                    // so say that it is at the start.
                    while let Some(at) = carry.find(CURSOR_QUERY) {
                        carry.replace_range(at..at + CURSOR_QUERY.len(), "");
                        let _ = std::io::Write::write_all(&mut writer, b"\x1b[1;1R");
                    }
                    while let Some(idx) = carry.find(['\n', '\r']) {
                        let raw: String = carry.drain(..=idx).collect();
                        let line = strip_ansi(raw.trim_end_matches(['\n', '\r']).trim());
                        if line.is_empty() {
                            continue;
                        }

                        let _ = app_inner.emit(
                            "gh-auth-event",
                            serde_json::json!({ "phase": "log", "line": &line }),
                        );

                        if !emitted_code {
                            if let Some(code) = parse_device_code(&line) {
                                let _ = app_inner.emit(
                                    "gh-auth-event",
                                    serde_json::json!({ "phase": "code", "code": code }),
                                );
                                emitted_code = true;
                            }
                        }
                        if let Some(url) = parse_verification_url(&line) {
                            let _ = app_inner.emit(
                                "gh-auth-event",
                                serde_json::json!({ "phase": "url", "url": url }),
                            );
                        }
                    }
                }
                Err(_) => break,
            }
        }

        // Reclaim the child to wait on it.
        let mut child = match gh_auth_child_slot().lock() {
            Ok(mut slot) => match slot.take() {
                Some(c) => c,
                None => return Err("gh process disappeared".into()),
            },
            Err(_) => return Err("gh child slot poisoned".into()),
        };
        let status = child.wait().map_err(|e| format!("wait: {e}"))?;
        if !status.success() {
            return Err(format!(
                "gh auth login exited with code {}",
                status.exit_code()
            ));
        }
        Ok(())
    })
    .await;

    let pump_result: Result<(), String> = match pump {
        Ok(r) => r,
        Err(e) => Err(format!("join: {e}")),
    };

    let (ok, error) = match pump_result {
        Ok(_) => (true, None),
        Err(e) => (false, Some(e)),
    };

    let login = if ok {
        let_git_sign_in(&gh_bin).await;
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        // Use the same resolved gh path so the post-login probe doesn't
        // diverge from the spawn (matters on macOS where the GUI app's
        // PATH may not include the binary's actual install location).
        let gh_str = gh_bin.to_str().unwrap_or("gh");
        let (rc, name, _) = git::run(
            gh_str,
            &["api", "user", "--jq", ".login"],
            &cwd,
            std::time::Duration::from_secs(5),
        )
        .await;
        if rc == 0 {
            let n = name.trim().to_string();
            if n.is_empty() {
                None
            } else {
                Some(n)
            }
        } else {
            None
        }
    } else {
        None
    };

    let _ = app.emit(
        "gh-auth-event",
        serde_json::json!({
            "phase": "done",
            "ok": ok,
            "login": login,
            "error": error,
        }),
    );

    // Auth state changed — drop the cached gh-cli snapshot so the next
    // `git_has_gh_cli` re-probes and reflects the new authed/login pair, and
    // drop the auth-resolution cache so PR ops re-resolve the backend.
    if ok {
        crate::shell::integrations_cache::invalidate_gh_cli();
        crate::shell::integrations_cache::invalidate_auth_method();
    }

    if ok {
        serde_json::json!({ "ok": true, "login": login })
    } else {
        serde_json::json!({ "ok": false, "error": error })
    }
}

#[tauri::command]
pub async fn gh_auth_login_cancel() -> serde_json::Value {
    if let Ok(mut slot) = gh_auth_child_slot().lock() {
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
        }
    }
    serde_json::json!({ "ok": true })
}

// ── helpers for gh_auth_login_capture ─────────────────────────────
/// A program's question to its terminal: where is the cursor?
const CURSOR_QUERY: &str = "\x1b[6n";

/// Lets git sign in to github.com with gh, for the app's own pushes and the
/// agents', unless git can sign in there already. gh offers this during its
/// sign-in, but not with its prompts off.
async fn let_git_sign_in(gh: &std::path::Path) {
    let home = fleetify_core::user_home();
    match git_can_sign_in(&home).await {
        Ok(false) => {}
        Ok(true) => return,
        Err(error) => {
            tracing::warn!(%error, "couldn't tell whether git can sign in to github.com");
            return;
        }
    }
    let (rc, _, error) = git::run(
        gh.to_str().unwrap_or("gh"),
        &["auth", "setup-git", "--hostname", "github.com"],
        &home,
        std::time::Duration::from_secs(10),
    )
    .await;
    if rc != 0 {
        tracing::warn!(error = error.trim(), "couldn't let git sign in with gh");
    }
}

/// Whether git has a sign-in for github.com, without asking the user for one.
/// What git answers holds the password, so it goes nowhere.
async fn git_can_sign_in(home: &std::path::Path) -> std::io::Result<bool> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;

    let asked = async {
        let mut git =
            fleetify_core::git::tokio_command(Some(home), &["credential", "fill"]).await?;
        let mut git = git
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("GCM_INTERACTIVE", "never")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(mut stdin) = git.stdin.take() {
            stdin
                .write_all(b"protocol=https\nhost=github.com\n\n")
                .await?;
        }
        git.wait().await
    };
    let answered = tokio::time::timeout(std::time::Duration::from_secs(5), asked).await;
    Ok(answered.map_err(std::io::Error::from)??.success())
}

// gh decorates its prompts with ANSI colours; strip CSI sequences so
// pattern matches on the cleaned text don't need to know about escapes.
fn strip_ansi(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            while i < bytes.len() && !bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// One-time device codes are formatted "XXXX-XXXX" — 4 alphanumerics, a
// dash, then 4 more. gh prints them after "code:", or as "code (XXXX-XXXX)"
// if it could copy the code to the clipboard, so we anchor on that.
fn parse_device_code(line: &str) -> Option<String> {
    // ASCII-only lowercasing keeps every byte offset, so `pos` is valid in
    // `line` too. Unicode lowercasing can change lengths (`İ` 2 → 3 bytes).
    let lower = line.to_ascii_lowercase();
    let pos = lower.find("code:").or_else(|| lower.find("code ("))?;
    let rest = &line[pos + 5..];
    let candidate: String = rest
        .chars()
        .skip_while(|c| c.is_whitespace() || *c == '(')
        .take(9)
        .collect();
    if candidate.chars().count() != 9 {
        return None;
    }
    let b = candidate.as_bytes();
    if b[4] != b'-' {
        return None;
    }
    if !b[..4].iter().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    if !b[5..].iter().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(candidate.to_uppercase())
}

fn parse_verification_url(line: &str) -> Option<String> {
    line.split_whitespace()
        .map(|t| t.trim_matches(|c: char| c == '"' || c == '\'' || c == '.' || c == ','))
        .find(|t| t.starts_with("https://github.com/login/device"))
        .map(|s| s.to_string())
}

#[tauri::command]
pub async fn shell_check_github_auth() -> serde_json::Value {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let (rc, _out, _) = git::run(
        "gh",
        &["auth", "status"],
        &cwd,
        std::time::Duration::from_secs(5),
    )
    .await;
    if rc != 0 {
        return serde_json::json!({
            "ok": false,
            "error": "gh CLI not signed in (or not installed)"
        });
    }
    let (rc2, name, _) = git::run(
        "gh",
        &["api", "user", "--jq", ".login"],
        &cwd,
        std::time::Duration::from_secs(5),
    )
    .await;
    if rc2 == 0 {
        serde_json::json!({ "ok": true, "login": name.trim() })
    } else {
        serde_json::json!({ "ok": true, "login": serde_json::Value::Null })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_device_code_reads_the_gh_prompt() {
        assert_eq!(
            parse_device_code("! First copy your one-time code: ABCD-1234"),
            Some("ABCD-1234".to_string())
        );
        assert_eq!(
            parse_device_code("code: abcd-1234"),
            Some("ABCD-1234".to_string())
        );
        assert_eq!(
            parse_device_code("Press Enter to open github.com in your browser..."),
            None
        );
        assert_eq!(parse_device_code("code: ABCD1234"), None);
    }

    /// Regression: the offset of `code:` came from a Unicode-lowercased copy
    /// of the line. `İ` lowercases from 2 bytes to 3, so the slice of the
    /// original line started 5 bytes too far and missed the code.
    #[test]
    fn parse_device_code_after_non_ascii_text() {
        assert_eq!(
            parse_device_code("İİİİİ code: ABCD-1234"),
            Some("ABCD-1234".to_string())
        );
    }

    /// The same stale offset could land inside a letter or past the end of
    /// the line, and the panic failed the whole sign-in.
    #[test]
    fn parse_device_code_does_not_panic_after_non_ascii_text() {
        assert_eq!(parse_device_code("İİ code: İİİİ"), None);
        assert_eq!(parse_device_code("İİİİİİİİİİ code:"), None);
    }
}
