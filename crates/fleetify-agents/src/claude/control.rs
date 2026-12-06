//! The control-request hook: what a host does with the stream messages the
//! core driver leaves alone.
//!
//! The driver reads the messages that make up a turn
//! ([`reads_type`](super::parse::reads_type)) into
//! events. Claude Code prints others too: `control_request` and
//! `control_response` lines when a host speaks its control protocol, and
//! types newer than this driver. Without a hook they yield nothing. A host
//! that wants them passes a [`ControlHook`] and the CLI's input as a
//! [`ClaudeInput`] to [`pump`](super::turn::pump); the hook gets each such
//! message and may answer through the input. The driver itself never writes
//! a control response: what the protocol means is the host's.

use std::io;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::transport::AgentStdin;

/// The CLI's stdin, held open for a host that writes to it during the turn.
/// Clones share the one pipe.
#[derive(Clone)]
pub struct ClaudeInput {
    pipe: Arc<Mutex<Option<AgentStdin>>>,
}

impl ClaudeInput {
    pub fn new(stdin: AgentStdin) -> Self {
        Self {
            pipe: Arc::new(Mutex::new(Some(stdin))),
        }
    }

    /// Writes `message` as one line of JSON and flushes it. Fails once the
    /// input is closed, or when the CLI has stopped reading. A write that
    /// fails or is cancelled part-way closes the input, so no later line is
    /// joined to the part already written.
    pub async fn send(&self, message: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        let mut pipe = self.pipe.lock().await;
        // Out of the slot while it writes: only a whole line puts it back.
        let Some(mut stdin) = pipe.take() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the CLI's input is closed",
            ));
        };
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        *pipe = Some(stdin);
        Ok(())
    }

    /// Ends the input, so the CLI reads its end. Later sends fail; closing
    /// twice does nothing.
    pub async fn close(&self) {
        if let Some(mut stdin) = self.pipe.lock().await.take() {
            let _ = stdin.shutdown().await;
        }
    }

    pub async fn is_closed(&self) -> bool {
        self.pipe.lock().await.is_none()
    }
}

/// A host's handler for the stream messages the core driver doesn't read.
#[async_trait]
pub trait ControlHook: Send + Sync {
    /// One message the core driver doesn't read: a `control_request`, a
    /// `control_response`, a `control_cancel_request`, or a type it doesn't
    /// know. The hook may answer through `input`. The driver reads no more of
    /// stdout until this returns, so anything that waits, such as a person's
    /// decision, belongs on a task of its own with a clone of `input`.
    async fn handle(&self, message: &Value, input: &ClaudeInput);

    /// One message the core driver read, after it sent the events the
    /// message means; the turn's `result` is the last, and messages after it
    /// aren't passed on. Does nothing unless the host needs it.
    async fn observe(&self, _message: &Value, _input: &ClaudeInput) {}
}

/// A hook with the input it answers through, as
/// [`pump`](super::turn::pump) takes it.
#[derive(Clone, Copy)]
pub struct Control<'a> {
    pub hook: &'a dyn ControlHook,
    pub input: &'a ClaudeInput,
}
