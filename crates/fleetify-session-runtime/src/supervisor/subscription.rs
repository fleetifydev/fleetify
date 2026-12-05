//! Following a session: a [`Subscription`] and the events it delivers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::actor::Msg;
use crate::log::LogPos;
use crate::state::SessionState;
use crate::subscribers::{Item, Request, Start};
use crate::wire;

use super::Supervisor;

impl Supervisor {
    /// Follows the session. Its first event is a [`SubEvent::Init`].
    ///
    /// From `resume`, when the log can still go on from it, the `Init` has
    /// `resumed: true` and that position, and the frames after it follow.
    /// Otherwise the `Init` has `resumed: false`: with a turn in flight, its
    /// position is just before the turn's first record, and the turn's frames
    /// follow from that record; with none, its position is the newest and
    /// nothing follows. While the session's log can't be written, it always
    /// starts so, whatever `resume` is. Every frame published after that comes
    /// too, in order and once each, however slowly the subscription is read.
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
}

/// A session's events for one subscriber, from [`Supervisor::subscribe`].
///
/// Its buffer holds [`RuntimeConfig::subscriber_buffer`] live frames. When it
/// is read too slowly and the buffer fills, the session detaches it rather
/// than skip a frame. It then delivers what was buffered and attaches again
/// by itself from the last position it delivered: silently when the log
/// still holds what came after, or with one [`SubEvent::Resync`] when it
/// doesn't. When the session's log starts a new epoch (it recovered from
/// failed writes, or was cleared), every subscription is detached so, and
/// comes back with a `Resync`.
///
/// [`RuntimeConfig::subscriber_buffer`]: super::RuntimeConfig::subscriber_buffer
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
