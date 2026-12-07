//! The one-shot call: the CLI's whole answer at once.

use std::time::Duration;

use anyhow::{anyhow, Result};

use super::{helper_cwd, DEFAULT_MODEL, DEFAULT_TIMEOUT};
use crate::services::cli_sessions::spawned;
use crate::services::{haiku_breaker, meta_cost};
use crate::session_backends::{refuses, Sink, Taken};

/// `(text, error?)`. On success returns the trimmed stdout text.
/// On failure logs + bumps the breaker + returns Err.
pub async fn call_haiku(
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
) -> Result<String> {
    if !haiku_breaker::is_haiku_available() {
        return Err(anyhow!("haiku_breaker: open (skipping meta call)"));
    }
    let bin = which::which("claude")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "claude".to_string());

    // Build the CLI args. `--print` runs one-shot, `--model` pins the
    // model id, `--system-prompt` (if provided) is sent as the system
    // message. The prompt itself is piped on stdin to avoid the 32 KB
    // ARG_MAX cliff on Windows.
    //
    // ISOLATION (mirrors `call_model_streaming`): without these flags a
    // cold one-shot call inherits the backend's project cwd and the
    // user's full Claude config — it auto-discovers the project CLAUDE.md,
    // loads every MCP server, and runs the SessionStart hooks (the
    // superpowers hook alone injects ~19k tokens). That pushed each call
    // past the 8 s analyze budget (measured ~14 s from a project dir vs
    // ~7 s isolated), so every analyze timed out and tripped the breaker.
    // `--strict-mcp-config` drops MCP servers, `--setting-sources
    // project,local` skips the user's settings/hooks, and the cwd (set
    // below) is the user's private helper folder, which holds no project or
    // local settings and no CLAUDE.md. OAuth still works — only `--bare`
    // disables keychain auth, which we don't pass.
    let mut args: Vec<String> = vec![
        "--print".into(),
        "--strict-mcp-config".into(),
        // No built-in tools either: a helper answers from its prompt.
        "--tools".into(),
        "".into(),
        "--setting-sources".into(),
        "project,local".into(),
        "--model".into(),
        DEFAULT_MODEL.into(),
    ];
    if let Some(s) = system {
        args.push("--system-prompt".into());
        args.push(s.to_string());
    }

    let cwd = helper_cwd()?;
    let mut cmd = fleetify_core::process::tokio_command(&bin);
    cmd.args(&args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A run that is given up on (the timeout below) is ended, not left
        // to finish unwatched and unregistered.
        .kill_on_drop(true);
    // A run of Fleetify's own, whatever Fleetify itself runs in: see
    // `spawned::clear_session_env`.
    spawned::clear_session_env(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI spawn failed: {e}"));
        }
    };
    // Fleetify's own process until this call returns: see `spawned`.
    let _own_process = spawned::SpawnedPid::register(child.id());

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(prompt.as_bytes()).await;
        drop(stdin);
    }

    let wait = tokio::time::timeout(timeout.unwrap_or(DEFAULT_TIMEOUT), child.wait_with_output());
    let out = match wait.await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI wait failed: {e}"));
        }
        Err(_) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI timed out"));
        }
    };
    if !out.status.success() {
        haiku_breaker::record_haiku_failure();
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(anyhow!(
            "claude CLI exited {} ({err})",
            out.status.code().unwrap_or(-1)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    haiku_breaker::record_haiku_success();
    Ok(text)
}

/// One-shot Haiku call + automatic meta-cost tracking. Same return
/// shape as `call_haiku`; on success also writes a `cost_events` row
/// keyed by `<HAIKU_MODEL>/meta-<kind>` so the dashboard's rollups
/// pick the spend up automatically.
pub async fn call_haiku_with_meta_cost(
    pool: &sqlx::SqlitePool,
    kind: &str,
    parent_session_id: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
) -> Result<String> {
    if refuses(Sink::HelperModel, Taken::Session(parent_session_id)) {
        return Err(anyhow!(
            "a session of another backend is never sent to a helper model"
        ));
    }
    let text = call_haiku(prompt, system, timeout).await?;
    // Best-effort meta-cost accounting — failures inside this don't
    // propagate (caller already has the text it wanted).
    let _ = meta_cost::track_meta_call(
        pool,
        kind,
        parent_session_id,
        meta_cost::HAIKU_MODEL,
        prompt,
        &text,
    )
    .await;
    Ok(text)
}
