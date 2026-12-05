//! One session's actor: the task that owns the session's turn, its queue of
//! sends, its prompts, its log writer and its subscribers.
//!
//! Everything that touches a session is a message to its actor, handled one
//! at a time, so nothing else needs a lock. The actor never waits on a turn, a
//! subscriber or the driver: a turn and every call to the driver run in a
//! task of their own and report back as a message, and a subscriber whose
//! buffer is full is detached, to come back by itself ([`crate::subscribers`]).
//! What keeps the actor and its log going beyond its turns (a log that can't
//! be written, the reconcile at start-up, forgetting, shutdown and eviction)
//! is in [`lifecycle`]. The rest of its work is grouped the same way:
//! [`command`], [`turn`], [`halt`], [`control`] (a turn's end and what runs
//! next) and [`output`] (records and subscribers).

mod command;
mod control;
mod halt;
mod lifecycle;
mod output;
mod turn;

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::clock::Clock;
use crate::coalesce::Coalescer;
use crate::command::{Command, CommandOutcome, ControlOp};
use crate::driver::{TurnDriver, TurnEnd, TurnMsg};
use crate::log::{LogStore, LogWriter};
use crate::prompt::Prompts;
use crate::state::SessionState;
use crate::subscribers::{Live, Request, Start, Subscribers};
use crate::supervisor::{ExternalTurn, InterruptFn, Registry, RuntimeConfig, TurnView};

/// How many messages an actor's mailbox holds.
pub(crate) const MAILBOX: usize = 1_024;

/// How long past its expiry a command's dedup row is kept. A retry that comes
/// late is then still answered as a duplicate, instead of as expired, which
/// might lead its sender to send it again under a new ID.
pub(crate) const DEDUP_RETENTION_MS: i64 = 3_600_000;

/// What every actor shares with the supervisor.
pub(crate) struct Shared {
    pub(crate) store: LogStore,
    pub(crate) cfg: RuntimeConfig,
    pub(crate) clock: Arc<dyn Clock>,
    driver: Mutex<DriverSlot>,
}

/// The driver, from its installation until shutdown lets go of it.
enum DriverSlot {
    Empty,
    Installed(Arc<dyn TurnDriver>),
    /// Shutdown let go of it, and none is installed again.
    Released,
}

impl Shared {
    pub(crate) fn new(store: LogStore, cfg: RuntimeConfig, clock: Arc<dyn Clock>) -> Self {
        Self {
            store,
            cfg,
            clock,
            driver: Mutex::new(DriverSlot::Empty),
        }
    }

    fn slot(&self) -> MutexGuard<'_, DriverSlot> {
        self.driver.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The driver, while one is installed.
    pub(crate) fn driver(&self) -> Option<Arc<dyn TurnDriver>> {
        match &*self.slot() {
            DriverSlot::Installed(driver) => Some(Arc::clone(driver)),
            DriverSlot::Empty | DriverSlot::Released => None,
        }
    }

    /// Installs `driver`, unless one was installed before. Returns whether it
    /// did.
    pub(crate) fn install_driver(&self, driver: Arc<dyn TurnDriver>) -> bool {
        let mut slot = self.slot();
        if !matches!(*slot, DriverSlot::Empty) {
            return false;
        }
        *slot = DriverSlot::Installed(driver);
        true
    }

    /// Lets go of the driver for good.
    pub(crate) fn release_driver(&self) {
        *self.slot() = DriverSlot::Released;
    }
}

/// A message to a session's actor.
pub(crate) enum Msg {
    Command {
        cmd: Command,
        reply: oneshot::Sender<CommandOutcome>,
    },
    /// The host's own Interrupt (`stop: false`) or Stop.
    Halt {
        stop: bool,
        reply: oneshot::Sender<()>,
    },
    Publish(Value),
    Subscribe(Request),
    State {
        reply: oneshot::Sender<SessionState>,
    },
    /// Holds the turn for the host's own runner once the queue reaches it.
    BeginExternal {
        interrupt: InterruptFn,
        reply: oneshot::Sender<ExternalTurn>,
    },
    /// Marks the session interrupted when its log shows a turn in flight or,
    /// with `also`, when the log has never seen it. Replies whether it did.
    Reconcile {
        also: bool,
        reply: oneshot::Sender<bool>,
    },
    /// Starts a new epoch and deletes every record of the old ones.
    ResetLog {
        reply: oneshot::Sender<()>,
    },
    /// Stops the turn, deletes the session's log and ends the actor.
    Forget {
        reply: oneshot::Sender<()>,
    },
    /// Writes what the actor holds and ends it.
    Shutdown {
        reply: oneshot::Sender<()>,
    },
    /// From a handle of the turn numbered `turn`.
    Turn {
        turn: u64,
        msg: TurnMsg,
    },
    /// The task of the turn numbered `turn` has finished.
    TurnDone {
        turn: u64,
        outcome: Outcome,
    },
    /// The external turn numbered `turn` has ended so. `applied` hears once
    /// that is carried out.
    ExternalEnd {
        turn: u64,
        end: TurnEnd,
        applied: Option<oneshot::Sender<()>>,
    },
    /// The call to end a turn numbered `call` has returned.
    HaltCallDone {
        call: u64,
    },
    /// The driver's control numbered `call` has returned this.
    ControlDone {
        call: u64,
        result: Result<Option<Value>, String>,
    },
}

/// How a turn's task finished.
pub(crate) enum Outcome {
    Returned(TurnEnd),
    Panicked,
    Aborted,
}

/// How an external turn's runner ended it, and who waits for that to be
/// carried out.
pub(crate) struct Ending {
    pub(crate) end: TurnEnd,
    pub(crate) applied: oneshot::Sender<()>,
}

/// Starts the actor of `session_id` and returns its mailbox. The actor loads
/// the session's log first; when it can't, it ends, and the messages it was
/// sent are dropped.
pub(crate) fn spawn(
    shared: Arc<Shared>,
    registry: Weak<Mutex<Registry>>,
    session_id: String,
) -> mpsc::Sender<Msg> {
    let (tx, rx) = mpsc::channel(MAILBOX);
    let me = tx.downgrade();
    tokio::spawn(async move {
        let writer = match LogWriter::load(shared.store.clone(), &session_id).await {
            Ok(writer) => writer,
            Err(error) => {
                tracing::error!(%session_id, %error, "the session's log can't be read");
                return;
            }
        };
        let coalescer = Coalescer::new(shared.cfg.coalesce_max_bytes);
        let retry_in = shared.cfg.chunk_flush;
        let actor = Actor {
            shared,
            registry,
            session_id,
            me,
            writer,
            coalescer,
            prompts: Prompts::default(),
            queue: VecDeque::new(),
            turn: None,
            turns: 0,
            halt_calls: Vec::new(),
            control: None,
            controls: VecDeque::new(),
            calls: 0,
            outstanding: 0,
            subs: Subscribers::default(),
            tick_at: None,
            flush_at: None,
            evict_at: None,
            degraded: false,
            retry_in,
            unkept_logged: false,
            clear_pending: false,
            forgetting: None,
            defer_flush: false,
            exit: false,
        };
        actor.run(rx).await;
    });
    tx
}

/// Called once an Interrupt or a Stop has been carried out.
type Done = Box<dyn FnOnce() + Send>;

/// What waits in the queue for the session's turn: behind the turn in flight,
/// or behind a call that holds turns back.
enum Queued {
    /// A send.
    Send {
        command_id: String,
        text: String,
        /// Its command record's seq.
        seq: u64,
        /// Whether it was accepted as queued: its turn then starts at its own
        /// first record, not at its command record ([`Actor::start_turn`]).
        queued: bool,
    },
    /// An external turn, whose runner waits for its handle.
    External {
        interrupt: InterruptFn,
        reply: oneshot::Sender<ExternalTurn>,
    },
}

/// The turn in flight.
struct Turn {
    /// Its handles carry this number; a message with any other is dropped.
    number: u64,
    command_id: Option<String>,
    start_seq: u64,
    /// Aborts a send's turn task; an external turn has none.
    abort: Option<AbortHandle>,
    interrupted: Arc<AtomicBool>,
    meta: Value,
    /// Set once Interrupt or Stop has reached the turn.
    halt: Option<Halt>,
    /// What ends an external turn; `None` for a send's turn.
    external: Option<InterruptFn>,
}

impl Drop for Turn {
    /// A send's turn task never outlives its turn: the actor drops the turn
    /// once it has ended, and an actor that panics drops it too.
    fn drop(&mut self) {
        if let Some(abort) = &self.abort {
            abort.abort();
        }
    }
}

/// An Interrupt or a Stop waiting for its turn to end.
struct Halt {
    stop: bool,
    /// When the turn's task is aborted if it hasn't returned.
    deadline: Instant,
    done: Vec<Done>,
}

/// A call that ends a turn (the driver's interrupt or stop, or an external
/// turn's interrupt) that hasn't returned. It holds back the next turn until
/// it returns, or until the grace since it was made is over, so it can't
/// reach a turn that starts after it.
struct HaltCall {
    call: u64,
    deadline: Instant,
    /// Called once it has returned, or once the grace is over.
    done: Vec<Done>,
}

/// What woke the actor.
enum Event {
    Msg(Msg),
    Tick,
    Flush,
    Grace,
    HaltCallsDue,
    Evict,
}

struct Actor {
    shared: Arc<Shared>,
    /// The supervisor's actors, which an idle actor leaves as it ends.
    registry: Weak<Mutex<Registry>>,
    session_id: String,
    /// The actor's own mailbox, for its turns' handles. Weak, so the actor
    /// ends once nothing else can reach it.
    me: mpsc::WeakSender<Msg>,
    writer: LogWriter,
    coalescer: Coalescer,
    prompts: Prompts,
    queue: VecDeque<Queued>,
    turn: Option<Turn>,
    /// The last turn number handed out.
    turns: u64,
    /// The calls that end a turn still holding turns back.
    halt_calls: Vec<HaltCall>,
    /// The number of the driver's control being applied. While one is, no
    /// turn starts and later controls wait, so commands apply in order.
    control: Option<u64>,
    /// Controls waiting for the one being applied.
    controls: VecDeque<ControlOp>,
    /// The last number handed out to a call.
    calls: u64,
    /// How many calls (to end a turn, or controls) haven't returned, however
    /// long ago they were made.
    outstanding: usize,
    subs: Subscribers,
    /// When the held stream chunk is released.
    tick_at: Option<Instant>,
    /// When buffered records are flushed or, while the log is degraded, when
    /// its recovery is tried again.
    flush_at: Option<Instant>,
    /// When the actor ends, if it still has nothing to do then.
    evict_at: Option<Instant>,
    /// Set by a failed write: the records published since aren't all
    /// written. The session carries on live until a new epoch recovers the
    /// log ([`Actor::recover`]).
    degraded: bool,
    /// How long after a failed write, or a failed try at recovering the
    /// log, the next try comes: one chunk flush at first, doubling with each
    /// failed try up to 30 s, and one chunk flush again once the log
    /// recovers.
    retry_in: Duration,
    /// Whether a record went out unkept during this degraded spell, so that
    /// is logged once.
    unkept_logged: bool,
    /// Set when clearing the log couldn't start its new epoch: the recovery's
    /// new epoch deletes the old ones instead.
    clear_pending: bool,
    /// While the session is being forgotten: what hears that its log is gone.
    /// Nothing is written while it is set.
    forgetting: Option<oneshot::Sender<()>>,
    /// Set while a halt is applied: records are published and buffered, and
    /// the halt flushes them once it has reached the turn ([`Actor::halt`]).
    defer_flush: bool,
    /// Set once the actor is to end after the event in hand.
    exit: bool,
}

/// Sleeps until `at`, or forever when it is `None`.
async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Stands in for a wait too long to count from now, such as a setting of
/// [`Duration::MAX`]: about 30 years.
const FAR_FUTURE: Duration = Duration::from_secs(86_400 * 365 * 30);

/// The instant `wait` from now, or [`FAR_FUTURE`] from now when that is too
/// far away to represent. Every timer the actor sets is counted so, since
/// adding a duration to an instant panics when the sum overflows.
fn deadline_after(wait: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(wait).unwrap_or_else(|| now + FAR_FUTURE)
}

impl Actor {
    async fn run(mut self, mut rx: mpsc::Receiver<Msg>) {
        loop {
            let grace = self
                .turn
                .as_ref()
                .and_then(|turn| turn.halt.as_ref())
                .map(|halt| halt.deadline);
            let halt_calls_due = self.halt_calls.iter().map(|call| call.deadline).min();
            // Every branch only picks the event; a flush, which isn't
            // cancel-safe, runs after the select, never inside it.
            let event = tokio::select! {
                msg = rx.recv() => match msg {
                    Some(msg) => Event::Msg(msg),
                    None => break,
                },
                () = sleep_until(self.tick_at) => Event::Tick,
                () = sleep_until(self.flush_at) => Event::Flush,
                () = sleep_until(grace) => Event::Grace,
                () = sleep_until(halt_calls_due) => Event::HaltCallsDue,
                () = sleep_until(self.evict_at) => Event::Evict,
            };
            let active = matches!(event, Event::Msg(_));
            match event {
                Event::Msg(msg) => self.handle(msg).await,
                Event::Tick => self.release_held(),
                Event::Flush => self.write_back().await,
                Event::Grace => self.cut_off().await,
                Event::HaltCallsDue => {
                    let now = Instant::now();
                    let (due, kept): (Vec<HaltCall>, Vec<HaltCall>) =
                        std::mem::take(&mut self.halt_calls)
                            .into_iter()
                            .partition(|call| call.deadline <= now);
                    self.halt_calls = kept;
                    due.into_iter()
                        .flat_map(|call| call.done)
                        .for_each(|done| done());
                    self.start_next().await;
                }
                Event::Evict => self.evict(&rx).await,
            }
            if self.forgetting.is_some() && self.turn.is_none() {
                return self.finish_forget().await;
            }
            if self.exit {
                return;
            }
            self.arm_flush();
            self.arm_evict(active);
        }
        self.close().await;
    }

    async fn handle(&mut self, msg: Msg) {
        if self.forgetting.is_some() {
            return self.handle_forgetting(msg).await;
        }
        match msg {
            Msg::Command { cmd, reply } => self.command(cmd, reply).await,
            Msg::Halt { stop, reply } => {
                let done: Done = Box::new(move || {
                    let _ = reply.send(());
                });
                self.halt(stop, done).await;
            }
            Msg::Publish(frame) => self.emit(frame).await,
            Msg::Subscribe(request) => self.attach(request).await,
            Msg::State { reply } => {
                let _ = reply.send(self.state());
            }
            Msg::BeginExternal { interrupt, reply } => {
                self.queue.push_back(Queued::External { interrupt, reply });
                self.start_next().await;
            }
            Msg::Reconcile { also, reply } => {
                let marked = self.reconcile(also).await;
                let _ = reply.send(marked);
            }
            Msg::ResetLog { reply } => {
                self.reset_log().await;
                let _ = reply.send(());
            }
            Msg::Forget { reply } => self.forget(reply),
            Msg::Shutdown { reply } => {
                self.shutdown().await;
                let _ = reply.send(());
            }
            Msg::Turn { turn, msg } => self.on_turn_msg(turn, msg).await,
            Msg::TurnDone { turn, outcome } => {
                if self.is_current(turn) {
                    self.end_turn(outcome).await;
                }
            }
            Msg::ExternalEnd { turn, end, applied } => {
                if self.is_current(turn) {
                    self.end_turn(Outcome::Returned(end)).await;
                }
                if let Some(applied) = applied {
                    let _ = applied.send(());
                }
            }
            Msg::HaltCallDone { call } => {
                self.halt_call_done(call);
                self.start_next().await;
            }
            Msg::ControlDone { call, result } => self.control_done(call, result).await,
        }
    }

    fn now(&self) -> i64 {
        self.shared.clock.now_ms()
    }

    fn state(&self) -> SessionState {
        self.writer.meta().state
    }

    fn is_current(&self, turn: u64) -> bool {
        self.turn.as_ref().is_some_and(|t| t.number == turn)
    }

    /// Attaches a subscriber. The held chunk and the buffered records go to
    /// the log first, so it holds everything published so far; when that
    /// write fails, the replay reads what it couldn't write from the writer.
    /// The subscriber then gets what comes before the live frames (its start
    /// and its replay) with the reply, and every frame published after it.
    ///
    /// While the log is degraded a new subscription starts afresh, whatever
    /// position it asks for: that position may be among the records a
    /// recovery drops.
    async fn attach(&mut self, request: Request) {
        self.release_held();
        let _ = self.flush().await;
        let start = match request.start {
            Start::Subscribe(Some(_)) if self.degraded => Start::Subscribe(None),
            start => start,
        };
        let live = Live {
            session_id: &self.session_id,
            store: &self.shared.store,
            writer: &self.writer,
            turn: self.turn.as_ref().map(|turn| {
                let view = TurnView {
                    command_id: turn.command_id.clone(),
                    meta: turn.meta.clone(),
                };
                (turn.start_seq, view)
            }),
        };
        let opening = live.opening(start).await;
        self.subs.attach(request, opening);
    }

    /// Nothing can reach the actor any more. No turn is in flight, since a
    /// turn's handles reach it; what is left is written.
    async fn close(&mut self) {
        self.prompts.cancel_all();
        self.release_held();
        self.write_back().await;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn dropping_a_turn_aborts_its_task() {
        let task = tokio::spawn(std::future::pending::<()>());
        let turn = Turn {
            number: 1,
            command_id: Some("c1".into()),
            start_seq: 1,
            abort: Some(task.abort_handle()),
            interrupted: Arc::new(AtomicBool::new(false)),
            meta: Value::Null,
            halt: None,
            external: None,
        };
        drop(turn); // as when the actor that owns it panics
        let ended = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("the turn's task ends with its turn");
        assert!(ended.is_err_and(|error| error.is_cancelled()));
    }
}
