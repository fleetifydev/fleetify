//! `gh auth login`: in a terminal window of its own, or out of sight with the
//! one-time code shown in the app, and the check whether `gh` is signed in.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{mpsc, oneshot};

use crate::events::EventSink;
use crate::git;

/// Launch `gh auth login --web` in a fresh shell window so the user can
/// complete the device-code flow interactively. Processes the app starts
/// don't surface stdin/stdout to the user, so the shell window is the
/// least-friction way to let `gh` drive its own prompts. The renderer
/// polls `git_has_gh_cli` afterwards to detect when auth finishes.
pub async fn login_launch() -> serde_json::Value {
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
// app itself. Runs `gh auth login --web` in a terminal that nobody sees, and
// tells gh to ask nothing: else it wants to know first how git should sign in.
// It then prints the code and the page's address, and waits for the user.
// `gh-auth-event` says how far it is:
//   • { phase: "code", code: "XXXX-XXXX" } — one-time device code
//   • { phase: "url",  url:  "https://…" } — verification URL
//   • { phase: "log",  line: "…" }         — verbatim line (debug)
//   • { phase: "done", ok, login?, error? } — process exit + resolved user
// The renderer should listen to `gh-auth-event` to drive its UI and treat
// the `done` payload as the source of truth. gh opens no browser this way:
// whoever hears of the address does.

/// Stops the sign-in that runs. Dropping it does the same.
static RUNNING: Mutex<Option<oneshot::Sender<()>>> = Mutex::new(None);

fn running() -> MutexGuard<'static, Option<oneshot::Sender<()>>> {
    // What a panic left behind is still a whole value.
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `gh auth login --web` out of sight and reports it as `gh-auth-event`.
pub async fn login_capture(events: Arc<dyn EventSink>) -> serde_json::Value {
    // Ends a leftover from a previous run, so we never race two
    // `gh auth login` processes against the same OAuth slot.
    let (stop, stopped) = oneshot::channel();
    running().replace(stop);

    // Resolve gh once: macOS GUI launches strip /opt/homebrew/bin from PATH,
    // and the shared resolver in crate::git knows where else it may be.
    let gh_bin = match git::resolve_gh() {
        Some(p) => p,
        None => {
            let err = "GitHub CLI (gh) wasn't found. Install it from \
                       https://cli.github.com/ and re-open Fleet.";
            events.emit(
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

    let pump_result = tokio::select! {
        ended = run_login(&gh_bin, &*events) => ended,
        _ = stopped => Err("gh auth login was stopped".to_owned()),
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

    events.emit(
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
        crate::integrations_cache::invalidate_gh_cli();
        crate::integrations_cache::invalidate_auth_method();
    }

    if ok {
        serde_json::json!({ "ok": true, "login": login })
    } else {
        serde_json::json!({ "ok": false, "error": error })
    }
}

/// Lets git sign in to github.com with gh, for the app's own pushes and the
/// agents', unless git can sign in there already. gh offers this during its
/// sign-in, but not with its prompts off.
async fn let_git_sign_in(gh: &Path) {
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
        Duration::from_secs(10),
    )
    .await;
    if rc != 0 {
        tracing::warn!(error = error.trim(), "couldn't let git sign in with gh");
    }
}

/// Whether git has a sign-in for github.com, without asking the user for one.
/// What git answers holds the password, so it goes nowhere.
async fn git_can_sign_in(home: &Path) -> std::io::Result<bool> {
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
    let answered = tokio::time::timeout(Duration::from_secs(5), asked).await;
    Ok(answered.map_err(std::io::Error::from)??.success())
}

/// Runs gh's sign-in until it ends, and tells what it says. gh ends with it.
async fn run_login(gh: &Path, events: &dyn EventSink) -> Result<(), String> {
    /// How often to look whether gh has ended. The terminal doesn't say so on
    /// Windows.
    const LOOKS: Duration = Duration::from_millis(150);
    let mut hidden = Hidden::start(gh)?;
    let mut has_code = false;
    let status = loop {
        tokio::select! {
            Some(line) = hidden.lines.recv() => heard(&line, &mut has_code, events),
            () = tokio::time::sleep(LOOKS) => {
                let ended = hidden.child.try_wait();
                if let Some(status) = ended.map_err(|e| format!("wait: {e}"))? {
                    break status;
                }
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "gh auth login exited with code {}",
        status.exit_code()
    ))
}

/// gh's sign-in in a terminal that nobody sees. gh ends when this is dropped.
struct Hidden {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    /// What gh writes, a line at a time.
    lines: mpsc::UnboundedReceiver<String>,
    /// The terminal is there for as long as this is.
    _master: Box<dyn MasterPty + Send>,
}

impl Hidden {
    fn start(gh: &Path) -> Result<Self, String> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty: {e}"))?;
        let mut cmd = CommandBuilder::new(gh);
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
        // Else it asks first how git should sign in, and nobody answers.
        cmd.env("GH_PROMPT_DISABLED", "1");
        // So what it writes doesn't depend on where the app was started.
        cmd.env("TERM", "xterm-256color");
        // What every child the app starts gets (`fleetify_core::process`).
        crate::pty::apply_child_env_defaults(&mut cmd);
        let reader = pair.master.try_clone_reader();
        let reader = reader.map_err(|e| format!("clone reader: {e}"))?;
        let writer = pair.master.take_writer();
        let writer = writer.map_err(|e| format!("take writer: {e}"))?;
        let child = pair.slave.spawn_command(cmd).map_err(|e| {
            format!("Couldn't launch gh: {e}. Is the GitHub CLI installed and on PATH?")
        })?;
        let (said, lines) = mpsc::unbounded_channel();
        // It ends with the terminal, or with gh.
        std::thread::spawn(move || read_lines(reader, writer, &said));
        Ok(Self {
            child,
            lines,
            _master: pair.master,
        })
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
    }
}

/// Hands on what is written to a terminal, and answers for it.
fn read_lines(mut from: impl Read, mut to: impl Write, said: &mpsc::UnboundedSender<String>) {
    /// A program asks where the cursor is, and waits for the answer: gh for
    /// seconds, a terminal on Windows for good.
    const ASKS: &[u8] = b"\x1b[6n";
    const FIRST_PLACE: &[u8] = b"\x1b[1;1R";
    let mut read = [0; 4096];
    let mut left = Vec::new();
    while let Ok(count @ 1..) = from.read(&mut read) {
        left.extend_from_slice(&read[..count]);
        while let Some(at) = left.windows(ASKS.len()).position(|part| part == ASKS) {
            left.drain(at..at + ASKS.len());
            // It fails if gh has ended.
            let _ = to.write_all(FIRST_PLACE).and_then(|()| to.flush());
        }
        while let Some(end) = left.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
            let line: Vec<u8> = left.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line).into_owned();
            if said.send(line).is_err() {
                return;
            }
        }
    }
}

/// Tells what a line of gh's says.
fn heard(line: &str, has_code: &mut bool, events: &dyn EventSink) {
    let line = strip_ansi(line.trim());
    if line.is_empty() {
        return;
    }
    let tell = |what| events.emit("gh-auth-event", what);
    tell(serde_json::json!({ "phase": "log", "line": &line }));
    if !*has_code {
        if let Some(code) = parse_device_code(&line) {
            *has_code = true;
            tell(serde_json::json!({ "phase": "code", "code": code }));
        }
    }
    if let Some(url) = parse_verification_url(&line) {
        tell(serde_json::json!({ "phase": "url", "url": url }));
    }
}

/// Stops the sign-in [`login_capture`] is running, if any.
pub async fn login_cancel() -> serde_json::Value {
    running().take();
    serde_json::json!({ "ok": true })
}

// ── helpers for login_capture ─────────────────────────────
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
// where it could copy them to the clipboard, so we anchor on that.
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

/// Whether `gh` is signed in, and as whom: `{ ok, login?, error? }`.
pub async fn check_auth() -> serde_json::Value {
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
