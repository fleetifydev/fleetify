//! The streaming call: the CLI's stream-json, read as it arrives.

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::{helper_cwd, DEFAULT_TIMEOUT};
use crate::services::cli_sessions::spawned;
use crate::services::{haiku_breaker, meta_cost};
use crate::session_backends::{refuses, Sink, Taken};

/// Streaming variant of `call_haiku` that pins an explicit `model` and reads
/// the CLI's **stream-json** output, invoking `on_bytes(total_activity_bytes)`
/// as deltas arrive so the caller can drive a live progress %. Progress counts
/// BOTH thinking and text deltas (so the bar never stalls while the model
/// thinks), but only TEXT deltas form the returned summary.
///
/// The call is deliberately ISOLATED so it behaves like a clean meta-call:
/// `--strict-mcp-config` drops MCP servers, `--setting-sources project,local`
/// skips the user's settings/hooks (otherwise the superpowers SessionStart hook
/// injects ~19k tokens and makes the model deliberate about skills before
/// summarising), and the private helper folder as cwd leaves no project
/// settings or CLAUDE.md to discover (see `call_haiku`).
/// OAuth still works — only `--bare` disables keychain auth, so we don't use it.
pub async fn call_model_streaming<F>(
    model: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
    mut on_bytes: F,
) -> Result<String>
where
    F: FnMut(usize),
{
    if !haiku_breaker::is_haiku_available() {
        return Err(anyhow!("haiku_breaker: open (skipping meta call)"));
    }
    let bin = which::which("claude")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "claude".to_string());

    let mut args: Vec<String> = vec![
        "--print".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
        "--strict-mcp-config".into(),
        "--tools".into(),
        "".into(),
        "--setting-sources".into(),
        "project,local".into(),
        "--model".into(),
        model.to_string(),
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
        .stderr(std::process::Stdio::null())
        // As in `call_haiku`: a run that is given up on is ended.
        .kill_on_drop(true);
    // As in `call_haiku`: a run of Fleetify's own.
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

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI produced no stdout handle"));
        }
    };

    // Read line-delimited stream-json. Each text/thinking delta advances the
    // activity counter (progress); only text deltas build the summary.
    let read_loop = async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut summary = String::new();
        let mut activity = 0usize;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(piece) = parse_stream_delta(&line) {
                activity += piece.text.len();
                if piece.is_text {
                    summary.push_str(&piece.text);
                }
                on_bytes(activity);
            }
        }
        summary
    };

    let summary = match tokio::time::timeout(timeout.unwrap_or(DEFAULT_TIMEOUT), read_loop).await {
        Ok(s) => s,
        Err(_) => {
            haiku_breaker::record_haiku_failure();
            let _ = child.start_kill();
            return Err(anyhow!("claude CLI timed out"));
        }
    };

    match child.wait().await {
        Ok(status) if status.success() => {
            haiku_breaker::record_haiku_success();
            Ok(summary.trim().to_string())
        }
        Ok(status) => {
            haiku_breaker::record_haiku_failure();
            Err(anyhow!("claude CLI exited {}", status.code().unwrap_or(-1)))
        }
        Err(e) => {
            haiku_breaker::record_haiku_failure();
            Err(anyhow!("claude CLI wait failed: {e}"))
        }
    }
}

/// One delta extracted from a claude stream-json line.
pub(super) struct StreamDelta {
    /// true = assistant text (part of the summary); false = thinking.
    pub(super) is_text: bool,
    pub(super) text: String,
}

/// Parse one stream-json line into its text/thinking delta, if any. Mirrors the
/// bridge's `content_block_delta` handling. Lines that are not a
/// text_delta/thinking_delta (init, message_start, tool deltas, …) → None.
pub(super) fn parse_stream_delta(line: &str) -> Option<StreamDelta> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type")?.as_str()? != "stream_event" {
        return None;
    }
    let ev = v.get("event")?;
    if ev.get("type")?.as_str()? != "content_block_delta" {
        return None;
    }
    let delta = ev.get("delta")?;
    match delta.get("type")?.as_str()? {
        "text_delta" => Some(StreamDelta {
            is_text: true,
            text: delta.get("text")?.as_str()?.to_string(),
        }),
        "thinking_delta" => Some(StreamDelta {
            is_text: false,
            text: delta.get("thinking")?.as_str()?.to_string(),
        }),
        _ => None,
    }
}

/// Streaming call + meta-cost accounting, mirroring
/// `call_haiku_with_meta_cost`.
#[allow(clippy::too_many_arguments)]
pub async fn call_model_streaming_with_meta_cost<F>(
    pool: &sqlx::SqlitePool,
    kind: &str,
    parent_session_id: &str,
    model: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
    on_bytes: F,
) -> Result<String>
where
    F: FnMut(usize),
{
    if refuses(Sink::HelperModel, Taken::Session(parent_session_id)) {
        return Err(anyhow!(
            "a session of another backend is never sent to a helper model"
        ));
    }
    let text = call_model_streaming(model, prompt, system, timeout, on_bytes).await?;
    let _ = meta_cost::track_meta_call(pool, kind, parent_session_id, model, prompt, &text).await;
    Ok(text)
}
