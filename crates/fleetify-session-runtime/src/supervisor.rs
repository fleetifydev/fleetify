//! The runtime's front: one [`Supervisor`] for every session, its settings,
//! and the subscriptions that follow a session.
//!
//! Each session gets an actor, started on its first message, that owns the
//! session's turn, its queue of sends, its prompts and its log. Every method
//! here is a message to that actor. A turn belongs to the runtime, not to a
//! connection: subscribers come and go without touching it. An actor with
//! nothing to do for a while ends, and the next message starts it again from
//! the log.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::actor::{self, Ending, Msg, Shared};
use crate::clock::Clock;
use crate::command::{Command, CommandOutcome, RejectReason};
use crate::driver::{Emitter, Port, TurnDriver, TurnEnd};
use crate::log::{LogPos, LogStore};
use crate::prompt::PromptBook;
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
    /// How often logged stream chunks are made durable. While a session's log
    /// can't be written, its recovery is first tried this long after the
    /// failure, then at waits that double, up to 30 s.
    pub chunk_flush: Duration,
    /// How many frames a subscriber's buffer holds.
    pub subscriber_buffer: usize,
    /// How long a turn has to return after Interrupt or Stop before its task
    /// is aborted.
    pub turn_grace: Duration,
    /// How long an actor with nothing to do lives on.
    pub idle_evict: Duration,
    /// The most records a session keeps outside a turn, and the most it holds
    /// unwritten while its log can't be written.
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
    registry: Arc<Mutex<Registry>>,
}

/// Every session's running actor, and what keeps one from starting.
///
/// The supervisor puts a message in an actor's mailbox only while it holds
/// this lock, or after finding the mailbox full, and an idle actor takes
/// itself out under the same lock only while its mailbox is empty, so no
/// message is lost to an actor that is ending.
#[derive(Default)]
pub(crate) struct Registry {
    /// Each running actor's mailbox.
    actors: HashMap<String, mpsc::Sender<Msg>>,
    /// The sessions forgotten: no actor starts for them again.
    forgotten: HashSet<String>,
    /// Set by [`Supervisor::shutdown`]: no actor starts again.
    closed: bool,
}

impl Registry {
    /// Takes the actor whose mailbox is `mailbox` out, if it is still the
    /// session's.
    pub(crate) fn remove(&mut self, session_id: &str, mailbox: &mpsc::Sender<Msg>) {
        if self
            .actors
            .get(session_id)
            .is_some_and(|tx| tx.same_channel(mailbox))
        {
            self.actors.remove(session_id);
        }
    }
}

pub(crate) fn lock(registry: &Mutex<Registry>) -> MutexGuard<'_, Registry> {
    registry.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Supervisor {
    /// A supervisor over `store`, with no driver yet: until
    /// [`install_driver`](Self::install_driver), a send is refused as not
    /// ready.
    pub fn new(store: LogStore, cfg: RuntimeConfig, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::new(Shared::new(store, cfg, clock)),
            registry: Arc::new(Mutex::new(Registry::default())),
        })
    }

    /// Installs the driver that runs every session's turns. Only the first
    /// call counts, and none after [`shutdown`](Self::shutdown).
    pub fn install_driver(&self, driver: Arc<dyn TurnDriver>) {
        if !self.shared.install_driver(driver) {
            tracing::warn!("a turn driver was already installed; the new one is ignored");
        }
    }

    /// Carries out `cmd` on the session, once however often it is sent. An
    /// Interrupt or a Stop is answered once it has been carried out. When the
    /// log can't be read to tell a retry from a new command, an Interrupt or a
    /// Stop is carried out all the same, and any other command is refused as
    /// not ready.
    pub async fn command(&self, session_id: &str, cmd: Command) -> CommandOutcome {
        let (reply, answer) = oneshot::channel();
        self.deliver(session_id, Msg::Command { cmd, reply }).await;
        answer
            .await
            .unwrap_or(CommandOutcome::Rejected(RejectReason::NotReady))
    }

    /// Ends the session's turn, as the host's own Interrupt: no ID, no expiry.
    /// It returns once the turn has ended, or was cut off after the grace; for
    /// an external turn, once its interrupt has returned.
    pub async fn interrupt(&self, session_id: &str) {
        self.halt(session_id, false).await;
    }

    /// Ends the session's turn and cancels what waits for the next one (its
    /// queued sends, and external turns), as the host's own Stop. It returns
    /// once the turn has ended, or was cut off after the grace; for an
    /// external turn, once its interrupt has returned.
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

    /// The session's state: [`SessionState::Idle`] for a session never seen.
    pub async fn state(&self, session_id: &str) -> SessionState {
        let (reply, state) = oneshot::channel();
        self.deliver(session_id, Msg::State { reply }).await;
        state.await.unwrap_or(SessionState::Idle)
    }

    /// Marks interrupted every session whose log shows a turn in flight, and
    /// each ID in `also` the log has never seen, and returns the IDs it
    /// marked, sorted.
    ///
    /// It is for the start of a process, before the first command: a turn the
    /// log shows in flight belonged to a process that has gone. For each, it
    /// starts a new epoch, keeps the decisions given during that turn to apply
    /// again when the agent asks the same, and records `interrupted` with the
    /// reason `process_restarted`. A session the log shows with no turn in
    /// flight is left alone, so a second call marks nothing, and so is one
    /// running a turn of this process. A session whose state row can't be
    /// read is left out, with a warning.
    ///
    /// A send or an external turn that reaches a session the log shows mid-turn
    /// before this has run reconciles that session the same way first.
    pub async fn reconcile(&self, also: &[String]) -> Vec<String> {
        let live = self
            .shared
            .store
            .live_sessions()
            .await
            .unwrap_or_else(|error| {
                tracing::error!(%error, "the sessions with a turn in flight couldn't be read");
                Vec::new()
            });
        let asked: HashSet<&str> = also.iter().map(String::as_str).collect();
        let ids: BTreeSet<&str> = live
            .iter()
            .map(String::as_str)
            .chain(asked.iter().copied())
            .collect();
        let mut marked = Vec::new();
        for id in ids {
            let (reply, done) = oneshot::channel();
            let also = asked.contains(id);
            self.deliver(id, Msg::Reconcile { also, reply }).await;
            if done.await.unwrap_or(false) {
                marked.push(id.to_owned());
            }
        }
        marked
    }

    /// Waits for the session's turn, in the same queue as its sends, then
    /// holds it for a turn the host runs itself: the session is `running`,
    /// and no send's turn starts until the [`ExternalTurn`] is finished or
    /// dropped. Interrupt and Stop call `interrupt`, and return once it has
    /// returned, without waiting for the turn to finish; a Stop also asks the
    /// driver to stop the session's container.
    ///
    /// Once the grace after an Interrupt or a Stop has run out, the session
    /// ends the turn whether or not its runner has finished, and the next
    /// turn may start: `interrupt` has to really end the runner, not merely
    /// ask it to. It must not call this session's [`stop`](Self::stop) or
    /// [`interrupt`](Self::interrupt) itself.
    ///
    /// A session that takes no turn (forgotten, archived, or after
    /// [`shutdown`](Self::shutdown)) gives a turn that has already ended, and
    /// so does a Stop that comes while this waits: the turn never starts.
    pub async fn begin_external_turn(
        &self,
        session_id: &str,
        interrupt: InterruptFn,
    ) -> ExternalTurn {
        let (reply, turn) = oneshot::channel();
        self.deliver(session_id, Msg::BeginExternal { interrupt, reply })
            .await;
        turn.await.unwrap_or_else(|_| ExternalTurn::ended())
    }

    /// Stops the session's turn and deletes its log. From then on every
    /// frame for the session is dropped, every command is refused as not
    /// ready, and nothing starts its actor again.
    pub async fn forget(&self, session_id: &str) {
        // Recorded first, so nothing starts an actor that would bring the
        // log back once it is deleted.
        let actor = {
            let mut registry = self.registry();
            registry.forgotten.insert(session_id.to_owned());
            registry.actors.remove(session_id)
        };
        if let Some(tx) = actor {
            let (reply, done) = oneshot::channel();
            if tx.send(Msg::Forget { reply }).await.is_ok() && done.await.is_ok() {
                return; // its actor deleted the log
            }
        }
        // No actor holds the log any more.
        if let Err(error) = self.shared.store.delete_session(session_id).await {
            tracing::error!(%session_id, %error, "the forgotten session's log couldn't be deleted");
        }
    }

    /// Starts a new epoch for the session and, before it returns, deletes
    /// every record of the old ones, so a cleared transcript leaves nothing
    /// behind in the log. The dedup rows stay, so a retried command is still a
    /// duplicate. A turn in flight goes on in the new epoch. When the log
    /// can't be written, no position from before the clear is resumed from,
    /// and the clear is finished once the log recovers.
    pub async fn reset_log(&self, session_id: &str) {
        let (reply, done) = oneshot::channel();
        self.deliver(session_id, Msg::ResetLog { reply }).await;
        let _ = done.await;
    }

    /// Writes what every actor holds and ends them, all at once, and lets go
    /// of the driver. A turn in flight is cut off where it is: the log still shows
    /// it in flight, for the next process to reconcile. What waits for a turn
    /// is cancelled as a Stop cancels it: a queued send is recorded as
    /// cancelled, and an external turn's runner gets a turn that has already
    /// ended. Afterwards nothing starts an actor again: a command is refused
    /// as not ready, and a subscription ends.
    pub async fn shutdown(&self) {
        let actors: Vec<mpsc::Sender<Msg>> = {
            let mut registry = self.registry();
            registry.closed = true;
            registry.actors.drain().map(|(_, tx)| tx).collect()
        };
        // Side by side, so one actor slow to write holds up none of the others.
        let mut ending = JoinSet::new();
        for tx in actors {
            ending.spawn(async move {
                let (reply, done) = oneshot::channel();
                if tx.send(Msg::Shutdown { reply }).await.is_ok() {
                    let _ = done.await;
                }
            });
        }
        while ending.join_next().await.is_some() {}
        self.shared.release_driver();
    }

    /// How many sessions have an actor running.
    #[cfg(any(test, feature = "test-util"))]
    pub fn live_actors(&self) -> usize {
        self.registry()
            .actors
            .values()
            .filter(|tx| !tx.is_closed())
            .count()
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        lock(&self.registry)
    }

    /// Sends `msg` to the session's actor, starting the actor when it isn't
    /// running. An actor that ended (its log couldn't be read) is started
    /// again once; when that one ends too, `msg` is dropped and its reply
    /// channel closes. For a forgotten session, or after shutdown, `msg` is
    /// dropped at once.
    async fn deliver(&self, session_id: &str, mut msg: Msg) {
        for _ in 0..2 {
            // Put in the mailbox under the registry's lock, so an idle actor
            // can't end between the two; a full mailbox is waited on outside it.
            let (tx, back) = {
                let mut registry = self.registry();
                let Some(tx) = self.actor(&mut registry, session_id) else {
                    return;
                };
                match tx.try_send(msg) {
                    Ok(()) => return,
                    Err(TrySendError::Full(back)) => (tx, back),
                    Err(TrySendError::Closed(back)) => {
                        registry.actors.remove(session_id);
                        msg = back;
                        continue;
                    }
                }
            };
            match tx.send(back).await {
                Ok(()) => return,
                Err(mpsc::error::SendError(back)) => msg = back,
            }
        }
    }

    /// The session's actor, started when there is none or it has ended.
    /// `None` for a forgotten session, or after shutdown.
    fn actor(&self, registry: &mut Registry, session_id: &str) -> Option<mpsc::Sender<Msg>> {
        if registry.closed || registry.forgotten.contains(session_id) {
            return None;
        }
        if let Some(tx) = registry.actors.get(session_id).filter(|tx| !tx.is_closed()) {
            return Some(tx.clone());
        }
        let tx = actor::spawn(
            Arc::clone(&self.shared),
            Arc::downgrade(&self.registry),
            session_id.to_owned(),
        );
        registry.actors.insert(session_id.to_owned(), tx.clone());
        Some(tx)
    }
}

/// What Interrupt and Stop call to end an [`ExternalTurn`]: the host's own
/// way to stop the runner that holds it. It runs in a task of its own, and
/// has to really end the runner: once the grace after the Interrupt or Stop
/// is over, the session ends the turn anyway. It must not call
/// [`Supervisor::stop`] or [`Supervisor::interrupt`] for its own session,
/// which would wait on it in turn until the grace ran out.
pub type InterruptFn = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A turn the host runs itself, holding the session's turn, from
/// [`Supervisor::begin_external_turn`].
///
/// Its frames go through its [`emitter`](Self::emitter), its permission
/// prompts through its [`prompts`](Self::prompts), and
/// [`finish`](Self::finish) ends it as a turn ends: after a Stop the session
/// is `stopped` whatever it ends with. Dropped without `finish`, it ends
/// `failed` at the stage `agent` with the reason `turn dropped`. Once the
/// grace after an Interrupt or a Stop has run out, the session ends it
/// whether or not its runner is still going, so the runner's
/// [`InterruptFn`] has to really stop it. Once it has ended, its emitter does
/// nothing, and every prompt it opens is cancelled at once.
#[must_use = "an external turn dropped without `finish` ends as failed"]
pub struct ExternalTurn {
    emitter: Emitter,
    prompts: PromptBook,
    /// Tells the session's actor how the turn ended. Dropping it says the
    /// turn was dropped.
    end: Option<oneshot::Sender<Ending>>,
}

impl ExternalTurn {
    pub(crate) fn new(port: Port, end: oneshot::Sender<Ending>) -> Self {
        Self {
            emitter: Emitter::new(port.clone()),
            prompts: PromptBook::new(port),
            end: Some(end),
        }
    }

    /// A turn that has already ended: its emitter reaches nothing, and its
    /// prompts are cancelled at once.
    pub(crate) fn ended() -> Self {
        let (tx, _) = mpsc::channel(1);
        let port = Port::Actor { tx, turn: 0 };
        Self {
            emitter: Emitter::new(port.clone()),
            prompts: PromptBook::new(port),
            end: None,
        }
    }

    /// Whether the turn had already ended when it was handed over: the
    /// session took no turn (it was forgotten or archived, or the runtime had
    /// shut down), or a Stop cancelled the wait. Its runner then runs nothing:
    /// the emitter reaches nothing and [`finish`](Self::finish) does nothing.
    ///
    /// It tells only how the turn stood at the hand-over: a turn handed over
    /// live stays `false` here after an Interrupt, a Stop or the grace has
    /// ended it.
    pub fn is_ended(&self) -> bool {
        self.end.is_none()
    }

    /// Sends the turn's frames to its session, as a driver's turn does.
    pub fn emitter(&self) -> Emitter {
        self.emitter.clone()
    }

    /// Puts the turn's permission prompts to the person, as a driver's turn
    /// does ([`TurnContext::prompts`](crate::TurnContext)): each is shown to
    /// every subscriber of the session, answered from any of them, and
    /// cancelled when the turn ends.
    pub fn prompts(&self) -> PromptBook {
        self.prompts.clone()
    }

    /// Ends the turn so, and returns once the session has carried that out.
    pub async fn finish(mut self, end: TurnEnd) {
        let Some(tx) = self.end.take() else {
            return;
        };
        let (applied, done) = oneshot::channel();
        if tx.send(Ending { end, applied }).is_ok() {
            let _ = done.await;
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
/// doesn't. When the session's log starts a new epoch (it recovered from
/// failed writes, or was cleared), every subscription is detached so, and
/// comes back with a `Resync`.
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
