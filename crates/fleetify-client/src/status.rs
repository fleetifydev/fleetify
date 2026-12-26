//! Every session's status as it changes, whether the session is followed or
//! not.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::events::Lines;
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
        let events = lines.read(&bytes).into_iter();
        let changes = events.filter(|event| event.name == "status");
        for change in changes.filter_map(|event| serde_json::from_str(&event.data).ok()) {
            if heard.send(change).await.is_err() {
                return true;
            }
        }
    }
    true
}
