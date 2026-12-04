//! Running a Claude Code turn: reading its stdout into events, its stderr
//! into the reason a failed turn gives, and, on the stdio prompt route, the
//! whole turn on a process the host started.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;

use super::parse::{parse_event, ParseState, StreamJsonDecoder};
use super::stdio::StdioControl;
use crate::prompt::Prompter;
use crate::transport::{AgentProcess, Started};
use crate::{BridgeEvent, PriceFn};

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

/// Reads the CLI's stdout to its end, or until `aborted`, sending the
/// events each message means. `spawned_at` is when the process was started,
/// for the latency of its first event. With `control` (the stdio prompt
/// route), control traffic goes to it instead of the parser, and the input
/// ends once the turn's `result` is out. Returns whether stdout reached EOF.
pub async fn pump<R: AsyncRead + Unpin>(
    stdout: R,
    st: &mut ParseState,
    tx: &mpsc::Sender<BridgeEvent>,
    aborted: &AtomicBool,
    spawned_at: Instant,
    control: Option<&StdioControl>,
) -> bool {
    let mut lines = BufReader::new(stdout).lines();
    let mut decoder = StreamJsonDecoder::new();
    let mut logged_ttf = false;
    let mut reached_eof = false;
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
            control.observe(&event);
            if control.handle(&event) {
                continue;
            }
        }
        for ev in parse_event(&event, st) {
            if tx.send(ev).await.is_err() {
                break;
            }
        }
        if let Some(control) = control {
            if event.get("type").and_then(Value::as_str) == Some("result") {
                control.close().await;
            }
        }
    }
    reached_eof
}

/// After the CLI exited with `code`: a non-zero exit reports its stderr as
/// the turn's error, unless the turn already asked for a sign-in, which
/// explains it.
pub async fn report_failed_exit(
    code: Option<i32>,
    login_required: bool,
    stderr_task: Option<JoinHandle<String>>,
    tx: &mpsc::Sender<BridgeEvent>,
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
            tracing::error!(
                target: "fleetify::bridges::claude",
                exit_code = code.unwrap_or(-1),
                "claude-code subprocess exited non-zero — stderr: {}",
                preview
            );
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

/// What one turn on the stdio prompt route is given.
pub struct StdioTurn {
    /// The session's own id, which `Init` carries.
    pub session_id: String,
    /// The user's message.
    pub prompt: String,
    /// The permission mode the caller fixed, as passed to
    /// [`ArgsBuilder::permission_mode`](super::args::ArgsBuilder::permission_mode).
    pub permission_mode: String,
    /// Where every permission request goes.
    pub prompter: Prompter,
    /// The price fallback ([`ParseState::with_price`]).
    pub price: Option<PriceFn>,
}

/// One Claude Code turn with prompts over stdio, on a process the host
/// started from a launch built with
/// [`PromptRoute::Stdio`](super::args::PromptRoute::Stdio).
pub struct ClaudeTurn {
    aborted: Arc<AtomicBool>,
    process: Arc<Mutex<Option<Box<dyn AgentProcess>>>>,
    /// Wakes the turn's task if it is already waiting on the process,
    /// which by then holds the only handle on it.
    stop: Arc<Notify>,
}

impl ClaudeTurn {
    /// Runs the turn on `started` and streams its events: `running`, what
    /// the CLI does, the reason a failed exit gives, then `done`. Fails when
    /// the host started the process without stdin, which the route needs,
    /// and then kills the process: its only handle goes with the error.
    pub fn start(
        started: Started,
        turn: StdioTurn,
    ) -> io::Result<(Self, mpsc::Receiver<BridgeEvent>)> {
        let Started { io, mut process } = started;
        let Some(stdin) = io.stdin else {
            let _ = process.start_kill();
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the stdio prompt route needs the CLI's stdin",
            ));
        };
        let this = Self {
            aborted: Arc::new(AtomicBool::new(false)),
            process: Arc::new(Mutex::new(Some(process))),
            stop: Arc::new(Notify::new()),
        };
        let spawned_at = Instant::now();
        let (tx, rx) = mpsc::channel::<BridgeEvent>(256);
        let aborted = this.aborted.clone();
        let process = this.process.clone();
        let stop = this.stop.clone();
        let stdout = io.stdout;
        let stderr = io.stderr;
        tokio::spawn(async move {
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            // Drained while the CLI runs: a full stderr pipe would block it.
            let stderr_task = stderr.map(|pipe| tokio::spawn(read_stderr_capped(pipe)));
            let control = StdioControl::new(stdin, turn.prompter, &turn.permission_mode);
            if let Err(e) = control.open(&turn.prompt).await {
                // The CLI exited before reading it: its own error is what
                // the turn reports.
                tracing::warn!(
                    target: "fleetify::bridges::claude",
                    error = %e,
                    "could not write the prompt to claude's stdin"
                );
            }
            let mut st = ParseState::new(turn.session_id);
            if let Some(price) = turn.price {
                st = st.with_price(price);
            }
            let reached_eof =
                pump(stdout, &mut st, &tx, &aborted, spawned_at, Some(&control)).await;
            control.close().await;
            // Taken out rather than waited on under the lock, which `abort`
            // needs. Stopped before EOF, nobody drains stdout any more: kill
            // it rather than wait on a CLI that may block on a full pipe.
            let child = process.lock().await.take();
            let code = match child {
                Some(mut c) => {
                    if !reached_eof {
                        let _ = c.start_kill();
                    }
                    // A CLI that closed stdout but runs on is still ended
                    // by a Stop, which can't reach it through the slot now.
                    let exited = tokio::select! {
                        exited = c.wait() => Some(exited),
                        _ = stop.notified() => None,
                    };
                    match exited {
                        Some(exited) => exited.ok().flatten(),
                        None => {
                            let _ = c.start_kill();
                            c.wait().await.ok().flatten()
                        }
                    }
                }
                None => None,
            };
            report_failed_exit(code, st.login_required, stderr_task, &tx).await;
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });
        Ok((this, rx))
    }

    /// Stops the turn: reading ends and the process is killed.
    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.stop.notify_one();
        if let Some(p) = self.process.lock().await.as_mut() {
            let _ = p.start_kill();
        }
    }
}
