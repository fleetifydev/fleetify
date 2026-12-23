//! Every session's status as it changes, whether the session is followed or
//! not.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::protocol::StatusChange;
use crate::transport::{Transport, TransportError};

const PATH: &str = "/events/status";
const CHANGES_WAITING: usize = 256;
/// The wait before the stream is opened again, doubled by each try that
/// fails, up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

/// The changes, and the task that hears them over `transport`. The caller
/// spawns it on a tokio runtime; it ends once the receiver is dropped.
///
/// One that happens while the stream is away is missed: the list of sessions
/// has every status too.
pub fn changes(
    transport: Arc<dyn Transport>,
) -> (
    mpsc::Receiver<StatusChange>,
    impl Future<Output = ()> + Send + 'static,
) {
    let (heard, changes) = mpsc::channel(CHANGES_WAITING);
    let task = async move {
        let mut wait = RETRY_FIRST;
        loop {
            let opened = tokio::select! {
                opened = listen(&*transport, &heard) => opened,
                () = heard.closed() => return,
            };
            if opened {
                wait = RETRY_FIRST;
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = heard.closed() => return,
            }
            wait = (wait * 2).min(RETRY_MAX);
        }
    };
    (changes, task)
}

/// Hears changes until the stream ends. Whether it opened.
async fn listen(transport: &dyn Transport, heard: &mpsc::Sender<StatusChange>) -> bool {
    let mut stream = match transport.open_events(PATH).await {
        Ok(stream) => stream,
        Err(error) => {
            // The token expired, or was signed out elsewhere.
            if error == (TransportError::Refused { status: 401 }) {
                transport.renew_access().await;
            }
            return false;
        }
    };
    let mut lines = Lines::default();
    while let Some(Ok(bytes)) = stream.next().await {
        for change in lines.read(&bytes) {
            if heard.send(change).await.is_err() {
                return true;
            }
        }
    }
    true
}

/// Reads the stream's events: blocks of `name: value` lines, each block ended
/// by an empty line.
#[derive(Default)]
struct Lines {
    rest: Vec<u8>,
    status: bool,
    data: String,
}

impl Lines {
    fn read(&mut self, bytes: &[u8]) -> Vec<StatusChange> {
        self.rest.extend_from_slice(bytes);
        let mut changes = Vec::new();
        while let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                let data = std::mem::take(&mut self.data);
                if std::mem::take(&mut self.status) {
                    changes.extend(serde_json::from_str(&data).ok());
                }
            } else if let Some(name) = line.strip_prefix("event:") {
                self.status = name.trim_start() == "status";
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data.push_str(data);
            }
        }
        changes
    }
}
