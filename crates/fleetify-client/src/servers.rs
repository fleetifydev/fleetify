//! How the user's servers stand as it changes, and ssh's questions with the
//! user's answers to them.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::protocol::{PromptAnswer, ServerEvent};
use crate::transport::{Socket, Transport, TransportError};

const PATH: &str = "/ws/remote";
const EVENTS_WAITING: usize = 256;
const ANSWERS_WAITING: usize = 16;
/// The wait before the socket is opened again, doubled by each try that
/// fails, up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(30);

/// What a socket is followed with.
pub struct Following {
    pub events: mpsc::Receiver<ServerEvent>,
    /// One that is sent while the socket is away is dropped: a prompt that
    /// still waits comes again with the next snapshot.
    pub answers: mpsc::Sender<PromptAnswer>,
}

/// The events, the way for the answers, and the task that carries both over
/// `transport`. The caller spawns it on a tokio runtime; it ends once the
/// events' receiver is dropped.
///
/// The backend gives a socket to the user whose token opened it: another user
/// needs another one.
pub fn follow(
    transport: Arc<dyn Transport>,
) -> (Following, impl Future<Output = ()> + Send + 'static) {
    let (heard, events) = mpsc::channel(EVENTS_WAITING);
    let (answers, mut given) = mpsc::channel(ANSWERS_WAITING);
    let task = async move {
        let mut wait = RETRY_FIRST;
        loop {
            let ended = tokio::select! {
                ended = listen(&*transport, &heard, &mut given) => ended,
                () = heard.closed() => return,
            };
            match ended {
                Ended::Lost => {
                    wait = RETRY_FIRST;
                    if heard.send(ServerEvent::Lost).await.is_err() {
                        return;
                    }
                }
                // It is only a moment until it is up.
                Ended::NotUp => wait = RETRY_FIRST,
                Ended::Refused => {}
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = heard.closed() => return,
            }
            wait = (wait * 2).min(RETRY_MAX);
        }
    };
    (Following { events, answers }, task)
}

/// How a try to follow the socket ended.
enum Ended {
    /// It was open.
    Lost,
    NotUp,
    Refused,
}

async fn listen(
    transport: &dyn Transport,
    heard: &mpsc::Sender<ServerEvent>,
    given: &mut mpsc::Receiver<PromptAnswer>,
) -> Ended {
    let mut socket = match transport.open_socket(PATH).await {
        Ok(socket) => socket,
        Err(TransportError::NotUp) => return Ended::NotUp,
        Err(_) => return Ended::Refused,
    };
    // Given while the socket was away.
    while given.try_recv().is_ok() {}
    let mut is_followed = false;
    let mut takes_answers = true;
    loop {
        tokio::select! {
            received = socket.receive() => {
                let Some(Ok(text)) = received else { break };
                let Ok(event) = serde_json::from_str(&text) else {
                    // Its text isn't logged: it may name a server.
                    continue;
                };
                if let ServerEvent::Error { error } = &event {
                    // The next socket gets a new token.
                    if error.starts_with("Unauthorized") {
                        transport.renew_access().await;
                    }
                    continue;
                }
                is_followed = true;
                if heard.send(event).await.is_err() {
                    break;
                }
            }
            answer = given.recv(), if takes_answers => match answer {
                Some(answer) => {
                    if send(&mut *socket, &answer).await.is_err() {
                        break;
                    }
                }
                None => takes_answers = false,
            },
        }
    }
    if is_followed {
        Ended::Lost
    } else {
        Ended::Refused
    }
}

async fn send(socket: &mut dyn Socket, answer: &PromptAnswer) -> Result<(), TransportError> {
    // Text and nothing else: it can always be written.
    let Ok(text) = serde_json::to_string(answer) else {
        return Ok(());
    };
    socket.send(text).await
}
