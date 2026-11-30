//! The runtime's front: one [`Supervisor`] for every session, its settings,
//! and the subscriptions that follow a session.
//!
//! Each session gets an actor, started on its first message, that owns the
//! session's turn, its queue of sends, its prompts and its log. Every method
//! here is a message to that actor. A turn belongs to the runtime, not to a
//! connection: subscribers come and go without touching it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::actor::{self, Msg, Shared};
use crate::clock::Clock;
use crate::command::{Command, CommandOutcome, RejectReason};
use crate::driver::TurnDriver;
use crate::log::{LogPos, LogStore};
use crate::state::SessionState;
use crate::subscribers::{Item, Request, Start};
use crate::wire;

/// The runtime's settings. [`Default`] holds the values the app runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeConfig {
    /// How long a stream chunk is held for the chunks after it to merge in.
    pub coalesce_tick: Duration,
    /// A held chunk whose text reaches this many bytes is released at once.
    pub coalesce_max_bytes: usize,
    /// How often logged stream chunks are made durable.
    pub chunk_flush: Duration,
    /// How many frames a subscriber's buffer holds.
    pub subscriber_buffer: usize,
    /// How long a turn has to return after Interrupt or Stop before its task
    /// is aborted.
    pub turn_grace: Duration,
    /// How long an actor with nothing to do lives on.
    pub idle_evict: Duration,
    /// The most records a session keeps outside a turn.
    pub max_retained: u64,
    /// How many records a session keeps when it has too many.
    pub retain_after_cut: u64,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            coalesce_tick: Duration::from_millis(50),
            coalesce_max_bytes: 16 * 1024,
            chunk_flush: Duration::from_millis(250),
            subscriber_buffer: 1_024,
            turn_grace: Duration::from_secs(5),
            idle_evict: Duration::from_secs(600),
            max_retained: 5_000,
            retain_after_cut: 1_000,
        }
    }
}

/// Runs every session's actor.
pub struct Supervisor {
    shared: Arc<Shared>,
    actors: Mutex<HashMap<String, mpsc::Sender<Msg>>>,
}

impl Supervisor {
    /// A supervisor over `store`, with no driver yet: until
    /// [`install_driver`](Self::install_driver), a send is refused as not
    /// ready.
    pub fn new(store: LogStore, cfg: RuntimeConfig, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::new(Shared {
                store,
                cfg,
                clock,
                driver: OnceLock::new(),
            }),
            actors: Mutex::new(HashMap::new()),
        })
    }

    /// Installs the driver that runs every session's turns. Only the first
    /// call counts.
    pub fn install_driver(&self, driver: Arc<dyn TurnDriver>) {
        if self.shared.driver.set(driver).is_err() {
            tracing::warn!("a turn driver was already installed; the new one is ignored");
        }
    }

    /// Carries out `cmd` on the session, once however often it is sent. An
    /// Interrupt or a Stop is answered once it has been carried out.
    pub async fn command(&self, session_id: &str, cmd: Command) -> CommandOutcome {
        let (reply, answer) = oneshot::channel();
        self.deliver(session_id, Msg::Command { cmd, reply }).await;
        answer
            .await
            .unwrap_or(CommandOutcome::Rejected(RejectReason::NotReady))
    }

    /// Ends the session's turn, as the host's own Interrupt: no ID, no expiry.
    /// It returns once the turn has ended, or was cut off after the grace.
    pub async fn interrupt(&self, session_id: &str) {
        self.halt(session_id, false).await;
    }

    /// Ends the session's turn and cancels its queued sends, as the host's own
    /// Stop. It returns once the turn has ended, or was cut off after the
    /// grace.
    pub async fn stop(&self, session_id: &str) {
        self.halt(session_id, true).await;
    }

    async fn halt(&self, session_id: &str, stop: bool) {
        let (reply, done) = oneshot::channel();
        self.deliver(session_id, Msg::Halt { stop, reply }).await;
        let _ = done.await; // an actor that has gone has no turn to end
    }

    /// Logs a frame from outside a turn and publishes it to the session.
    pub async fn publish(&self, session_id: &str, frame: Value) {
        self.deliver(session_id, Msg::Publish(frame)).await;
    }

    /// Follows the session. Its first event is a [`SubEvent::Init`].
    ///
    /// From `resume`, when the log can still go on from it, the `Init` has
    /// `resumed: true` and that position, and the frames after it follow.
    /// Otherwise the `Init` has `resumed: false`: with a turn in flight, its
    /// position is just before the turn's first record, and the turn's frames
    /// follow from that record; with none, its position is the newest and
    /// nothing follows. Every frame published after that comes too, in order
    /// and once each, however slowly the subscription is read.
    pub async fn subscribe(
        self: &Arc<Self>,
        session_id: &str,
        resume: Option<LogPos>,
    ) -> Subscription {
        let mut subscription = Subscription {
            session_id: session_id.to_owned(),
            rt: Arc::downgrade(self),
            feed: None,
            queue: VecDeque::new(),
            pos: None,
        };
        if let Some((feed, opening)) = self.attach(session_id, Start::Subscribe(resume)).await {
            subscription.feed = Some(feed);
            subscription.queue.extend(opening);
        }
        subscription
    }

    /// Attaches a subscriber to the session from `start`: its feed of live
    /// frames, and what comes before them. `None` when the session's actor
    /// has gone.
    async fn attach(&self, session_id: &str, start: Start) -> Option<(Feed, Vec<Item>)> {
        let (tx, rx) = mpsc::channel(self.shared.cfg.subscriber_buffer.max(1));
        let detached = Arc::new(AtomicBool::new(false));
        let (reply, opening) = oneshot::channel();
        let request = Request {
            start,
            tx,
            detached: Arc::clone(&detached),
            reply,
        };
        self.deliver(session_id, Msg::Subscribe(request)).await;
        let opening = opening.await.ok()?; // an actor that has gone dropped the request
        Some((Feed { rx, detached }, opening))
    }

    /// The session's state: [`SessionState::Idle`] for a session never seen.
    pub async fn state(&self, session_id: &str) -> SessionState {
        let (reply, state) = oneshot::channel();
        self.deliver(session_id, Msg::State { reply }).await;
        state.await.unwrap_or(SessionState::Idle)
    }

    /// Sends `msg` to the session's actor, starting the actor when it isn't
    /// running. An actor that ended (its log couldn't be read) is started
    /// again once; when that one ends too, `msg` is dropped and its reply
    /// channel closes.
    async fn deliver(&self, session_id: &str, msg: Msg) {
        let Err(mpsc::error::SendError(msg)) = self.actor(session_id).send(msg).await else {
            return;
        };
        let _ = self.actor(session_id).send(msg).await;
    }

    /// The session's actor, started when there is none or it has ended.
    fn actor(&self, session_id: &str) -> mpsc::Sender<Msg> {
        let mut actors = self.actors.lock().unwrap_or_else(PoisonError::into_inner);
        match actors.get(session_id) {
            Some(tx) if !tx.is_closed() => tx.clone(),
            _ => {
                let tx = actor::spawn(Arc::clone(&self.shared), session_id.to_owned());
                actors.insert(session_id.to_owned(), tx.clone());
                tx
            }
        }
    }
}

/// A session's events for one subscriber, from [`Supervisor::subscribe`].
///
/// Its buffer holds [`RuntimeConfig::subscriber_buffer`] live frames. When it
/// is read too slowly and the buffer fills, the session detaches it rather
/// than skip a frame. It then delivers what was buffered and attaches again
/// by itself from the last position it delivered: silently when the log
/// still holds what came after, or with one [`SubEvent::Resync`] when it
/// doesn't.
pub struct Subscription {
    session_id: String,
    rt: Weak<Supervisor>,
    /// The live frames, while attached.
    feed: Option<Feed>,
    /// What came with the last attach, delivered before the feed.
    queue: VecDeque<Item>,
    /// The position of the last event delivered.
    pos: Option<LogPos>,
}

/// A subscription's buffer of live frames.
struct Feed {
    rx: mpsc::Receiver<Item>,
    /// Set by the session when it detached this feed for being full.
    detached: Arc<AtomicBool>,
}

impl Subscription {
    /// The next event, or `None` once the subscription has ended: the
    /// session's actor or the supervisor has gone. Cancelling it loses
    /// nothing: an event it hasn't returned is still the next one.
    pub async fn next(&mut self) -> Option<SubEvent> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Some(self.delivered(item));
            }
            let item = match self.feed.as_mut() {
                Some(feed) => feed.rx.recv().await,
                None => return None,
            };
            if let Some(item) = item {
                return Some(self.delivered(item));
            }
            // The feed has ended, and everything it buffered was delivered.
            let detached = self
                .feed
                .as_ref()
                .is_some_and(|feed| feed.detached.load(Ordering::SeqCst));
            if !detached || !self.come_back().await {
                self.feed = None;
                return None;
            }
        }
    }

    /// The session this follows.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    fn delivered(&mut self, (pos, event): Item) -> SubEvent {
        self.pos = Some(pos);
        event
    }

    /// Attaches again from the last position delivered, after the feed was
    /// detached for being full. Returns `false` when it can't. The old feed
    /// stays until the new one is in place, so a call cancelled while it
    /// waits only means the next one tries again.
    async fn come_back(&mut self) -> bool {
        let (Some(rt), Some(pos)) = (self.rt.upgrade(), self.pos) else {
            return false;
        };
        let Some((feed, opening)) = rt.attach(&self.session_id, Start::Return(pos)).await else {
            return false;
        };
        self.feed = Some(feed);
        self.queue.extend(opening);
        true
    }
}

/// What a subscriber gets.
#[derive(Debug, Clone, PartialEq)]
pub enum SubEvent {
    /// The first event: where the subscriber starts.
    Init(Attach),
    /// Start again from here: what came before can't be continued from.
    Resync(Attach),
    /// A frame of the session, with its `session_id` and `seq`.
    Frame(Value),
}

impl SubEvent {
    /// The event as the frame a connection sends.
    pub fn to_wire(&self, session_id: &str) -> Value {
        match self {
            Self::Init(attach) => wire::attach_frame("init", session_id, attach),
            Self::Resync(attach) => wire::attach_frame("resync", session_id, attach),
            Self::Frame(frame) => frame.clone(),
        }
    }
}

/// Where a subscriber starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Attach {
    /// The position the frames after this continue from.
    pub pos: LogPos,
    pub state: SessionState,
    /// Whether this continues from the position the subscriber asked for.
    pub resumed: bool,
    /// The turn in flight, if one is.
    pub turn: Option<TurnView>,
}

/// The turn in flight, as a subscriber attaching mid-turn sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnView {
    /// The send that started it.
    pub command_id: Option<String>,
    /// What the turn set with [`TurnContext::set_meta`](crate::TurnContext::set_meta);
    /// `null` until it does.
    pub meta: Value,
}
