//! Following sessions over the one socket they share.
//!
//! [`connect`] gives a [`Live`] to tell it what to follow and send, the
//! [`Events`] that come back, and the task that does the work. While nothing
//! is followed there is no socket. When the socket goes, the task opens
//! another, picks every session up where it was and writes the unconfirmed
//! commands again ([`crate::resume`]).

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant};

use crate::protocol::{now_ms, Command, CommandFrame, Event, Frame, Send as Message, StreamFrame};
use crate::resume::{Positions, Unconfirmed};
use crate::transport::{Socket, Transport, TransportError};

/// The socket all sessions share.
const PATH: &str = "/ws/sessions";
/// How many events may wait to be read. Past that the socket isn't read
/// either, and the backend closes one that takes nothing for 10 seconds. The
/// next goes on from where each session was.
const EVENTS_WAITING: usize = 1024;
/// The wait before the first try for another socket, doubled by each failure
/// up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_millis(1_500);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// The wait before a session whose subscription ended is followed again,
/// doubled while it keeps ending within [`QUICK_END`], up to [`RETRY_MAX`].
const REFOLLOW_FIRST: Duration = Duration::from_secs(1);
const QUICK_END: Duration = Duration::from_secs(60);
/// The least time between two new access tokens asked for because the backend
/// refused the socket's.
const RENEW_EVERY: Duration = Duration::from_secs(30);

/// What the connection does and what the backend says.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// A socket is open, and the followed sessions are asked for on it.
    Connected,
    /// There is no socket: the last one closed, or none could be opened.
    /// Another is tried after `retry_in`. Not said of a socket that went
    /// because nothing is followed any more.
    Disconnected {
        retry_in: Duration,
        /// Why, unless the backend just closed it.
        error: Option<TransportError>,
    },
    /// A frame of a followed session. Those already seen are left out.
    Frame(Box<Frame>),
}

/// The events, in the order they happened. Dropping it ends the task.
pub type Events = mpsc::Receiver<LiveEvent>;

/// Tells the connection what to follow and what to send. No call waits, so
/// all are safe on a UI thread. The task ends once every clone is dropped.
#[derive(Clone)]
pub struct Live {
    asks: mpsc::UnboundedSender<Ask>,
}

enum Ask {
    Follow(String),
    FollowAfresh(String),
    Unfollow(String),
    Command(CommandFrame),
    Forget(String),
}

impl Live {
    /// Follows `session_id`. Its first event is an [`Event::Attached`].
    pub fn follow(&self, session_id: &str) {
        self.ask(Ask::Follow(session_id.to_owned()));
    }

    /// Follows `session_id` from the start of the turn that runs, whatever
    /// was seen of it: for a view that let go of a turn that goes on, as
    /// after an interrupt the backend refused.
    pub fn follow_afresh(&self, session_id: &str) {
        self.ask(Ask::FollowAfresh(session_id.to_owned()));
    }

    /// Stops following `session_id`. What runs there goes on. A command it
    /// hasn't confirmed isn't written again.
    pub fn unfollow(&self, session_id: &str) {
        self.ask(Ask::Unfollow(session_id.to_owned()));
    }

    /// Sends the user's `message` to `session_id`, and follows it. Returns
    /// the command's ID, which an [`Event::CommandAccepted`], an
    /// [`Event::CommandRejected`] or an [`Event::Error`] then names. An error
    /// without one may say that the backend doesn't have the session:
    /// [`unfollow`](Self::unfollow) it, or its commands are written again on
    /// every new socket.
    pub fn send(&self, session_id: &str, message: impl Into<String>) -> String {
        let message = Message {
            message: message.into(),
            ..Message::default()
        };
        self.command(session_id, Command::Send(message))
    }

    /// Ends `session_id`'s turn and keeps its agent. Returns the command's
    /// ID, as [`send`](Self::send) does.
    pub fn interrupt(&self, session_id: &str) -> String {
        self.command(session_id, Command::Interrupt)
    }

    /// Gives `session_id` a command, and follows it. Returns the command's
    /// ID, as [`send`](Self::send) does.
    pub fn command(&self, session_id: &str, command: Command) -> String {
        let command_id = uuid::Uuid::new_v4().to_string();
        self.write(CommandFrame {
            expires_at: now_ms() + command.ttl_ms(),
            command,
            session_id: session_id.to_owned(),
            command_id: command_id.clone(),
        });
        command_id
    }

    /// As [`command`](Self::command), for a caller that names the command and
    /// says how long it is good for.
    pub fn write(&self, command: CommandFrame) {
        self.ask(Ask::Command(command));
    }

    /// Doesn't write a command again that the backend hasn't confirmed.
    pub fn forget(&self, command_id: &str) {
        self.ask(Ask::Forget(command_id.to_owned()));
    }

    fn ask(&self, ask: Ask) {
        // It fails only once the task has ended, with nobody left to tell.
        let _ = self.asks.send(ask);
    }
}

/// A connection over `transport`. The caller spawns the task on a tokio
/// runtime; it ends when the [`Live`]s or the [`Events`] are gone.
pub fn connect(
    transport: Arc<dyn Transport>,
) -> (Live, Events, impl Future<Output = ()> + Send + 'static) {
    let (asks, asked) = mpsc::unbounded_channel();
    let (events, received) = mpsc::channel(EVENTS_WAITING);
    let connection = Connection {
        transport,
        asked,
        events,
        followed: BTreeSet::new(),
        positions: Positions::default(),
        unconfirmed: Unconfirmed::default(),
        refollows: HashMap::new(),
        renewed: None,
    };
    let task = async move {
        // An end is one of the two sides going away: nothing to report.
        let _ = connection.run().await;
    };
    (Live { asks }, received, task)
}

/// The [`Live`]s or the [`Events`] are gone.
struct Ended;

/// Why a socket isn't used any more.
enum Done {
    /// Nothing is followed.
    Idle,
    /// It closed, or broke and how.
    Lost(Option<TransportError>),
}

/// A session whose subscription ended.
struct Refollow {
    /// When it is followed again, or was.
    at: Instant,
    /// How many times in a row it ended quickly.
    tries: u32,
    waiting: bool,
}

struct Connection {
    transport: Arc<dyn Transport>,
    asked: mpsc::UnboundedReceiver<Ask>,
    events: mpsc::Sender<LiveEvent>,
    followed: BTreeSet<String>,
    positions: Positions,
    unconfirmed: Unconfirmed,
    refollows: HashMap<String, Refollow>,
    /// When a new access token was last asked for.
    renewed: Option<Instant>,
}

impl Connection {
    async fn run(mut self) -> Result<(), Ended> {
        let mut failures = 0;
        loop {
            // Nothing to follow: no socket until there is.
            while self.followed.is_empty() {
                let ask = self.asked.recv().await.ok_or(Ended)?;
                self.note(ask);
            }
            let done = match self.transport.open_socket(PATH).await {
                Ok(socket) => {
                    failures = 0;
                    self.tell(LiveEvent::Connected).await?;
                    self.serve(socket).await?
                }
                Err(error) => Done::Lost(Some(error)),
            };
            let Done::Lost(lost) = done else { continue };
            let retry_in = jittered(doubled(RETRY_FIRST, failures));
            failures += 1;
            self.tell(LiveEvent::Disconnected {
                retry_in,
                error: lost,
            })
            .await?;
            let retry_at = Instant::now() + retry_in;
            loop {
                tokio::select! {
                    () = sleep_until(retry_at) => break,
                    ask = self.asked.recv() => {
                        self.note(ask.ok_or(Ended)?);
                    }
                }
            }
        }
    }

    async fn tell(&self, event: LiveEvent) -> Result<(), Ended> {
        self.events.send(event).await.map_err(|_| Ended)
    }

    /// Takes in what is asked. Returns the frames that carry it out, for an
    /// open socket; without one, the next socket's start covers it.
    fn note(&mut self, ask: Ask) -> Vec<String> {
        match ask {
            Ask::Follow(id) => self.follow(id),
            Ask::FollowAfresh(id) => {
                self.positions.forget(&id);
                self.followed.insert(id.clone());
                if let Some(refollow) = self.refollows.get_mut(&id) {
                    refollow.waiting = false;
                }
                vec![self.subscribe(vec![id])]
            }
            Ask::Unfollow(id) => {
                self.positions.forget(&id);
                self.unconfirmed.drop_session(&id);
                self.refollows.remove(&id);
                if !self.followed.remove(&id) {
                    return vec![];
                }
                vec![text(&StreamFrame::Unsubscribe {
                    session_ids: vec![id],
                })]
            }
            Ask::Forget(command_id) => {
                self.unconfirmed.settle(&command_id);
                vec![]
            }
            Ask::Command(command) => {
                // The backend only interrupts a session that is followed, and
                // the answer to a send comes on its stream.
                let mut frames = self.follow(command.session_id.clone());
                frames.push(text(&command));
                self.unconfirmed.add(command);
                frames
            }
        }
    }

    fn follow(&mut self, id: String) -> Vec<String> {
        if self.followed.insert(id.clone()) {
            vec![self.subscribe(vec![id])]
        } else {
            vec![]
        }
    }

    fn subscribe(&self, session_ids: Vec<String>) -> String {
        let resume = self.positions.of(&session_ids);
        text(&StreamFrame::Subscribe {
            session_ids,
            resume,
        })
    }

    /// Uses `socket` until it closes, or nothing is followed any more.
    async fn serve(&mut self, mut socket: Box<dyn Socket>) -> Result<Done, Ended> {
        self.refollows.values_mut().for_each(|r| r.waiting = false);
        let mut start = vec![self.subscribe(self.followed.iter().cloned().collect())];
        start.extend(self.unconfirmed.iter().map(text));
        if let Err(error) = write(&mut *socket, start).await {
            return Ok(Done::Lost(Some(error)));
        }

        // The event that waits for room. Until it has gone nothing more is
        // read, but what is asked, an interrupt above all, still goes out.
        let mut waiting: Option<LiveEvent> = None;
        let events = self.events.clone();
        while !self.followed.is_empty() {
            let refollow = self.next_refollow();
            let frames = tokio::select! {
                ask = self.asked.recv() => {
                    self.note(ask.ok_or(Ended)?)
                }
                room = events.reserve(), if waiting.is_some() => {
                    let room = room.map_err(|_| Ended)?;
                    if let Some(event) = waiting.take() {
                        room.send(event);
                    }
                    continue;
                }
                received = socket.receive(), if waiting.is_none() => {
                    match received {
                        Some(Ok(received)) => {
                            waiting = self.read(&received).await;
                            continue;
                        }
                        Some(Err(error)) => return Ok(Done::Lost(Some(error))),
                        None => return Ok(Done::Lost(None)),
                    }
                }
                () = sleep_until(refollow.unwrap_or_else(Instant::now)), if refollow.is_some() => {
                    self.refollow_due()
                }
            };
            if let Err(error) = write(&mut *socket, frames).await {
                // Its place in the log counts as reached: the next socket
                // won't bring it again.
                if let Some(event) = waiting {
                    self.tell(event).await?;
                }
                return Ok(Done::Lost(Some(error)));
            }
        }
        Ok(Done::Idle)
    }

    /// What a frame means for the connection, and the event it is, if any.
    async fn read(&mut self, received: &str) -> Option<LiveEvent> {
        let frame = Frame::parse(received).ok()?;
        let Some(id) = &frame.session_id else {
            // The backend refuses the socket's token so, then closes it. The
            // next socket gets a new token.
            if matches!(&frame.event, Event::Error { error, .. } if error.starts_with("Unauthorized"))
            {
                self.renew_access().await;
            }
            return None;
        };
        // Written before the backend read that it isn't followed any more.
        if !self.followed.contains(id) {
            return None;
        }
        match (&frame.event, frame.seq) {
            (Event::Attached(attach), _) => self.positions.begin(id, attach.position),
            (_, Some(seq)) if !self.positions.advance(id, seq) => return None,
            _ => {}
        }
        match &frame.event {
            Event::CommandAccepted { command_id, .. }
            | Event::CommandRejected { command_id, .. }
            | Event::Error {
                command_id: Some(command_id),
                ..
            } => self.unconfirmed.settle(command_id),
            Event::SubscriptionEnded => self.follow_later(id.clone()),
            _ => {}
        }
        Some(LiveEvent::Frame(Box::new(frame)))
    }

    async fn renew_access(&mut self) {
        if self.renewed.is_some_and(|at| at.elapsed() <= RENEW_EVERY) {
            return;
        }
        self.renewed = Some(Instant::now());
        // Without a new one the next socket fails, and says why.
        self.transport.renew_access().await;
    }

    fn follow_later(&mut self, id: String) {
        let now = Instant::now();
        let tries = match self.refollows.get(&id) {
            Some(last) if now.saturating_duration_since(last.at) < QUICK_END => last.tries + 1,
            _ => 0,
        };
        let refollow = Refollow {
            at: now + doubled(REFOLLOW_FIRST, tries),
            tries,
            waiting: true,
        };
        self.refollows.insert(id, refollow);
    }

    fn next_refollow(&self) -> Option<Instant> {
        self.refollows
            .values()
            .filter(|refollow| refollow.waiting)
            .map(|refollow| refollow.at)
            .min()
    }

    /// Follows the sessions whose wait is over, from where they were.
    fn refollow_due(&mut self) -> Vec<String> {
        let now = Instant::now();
        let mut due = Vec::new();
        for (id, refollow) in &mut self.refollows {
            if refollow.waiting && refollow.at <= now {
                refollow.waiting = false;
                due.push(id.clone());
            }
        }
        if due.is_empty() {
            return vec![];
        }
        vec![self.subscribe(due)]
    }
}

async fn write(socket: &mut dyn Socket, frames: Vec<String>) -> Result<(), TransportError> {
    for frame in frames {
        socket.send(frame).await?;
    }
    Ok(())
}

/// `frame` as it is written.
fn text(frame: &impl Serialize) -> String {
    // Maps with string keys, strings and numbers: nothing serde_json refuses.
    serde_json::to_string(frame).unwrap_or_default()
}

fn doubled(first: Duration, times: u32) -> Duration {
    first
        .saturating_mul(2_u32.saturating_pow(times))
        .min(RETRY_MAX)
}

/// Between half of `wait` and all of it, so windows that lost the same
/// backend don't all come back at once.
fn jittered(wait: Duration) -> Duration {
    wait.mul_f64(rand::random_range(0.5..=1.0))
}
