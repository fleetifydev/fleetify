//! Running a Claude Code turn: reading its stdout into events, and its
//! stderr into the reason a failed turn gives.
//!
//! The host starts the process, writes the prompt and keeps the handle that
//! kills it; these read what the process prints.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::control::Control;
use super::parse::{parse_event, reads_type, ParseState, StreamJsonDecoder};
use crate::BridgeEvent;

/// Most of claude's stderr kept for the error the turn reports.
pub const STDERR_KEEP: usize = 64 * 1024;

/// Read the CLI's stderr to EOF so it never blocks on a full pipe, keeping
/// the last [`STDERR_KEEP`] bytes: the line that explains a failure comes
/// at the end.
pub async fn read_stderr_capped<R: AsyncRead + Unpin>(mut pipe: R) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > 2 * STDERR_KEEP {
                    kept.drain(..kept.len() - STDERR_KEEP);
                }
            }
        }
    }
    if kept.len() > STDERR_KEEP {
        kept.drain(..kept.len() - STDERR_KEEP);
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Shorten claude-code's stderr for the dev-terminal log line: at most 2048
/// bytes, backed off to a character boundary, with the dropped byte count.
pub fn stderr_log_preview(t: &str) -> String {
    let head = fleetify_core::text::prefix_within_bytes(t, 2048);
    if head.len() < t.len() {
        format!("{head}…[truncated {}b]", t.len() - head.len())
    } else {
        t.to_string()
    }
}

/// Reads the CLI's stdout to its end, sending the events each message
/// means. `aborted` is read as each line arrives and stops the reading
/// there; a read still waiting for a line ends when the host stops the
/// process and stdout closes. `spawned_at` is when the process was started,
/// for the latency of its first event. With `control`, the messages the
/// parser doesn't read go to the host's hook instead, and the hook sees each
/// message the parser read once its events are out. Returns whether stdout
/// reached EOF.
pub async fn pump<R: AsyncRead + Unpin>(
    stdout: R,
    st: &mut ParseState,
    tx: &mpsc::Sender<BridgeEvent>,
    aborted: &AtomicBool,
    spawned_at: Instant,
    control: Option<Control<'_>>,
) -> bool {
    let mut lines = BufReader::new(stdout).lines();
    let mut decoder = StreamJsonDecoder::new();
    let mut logged_ttf = false;
    let mut reached_eof = false;
    let mut observed_result = false;
    loop {
        let raw = match lines.next_line().await {
            Ok(Some(raw)) => raw,
            Ok(None) => {
                reached_eof = true;
                break;
            }
            Err(e) => {
                tracing::warn!(
                    target: "fleetify::bridges::claude",
                    error = %e,
                    "reading claude's stdout failed"
                );
                break;
            }
        };
        if aborted.load(Ordering::SeqCst) {
            break;
        }
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if !logged_ttf {
            logged_ttf = true;
            tracing::info!(
                target: "fleetify::latency",
                spawn_to_first_event_ms = spawned_at.elapsed().as_millis() as u64,
                "claude turn: first event"
            );
        }
        let Some(event) = decoder.push(line) else {
            continue;
        };
        if let Some(control) = control {
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            if !reads_type(kind) {
                control.hook.handle(&event, control.input).await;
                continue;
            }
        }
        for ev in parse_event(&event, st) {
            if tx.send(ev).await.is_err() {
                break;
            }
        }
        // `result` is the last message the hook observes: what follows it
        // before stdout closes is still read, but not passed on.
        if let Some(control) = control.filter(|_| !observed_result) {
            observed_result = event.get("type").and_then(Value::as_str) == Some("result");
            control.hook.observe(&event, control.input).await;
        }
    }
    reached_eof
}

/// After the CLI exited with `code`: a non-zero exit reports its stderr as
/// the turn's error, unless the turn already asked for a sign-in, which
/// explains it. `quiet` logs the stderr at debug instead of error, for a
/// host whose stderr can name things the log shouldn't carry at that level.
pub async fn report_failed_exit(
    code: Option<i32>,
    login_required: bool,
    stderr_task: Option<JoinHandle<String>>,
    tx: &mpsc::Sender<BridgeEvent>,
    quiet: bool,
) {
    // A signed-out turn exits non-zero by design; the sign-in card
    // already explains it, so its stderr isn't an error to show.
    if code.unwrap_or(0) == 0 || login_required {
        return;
    }
    // A process the CLI left behind can keep stderr open; don't
    // wait on it for long.
    let buf = match stderr_task {
        Some(task) => tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .ok()
            .and_then(Result::ok),
        None => None,
    };
    if let Some(buf) = buf {
        let t = buf.trim();
        if !t.is_empty() {
            // Surface the raw stderr to the dev terminal so
            // proxy / model / auth errors from claude-code are
            // greppable. Truncated to 2 KiB to keep the log
            // line readable when the upstream returns a huge
            // JSON body (the renderer still gets the full
            // string via BridgeEvent::Error for the user).
            let preview = stderr_log_preview(t);
            if quiet {
                tracing::debug!(
                    target: "fleetify::bridges::claude",
                    exit_code = code.unwrap_or(-1),
                    "claude-code exited non-zero — stderr: {}",
                    preview
                );
            } else {
                tracing::error!(
                    target: "fleetify::bridges::claude",
                    exit_code = code.unwrap_or(-1),
                    "claude-code subprocess exited non-zero — stderr: {}",
                    preview
                );
            }
            let _ = tx.send(BridgeEvent::Error { error: t.into() }).await;
        } else {
            tracing::warn!(
                target: "fleetify::bridges::claude",
                exit_code = code.unwrap_or(-1),
                "claude-code subprocess exited non-zero with empty stderr"
            );
        }
    }
}
