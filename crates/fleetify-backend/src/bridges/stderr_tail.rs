//! The last lines an agent wrote to stderr. An agent that exits before it
//! answers says why there, while its stdout just closes: OpenClaw with no
//! Gateway running prints "ACP bridge failed: connect ECONNREFUSED
//! 127.0.0.1:18789", which beats "ACP stream closed" or "Pi exited".

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// How many lines are kept.
const KEEP: usize = 12;
/// How long to wait for stderr to close once stdout has: the two close
/// together when the agent exits, but in either order.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

/// Words that mark a line as the agent saying what went wrong.
const ERROR_WORDS: &[&str] = &[
    "error",
    "failed",
    "fatal",
    "refused",
    "denied",
    "not found",
    "cannot",
    "can't",
    "unable",
    "invalid",
    "missing",
    "panic",
];

#[derive(Clone, Default)]
pub struct StderrTail {
    lines: Arc<Mutex<VecDeque<String>>>,
    closed: Arc<AtomicBool>,
}

impl StderrTail {
    /// Read `stderr` to its end (so a chatty agent never blocks on it),
    /// keeping the last lines and logging each at debug level.
    pub fn drain<R>(&self, stderr: R, agent: &'static str)
    where
        R: AsyncRead + Unpin + Send + 'static,
    {
        let tail = self.clone();
        tokio::spawn(async move {
            // Bytes, decoded lossily: a line that isn't UTF-8 must not end
            // the drain (`lines()` errors on it), or later writes would block
            // the agent and its last words would be lost.
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf);
                        let line = line.trim_end_matches(['\n', '\r']);
                        tracing::debug!(target: "agent.stderr", agent, "{line}");
                        tail.push(line);
                    }
                }
            }
            tail.closed.store(true, Ordering::SeqCst);
        });
    }

    fn push(&self, line: &str) {
        let line = strip_ansi(line);
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let mut lines = self.lines.lock().unwrap_or_else(|p| p.into_inner());
        if lines.len() == KEEP {
            lines.pop_front();
        }
        lines.push_back(line.to_string());
    }

    /// The line that most likely says why the agent stopped: the first
    /// that reads like an error, else the last one.
    fn reason(&self) -> Option<String> {
        let lines = self.lines.lock().unwrap_or_else(|p| p.into_inner());
        pick_reason(lines.iter().map(String::as_str))
    }

    /// `error`, or — when it only says the agent's stdout closed (its text
    /// holds `closed_marker`) — what the agent wrote to stderr on its way
    /// out, once that has closed too (or [`CLOSE_WAIT`] has passed).
    pub async fn explain(&self, error: anyhow::Error, closed_marker: &str) -> anyhow::Error {
        if !format!("{error:#}").contains(closed_marker) {
            return error;
        }
        let deadline = tokio::time::Instant::now() + CLOSE_WAIT;
        while !self.closed.load(Ordering::SeqCst) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        match self.reason() {
            Some(reason) => anyhow::anyhow!("{reason}"),
            None => error,
        }
    }
}

/// Read `stderr` line by line in the background, handing each line to `log`,
/// so an agent that writes a lot there never blocks on a full pipe. The drain
/// stops at the end of the stream, or at a line that isn't UTF-8.
pub fn drain_lines<R>(stderr: R, log: impl Fn(&str) + Send + 'static)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            log(&line);
        }
    });
}

fn pick_reason<'a>(lines: impl Iterator<Item = &'a str> + Clone) -> Option<String> {
    lines
        .clone()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            ERROR_WORDS.iter().any(|w| lower.contains(w))
        })
        .or_else(|| lines.last())
        .map(str::to_string)
}

/// `s` without terminal escape sequences (CSI `ESC [ … final`, OSC
/// `ESC ] … BEL|ESC \`, and two-byte escapes).
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_error_line_is_the_reason() {
        // OpenClaw 2026.11.12 with no Gateway (captured 2026-11-30): the
        // reason first, a log warning after it.
        let lines = [
            "ACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789",
            "[openclaw] log file append failed; records dropped; check that the path is a writable regular file",
        ];
        assert_eq!(
            pick_reason(lines.iter().copied()).as_deref(),
            Some("ACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789")
        );
        // Nothing reads like an error: the last line.
        let quiet = ["starting", "bye"];
        assert_eq!(pick_reason(quiet.iter().copied()).as_deref(), Some("bye"));
        assert_eq!(pick_reason(std::iter::empty()), None);
    }

    #[test]
    fn escapes_are_stripped() {
        assert_eq!(strip_ansi("\x1b[31mError:\x1b[0m boom"), "Error: boom");
        assert_eq!(strip_ansi("\x1b]0;title\x07text"), "text");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[tokio::test]
    async fn an_exit_is_explained_by_what_the_agent_wrote() {
        let tail = StderrTail::default();
        let (mut w, r) = tokio::io::duplex(256);
        tail.drain(r, "test");
        use tokio::io::AsyncWriteExt;
        w.write_all(
            b"\x1b[2mloading\x1b[0m\nACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789\n",
        )
        .await
        .unwrap();
        drop(w);
        let e = tail
            .explain(
                anyhow::anyhow!("initialize: ACP stream closed"),
                "ACP stream closed",
            )
            .await;
        assert_eq!(
            e.to_string(),
            "ACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789"
        );
        // An answer from the agent itself is kept as it is.
        let e = tail
            .explain(
                anyhow::anyhow!("ACP error -32000: Authentication required"),
                "ACP stream closed",
            )
            .await;
        assert_eq!(e.to_string(), "ACP error -32000: Authentication required");
    }

    #[tokio::test]
    async fn a_line_that_is_not_utf8_does_not_end_the_drain() {
        let tail = StderrTail::default();
        let (mut w, r) = tokio::io::duplex(256);
        tail.drain(r, "test");
        use tokio::io::AsyncWriteExt;
        w.write_all(b"bad \xff\xfe bytes\nfatal: the real reason\n")
            .await
            .unwrap();
        drop(w);
        let e = tail
            .explain(anyhow::anyhow!("Pi exited"), "Pi exited")
            .await;
        assert_eq!(e.to_string(), "fatal: the real reason");
    }

    /// An agent that writes far more stderr than a pipe holds must never
    /// block on it: every line is read, in order, while it writes.
    #[tokio::test]
    async fn a_chatty_agent_never_blocks_on_its_stderr() {
        use tokio::io::AsyncWriteExt;
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let (mut w, r) = tokio::io::duplex(64);
        let sink = seen.clone();
        drain_lines(r, move |line| {
            sink.lock().unwrap().push(line.to_string());
        });
        let write_all = async {
            for i in 0..2000 {
                w.write_all(format!("line {i}\n").as_bytes()).await.unwrap();
            }
            drop(w);
        };
        tokio::time::timeout(Duration::from_secs(10), write_all)
            .await
            .expect("the writer blocked on a full stderr pipe");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < 2000 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2000);
        assert_eq!(seen[0], "line 0");
        assert_eq!(seen[1999], "line 1999");
    }

    /// The line drain stops at a line that isn't UTF-8, as the per-agent
    /// loops it replaced did.
    #[tokio::test]
    async fn the_line_drain_stops_at_a_line_that_is_not_utf8() {
        use tokio::io::AsyncWriteExt;
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let (mut w, r) = tokio::io::duplex(256);
        let sink = seen.clone();
        drain_lines(r, move |line| {
            sink.lock().unwrap().push(line.to_string());
        });
        w.write_all(b"first\nbad \xff\xfe bytes\nlast\n")
            .await
            .unwrap();
        drop(w);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(*seen.lock().unwrap(), vec!["first".to_string()]);
    }

    #[tokio::test]
    async fn a_silent_exit_keeps_the_original_error() {
        let tail = StderrTail::default();
        let (w, r) = tokio::io::duplex(64);
        tail.drain(r, "test");
        drop(w);
        let e = tail
            .explain(anyhow::anyhow!("Pi exited"), "Pi exited")
            .await;
        assert_eq!(e.to_string(), "Pi exited");
    }
}
