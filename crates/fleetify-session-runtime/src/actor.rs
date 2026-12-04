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
//! is in [`lifecycle`].

mod lifecycle;

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::clock::Clock;
use crate::coalesce::{is_chunk, Coalescer};
use crate::command::{
    admit, admit_unrecorded, Admission, Command, CommandOutcome, ControlOp, Op, RejectReason,
};
use crate::driver::{Port, TurnContext, TurnDriver, TurnEnd, TurnInput, TurnMsg};
use crate::log::{LogPos, LogStore, LogWriter, Record, RecordKind, StoreError};
use crate::prompt::{Opened, PromptSpec, Prompts, Resolver};
use crate::state::{FailStage, SessionState};
use crate::subscribers::{Live, Request, Start, Subscribers};
use crate::supervisor::{ExternalTurn, InterruptFn, Registry, RuntimeConfig, TurnView};
use crate::wire;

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

    // ---- commands ----

    async fn command(&mut self, cmd: Command, reply: oneshot::Sender<CommandOutcome>) {
        let kind = cmd.op.kind();
        let now = self.now();
        let refuse = |reply: oneshot::Sender<CommandOutcome>, reason| {
            let _ = reply.send(CommandOutcome::Rejected(reason));
        };
        let admission = match admit(
            &self.shared.store,
            &self.session_id,
            self.writer.meta(),
            &cmd,
            now,
        )
        .await
        {
            Ok(admission) => admission,
            // A person must always be able to end a turn, and an Interrupt or
            // a Stop carried out twice does no harm, so one whose ID can't be
            // looked up is judged as one the log hasn't recorded: still
            // refused when late or from another owner.
            Err(error) if matches!(cmd.op, Op::Interrupt | Op::Stop) => {
                tracing::warn!(
                    session_id = %self.session_id, command_id = %cmd.id, kind, %error,
                    "a command couldn't be checked against the log; it is judged as new"
                );
                admit_unrecorded(self.writer.meta(), &cmd, now)
            }
            Err(error) => {
                tracing::warn!(
                    session_id = %self.session_id, command_id = %cmd.id, kind, %error,
                    "a command couldn't be checked against the log"
                );
                return refuse(reply, RejectReason::NotReady);
            }
        };
        match admission {
            Admission::Fresh => {}
            Admission::Duplicate(pos) => {
                let _ = reply.send(CommandOutcome::Duplicate { pos });
                return;
            }
            Admission::Rejected(reason) => return refuse(reply, reason),
        }
        let Command {
            id,
            expires_at_ms,
            op,
            ..
        } = cmd;
        let not_ready = |reply| refuse(reply, RejectReason::NotReady);
        match op {
            Op::Send { text } => {
                // An archived session takes no turn.
                if self.shared.driver().is_none() || self.state() == SessionState::Archived {
                    return not_ready(reply);
                }
                let queued = !self.may_start_turn() || !self.queue.is_empty();
                let payload = wire::command_payload(&id, kind, queued, Some(&text));
                let Some(pos) = self.record_command(&id, expires_at_ms, payload, None).await else {
                    return not_ready(reply);
                };
                let _ = reply.send(CommandOutcome::Accepted { pos, queued });
                self.queue.push_back(Queued::Send {
                    command_id: id,
                    text,
                    seq: pos.seq,
                    queued,
                });
                self.start_next().await;
            }
            Op::Interrupt | Op::Stop => {
                let payload = wire::command_payload(&id, kind, false, None);
                let pos = self.record_halt(&id, expires_at_ms, payload);
                let outcome = CommandOutcome::Accepted { pos, queued: false };
                let done: Done = Box::new(move || {
                    let _ = reply.send(outcome);
                });
                self.halt(matches!(op, Op::Stop), done).await;
            }
            Op::Answer {
                prompt_id,
                digest,
                answer,
                always_tool,
            } => {
                // Judged before anything is recorded, so a refused answer
                // leaves no trace and a new one is judged afresh.
                if let Err(reason) = self.prompts.check(&prompt_id, &digest) {
                    return refuse(reply, reason);
                }
                let payload = wire::command_payload(&id, kind, false, None);
                let decision =
                    wire::decision_payload(Some(&prompt_id), &digest, answer.clone(), false);
                let extra = Some((RecordKind::Decision, decision));
                let Some(pos) = self
                    .record_command(&id, expires_at_ms, payload, extra)
                    .await
                else {
                    return not_ready(reply);
                };
                // Nothing ran since the check, so the prompt is still open.
                if let Err(reason) =
                    self.prompts
                        .answer(&prompt_id, &digest, answer, always_tool.as_deref())
                {
                    tracing::error!(
                        session_id = %self.session_id, command_id = %id, reason = reason.as_str(),
                        "a recorded answer found its prompt gone"
                    );
                }
                let _ = reply.send(CommandOutcome::Accepted { pos, queued: false });
                if self.prompts.pending() == 0 && self.state() == SessionState::WaitingApproval {
                    self.set_state(SessionState::Running, None, None).await;
                }
            }
            Op::Control(control) => {
                if self.shared.driver().is_none() {
                    return not_ready(reply);
                }
                let payload = wire::command_payload(&id, kind, false, None);
                let Some(pos) = self.record_command(&id, expires_at_ms, payload, None).await else {
                    return not_ready(reply);
                };
                let _ = reply.send(CommandOutcome::Accepted { pos, queued: false });
                self.controls.push_back(control);
                self.next_control();
            }
        }
    }

    /// Records an accepted command, with `extra` after it, and makes them
    /// durable before anything else happens, so a command is carried out only
    /// once its record would stop a retry. Returns the command record's
    /// position, or `None` when they couldn't be made durable: then nothing of
    /// them is left for a later flush, nothing was published, and the command
    /// is to be refused as not ready.
    ///
    /// While the log is degraded, a new epoch has to recover it first.
    async fn record_command(
        &mut self,
        command_id: &str,
        expires_at_ms: i64,
        payload: Value,
        extra: Option<(RecordKind, Value)>,
    ) -> Option<LogPos> {
        if self.degraded && !self.recover().await {
            return None;
        }
        self.release_held();
        // Records an earlier flush left behind go first, on their own, so a
        // failure below drops only this command's.
        if self.writer.has_pending() && self.flush().await.is_err() {
            return None;
        }
        let now = self.now();
        let mut records = vec![self
            .writer
            .push_command(command_id, expires_at_ms, payload, now)];
        if let Some((kind, payload)) = extra {
            records.push(self.writer.push(kind, payload, now));
        }
        // Only this command's records are buffered: when they can't be
        // written they are dropped, and the log is as it was, not degraded.
        if let Err(error) = self.writer.flush().await {
            tracing::warn!(
                session_id = %self.session_id, %command_id, %error,
                "a command's record couldn't be written, so the command is refused"
            );
            self.writer.discard_pending();
            return None;
        }
        for record in &records {
            self.publish(record);
        }
        Some(records[0].pos)
    }

    /// Records an Interrupt or a Stop, which apply whether or not the log can
    /// be written: a person must always be able to end a turn. The record is
    /// published and buffered, not flushed: the halt that follows reaches the
    /// turn first, and its flush then writes this record ahead of the halt's
    /// own ([`Self::halt`]). Nor does this try to recover a degraded log; the
    /// record then waits in the buffer, which the recovery drops (a retried
    /// Interrupt or Stop is idempotent, and its effect is in the session's
    /// state).
    fn record_halt(&mut self, command_id: &str, expires_at_ms: i64, payload: Value) -> LogPos {
        self.release_held();
        let command = Some((command_id, expires_at_ms));
        let record = self.log_record(RecordKind::Command, payload, command);
        self.publish(&record);
        record.pos
    }

    // ---- turns ----

    /// Starts the turn of the send `command_id`, whose command record is at
    /// `command_seq`.
    async fn start_turn(
        &mut self,
        command_id: String,
        text: String,
        command_seq: u64,
        queued: bool,
    ) {
        let (Some(driver), Some(tx)) = (self.shared.driver(), self.me.upgrade()) else {
            // No driver, which a send checks for, or nothing left to reach
            // this actor: the runtime is going away.
            tracing::warn!(session_id = %self.session_id, %command_id, "a turn couldn't start");
            return;
        };
        let reconciled = self.reconcile_unowned_turn().await;
        self.turns += 1;
        let number = self.turns;
        let interrupted = Arc::new(AtomicBool::new(false));
        let port = Port::Actor {
            tx: tx.clone(),
            turn: number,
        };
        let ctx = TurnContext::new(self.session_id.clone(), port, Arc::clone(&interrupted));
        // Replaces what an earlier turn left unused, even with nothing.
        self.prompts.remember(self.writer.meta().remembered.clone());
        // A send that started at once has its command record as its turn's
        // first record. One that waited in the queue starts at its
        // `preparing`, so what was logged while it waited, such as the end
        // of the turn before it, isn't replayed as part of its turn; so does
        // one whose command record a reconcile just left in the epoch
        // before. A held chunk goes to the log first, so `preparing` takes
        // the seq read here.
        self.release_held();
        let start_seq = if queued || reconciled {
            self.writer.meta().next_seq
        } else {
            command_seq
        };
        self.writer.meta_mut().turn_start_seq = Some(start_seq);
        self.set_state(SessionState::Preparing, None, None).await;
        let input = TurnInput {
            command_id: command_id.clone(),
            text,
        };
        let task = tokio::spawn(async move { driver.run_turn(ctx, input).await });
        let abort = task.abort_handle();
        tokio::spawn(async move {
            let outcome = match task.await {
                Ok(end) => Outcome::Returned(end),
                Err(error) if error.is_panic() => Outcome::Panicked,
                Err(_) => Outcome::Aborted,
            };
            let _ = tx
                .send(Msg::TurnDone {
                    turn: number,
                    outcome,
                })
                .await;
        });
        self.turn = Some(Turn {
            number,
            command_id: Some(command_id),
            start_seq,
            abort: Some(abort),
            interrupted,
            meta: Value::Null,
            halt: None,
            external: None,
        });
    }

    /// Starts an external turn: the session's turn is held for the host's
    /// own runner, which gets its handle. It sets `running` and the turn's
    /// first record as a send's turn does. Its prompts get none of the
    /// remembered decisions, which belong to a send's turn, and it leaves the
    /// logged ones alone.
    async fn start_external(
        &mut self,
        interrupt: InterruptFn,
        reply: oneshot::Sender<ExternalTurn>,
    ) {
        if reply.is_closed() {
            return; // its runner stopped waiting
        }
        let Some(tx) = self.me.upgrade() else {
            return;
        };
        self.reconcile_unowned_turn().await;
        if !self.state().can_transition_to(SessionState::Preparing) {
            // An archived session takes no turn.
            let _ = reply.send(ExternalTurn::ended());
            return;
        }
        self.turns += 1;
        let number = self.turns;
        // What a send's turn left unused answers none of this turn's prompts.
        self.prompts.remember(Vec::new());
        self.release_held();
        let start_seq = self.writer.meta().next_seq;
        self.writer.meta_mut().turn_start_seq = Some(start_seq);
        self.set_state(SessionState::Preparing, None, None).await;
        self.set_state(SessionState::Running, None, None).await;
        let (end_tx, end_rx) = oneshot::channel::<Ending>();
        let ended = tx.clone();
        tokio::spawn(async move {
            let (end, applied) = match end_rx.await {
                Ok(Ending { end, applied }) => (end, Some(applied)),
                Err(_) => {
                    let reason = "turn dropped".to_owned();
                    let stage = FailStage::Agent;
                    (TurnEnd::Failed { stage, reason }, None)
                }
            };
            let msg = Msg::ExternalEnd {
                turn: number,
                end,
                applied,
            };
            let _ = ended.send(msg).await;
        });
        self.turn = Some(Turn {
            number,
            command_id: None,
            start_seq,
            abort: None,
            interrupted: Arc::new(AtomicBool::new(false)),
            meta: Value::Null,
            halt: None,
            external: Some(interrupt),
        });
        let port = Port::Actor { tx, turn: number };
        // A runner that stopped waiting drops its handle, and the turn ends.
        let _ = reply.send(ExternalTurn::new(port, end_tx));
    }

    async fn on_turn_msg(&mut self, turn: u64, msg: TurnMsg) {
        if !self.is_current(turn) {
            return msg.refuse(); // a turn that has ended changes nothing
        }
        match msg {
            TurnMsg::Emit(frame) => self.emit(frame).await,
            TurnMsg::MarkRunning => {
                if self.state() == SessionState::Preparing {
                    self.set_state(SessionState::Running, None, None).await;
                }
            }
            TurnMsg::SetMeta(meta) => {
                if let Some(turn) = self.turn.as_mut() {
                    turn.meta = meta;
                }
            }
            TurnMsg::Ask(spec, resolve) => self.ask(spec, resolve).await,
        }
    }

    async fn ask(&mut self, spec: PromptSpec, resolve: Resolver) {
        if self.turn.as_ref().is_some_and(|turn| turn.halt.is_some()) {
            return resolve(None); // an interrupted turn opens no prompt
        }
        let id = spec.id.clone(); // an automatic answer has none of its own
        match self.prompts.open(spec, resolve) {
            Opened::Asked { frame, .. } => {
                self.append(RecordKind::Prompt, frame).await;
                if self.state() == SessionState::Running {
                    self.set_state(SessionState::WaitingApproval, None, None)
                        .await;
                }
            }
            Opened::Auto { digest, answer } => {
                let payload = wire::decision_payload(id.as_deref(), &digest, answer, true);
                self.append(RecordKind::Decision, payload).await;
            }
        }
    }

    /// Interrupt (`stop: false`) or Stop. A Stop first cancels what waits in
    /// the queue ([`Self::cancel_queued`]), also when it follows an Interrupt,
    /// and lets go of the control being applied.
    ///
    /// Nothing is flushed until the halt has reached the turn: its records,
    /// and a command's record pushed before it ([`Self::record_halt`]), are
    /// published as they come and written by one flush at the end, so a log
    /// that waits or fails never holds a halt back.
    ///
    /// With a turn in flight it first sets the turn's interrupted flag and
    /// cancels its prompts. Then, with a send's turn, it asks the driver to
    /// end it, and calls `done` once the turn has ended or been cut off after
    /// the grace. With an external turn it calls the turn's interrupt instead
    /// (a Stop also asks the driver to stop), and calls `done` once the
    /// interrupt has returned, or the grace is over, without waiting for the
    /// turn to finish. With none, an Interrupt does nothing, and a Stop asks
    /// the driver to stop and moves the session to `stopped`; `done` is
    /// called once that is flushed.
    async fn halt(&mut self, stop: bool, done: Done) {
        self.defer_flush = true;
        let done_now = self.apply_halt(stop, done).await;
        self.defer_flush = false;
        let _ = self.flush().await;
        if let Some(done) = done_now {
            done();
        }
    }

    /// What [`Self::halt`] does before its flush. Returns `done` when it is
    /// to be called once that flush is over.
    async fn apply_halt(&mut self, stop: bool, done: Done) -> Option<Done> {
        if let Some(turn) = &self.turn {
            turn.interrupted.store(true, Ordering::SeqCst);
            self.cancel_prompts().await;
        }
        if stop {
            self.cancel_queued().await;
            self.release_control();
        }
        let deadline = deadline_after(self.shared.cfg.turn_grace);
        let Some(turn) = self.turn.as_mut() else {
            if stop {
                self.call_driver(true);
                let state = self.state();
                // An archived session stays archived.
                if state != SessionState::Stopped && state.can_transition_to(SessionState::Stopped)
                {
                    self.set_state(SessionState::Stopped, None, None).await;
                }
            }
            return Some(done);
        };
        let external = turn.external.clone();
        let call = match &mut turn.halt {
            None => {
                turn.halt = Some(Halt {
                    stop,
                    deadline,
                    done: Vec::new(),
                });
                true
            }
            Some(halt) => {
                let escalate = stop && !halt.stop; // a Stop after an Interrupt
                halt.stop |= stop;
                escalate
            }
        };
        if let Some(interrupt) = external {
            // A Stop also stops the session's container, as for a send's turn.
            if call && stop {
                self.call_driver(true);
            }
            // Called on every Interrupt and Stop: it is the runner's only way
            // to hear of them.
            self.call_interrupt(interrupt, done);
            return None;
        }
        if let Some(halt) = self.turn.as_mut().and_then(|turn| turn.halt.as_mut()) {
            halt.done.push(done);
        }
        if call {
            self.call_driver(stop);
        }
        None
    }

    /// Cancels everything waiting in the queue, as a Stop does when it is
    /// applied: each send gets a `send_cancelled` frame, and each external
    /// turn's runner gets a turn that has already ended, with no frame, so it
    /// never starts. What is sent after the Stop waits, and runs once the turn
    /// has ended.
    async fn cancel_queued(&mut self) {
        for waiting in std::mem::take(&mut self.queue) {
            match waiting {
                Queued::Send { command_id, .. } => {
                    let frame = json!({"type": "send_cancelled", "command_id": command_id});
                    self.append(RecordKind::Frame, frame).await;
                }
                Queued::External { reply, .. } => {
                    let _ = reply.send(ExternalTurn::ended());
                }
            }
        }
    }

    /// Asks the driver to interrupt or stop the session ([`Self::halt_call`]).
    fn call_driver(&mut self, stop: bool) {
        let Some(driver) = self.shared.driver() else {
            return;
        };
        let session_id = self.session_id.clone();
        self.halt_call(Vec::new(), async move {
            if stop {
                driver.stop(&session_id).await;
            } else {
                driver.interrupt(&session_id).await;
            }
        });
    }

    /// Calls an external turn's interrupt ([`Self::halt_call`]); `done` is
    /// called once it has returned, or once the grace is over.
    fn call_interrupt(&mut self, interrupt: InterruptFn, done: Done) {
        self.halt_call(vec![done], async move { interrupt().await });
    }

    /// Makes a call that ends a turn, in a task of its own: the actor never
    /// waits on it. The call holds back the next turn until it returns, or
    /// until the grace since it was made is over, so it can't reach a turn
    /// that starts after it; `done` is called at the first of those. It keeps
    /// the actor from being evicted until it returns.
    fn halt_call(&mut self, done: Vec<Done>, call: impl Future<Output = ()> + Send + 'static) {
        self.calls += 1;
        let number = self.calls;
        self.halt_calls.push(HaltCall {
            call: number,
            deadline: deadline_after(self.shared.cfg.turn_grace),
            done,
        });
        self.outstanding += 1;
        let session_id = self.session_id.clone();
        let me = self.me.clone();
        tokio::spawn(async move {
            // In a task of its own, so a call that panics still comes back.
            if let Err(error) = tokio::spawn(call).await {
                tracing::error!(%session_id, %error, "a call to end a turn didn't return");
            }
            if let Some(tx) = me.upgrade() {
                let _ = tx.send(Msg::HaltCallDone { call: number }).await;
            }
        });
    }

    /// A call that ends a turn has returned: what waited on it goes on.
    fn halt_call_done(&mut self, call: u64) {
        self.outstanding = self.outstanding.saturating_sub(1);
        if let Some(i) = self.halt_calls.iter().position(|c| c.call == call) {
            let call = self.halt_calls.remove(i);
            call.done.into_iter().for_each(|done| done());
        }
    }

    /// The grace after Interrupt or Stop is over: aborts the turn's task, or
    /// stops waiting for an external turn to finish, and ends the turn.
    async fn cut_off(&mut self) {
        if let Some(turn) = &self.turn {
            match &turn.abort {
                Some(abort) => {
                    tracing::warn!(
                        session_id = %self.session_id,
                        "the turn didn't return within the grace, so its task was aborted"
                    );
                    abort.abort();
                }
                None => tracing::warn!(
                    session_id = %self.session_id,
                    "the external turn didn't finish within the grace, so it was ended"
                ),
            }
        }
        self.end_turn(Outcome::Aborted).await;
    }

    /// Ends the turn in flight: its handles go dead, its prompts are
    /// cancelled, the remembered decisions it had are let go, the session
    /// takes the state the turn ended in, the log is compacted to the turn's
    /// start, and the next queued send starts. While the session is being
    /// forgotten, nothing of that is recorded.
    async fn end_turn(&mut self, outcome: Outcome) {
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        if self.forgetting.is_some() {
            self.prompts.cancel_all();
            if let Some(halt) = turn.halt.take() {
                halt.done.into_iter().for_each(|done| done());
            }
            return;
        }
        self.cancel_prompts().await;
        let (state, stage, reason) = match (&turn.halt, outcome) {
            (Some(halt), _) if halt.stop => (SessionState::Stopped, None, None),
            (Some(_), _) => (SessionState::Idle, None, Some("interrupted_by_user".into())),
            (None, Outcome::Returned(TurnEnd::Completed)) => (SessionState::Idle, None, None),
            (None, Outcome::Returned(TurnEnd::Failed { stage, reason })) => {
                (SessionState::Failed, Some(stage), Some(reason))
            }
            (None, Outcome::Panicked) => (
                SessionState::Failed,
                Some(FailStage::Agent),
                Some("turn task panicked".to_owned()),
            ),
            (None, Outcome::Aborted) => (
                SessionState::Failed,
                Some(FailStage::Agent),
                Some("turn task aborted".to_owned()),
            ),
        };
        let meta = self.writer.meta_mut();
        meta.turn_start_seq = None;
        // A send's turn was handed the remembered decisions as it started
        // (a decision reconciled after a crash applies in that turn only).
        if turn.external.is_none() {
            meta.remembered.clear();
        }
        self.set_state(state, stage, reason.as_deref()).await;
        if !self.degraded {
            self.upkeep(turn.start_seq).await;
        }
        if let Some(halt) = turn.halt.take() {
            halt.done.into_iter().for_each(|done| done());
        }
        self.start_next().await;
    }

    /// Whether a turn may start now: none is in flight, no call that ends a
    /// turn is holding turns back, and no control is being applied or
    /// waiting.
    fn may_start_turn(&self) -> bool {
        self.turn.is_none()
            && self.halt_calls.is_empty()
            && self.control.is_none()
            && self.controls.is_empty()
    }

    /// Hands the next waiting control to the driver, in a task of its own,
    /// unless one is being applied. Its result comes back as a message.
    fn next_control(&mut self) {
        if self.control.is_some() {
            return;
        }
        let Some(driver) = self.shared.driver() else {
            return;
        };
        let Some(op) = self.controls.pop_front() else {
            return;
        };
        self.calls += 1;
        let call = self.calls;
        self.control = Some(call);
        self.outstanding += 1;
        let session_id = self.session_id.clone();
        let me = self.me.clone();
        tokio::spawn(async move {
            // In a task of its own, so a control that panics still comes back
            // and doesn't hold turns and later controls back for good.
            let control = {
                let session_id = session_id.clone();
                tokio::spawn(async move { driver.control(&session_id, op).await })
            };
            let result = match control.await {
                Ok(result) => result,
                Err(error) => {
                    tracing::error!(%session_id, %error, "the driver's control didn't return");
                    Ok(None)
                }
            };
            if let Some(tx) = me.upgrade() {
                let _ = tx.send(Msg::ControlDone { call, result }).await;
            }
        });
    }

    /// A control has returned: publishes the driver's frame, or an `error`
    /// frame, also for a control a Stop let go of, then lets what waited on
    /// it go on. A control that panicked comes back as `Ok(None)` and
    /// publishes nothing.
    async fn control_done(&mut self, call: u64, result: Result<Option<Value>, String>) {
        self.outstanding = self.outstanding.saturating_sub(1);
        match result {
            Ok(Some(frame)) => self.emit(frame).await,
            Ok(None) => {}
            Err(error) => self.emit(json!({"type": "error", "error": error})).await,
        }
        if self.control == Some(call) {
            self.control = None;
            self.next_control();
        }
        self.start_next().await;
    }

    /// A Stop lets go of the control being applied: it no longer holds back
    /// turns or the controls after it, and its result is published when it
    /// comes.
    fn release_control(&mut self) {
        self.control = None;
        self.next_control();
    }

    /// Starts the turn of what waits first in the queue, when nothing holds
    /// it back. An external turn whose runner stopped waiting is skipped.
    async fn start_next(&mut self) {
        while self.may_start_turn() {
            match self.queue.pop_front() {
                Some(Queued::Send {
                    command_id,
                    text,
                    seq,
                    queued,
                }) => self.start_turn(command_id, text, seq, queued).await,
                Some(Queued::External { interrupt, reply }) => {
                    self.start_external(interrupt, reply).await;
                }
                None => return,
            }
        }
    }

    /// At a turn's end: compacts the log to the start of the turn that just
    /// ended, and purges the dedup rows of commands that can no longer come.
    async fn upkeep(&mut self, turn_start_seq: u64) {
        let store = &self.shared.store;
        if let Err(error) = store.compact(&self.session_id, turn_start_seq).await {
            tracing::warn!(session_id = %self.session_id, %error, "the session's log couldn't be compacted");
        }
        if let Err(error) = store.purge_commands(self.now() - DEDUP_RETENTION_MS).await {
            tracing::warn!(%error, "expired commands couldn't be purged from the log");
        }
    }

    /// Moves the session to `to` and records the change. Every state change
    /// the actor makes comes through here, and must be a move the transition
    /// table allows; only a reconcile of a turn left by a process that has
    /// gone sets a state directly.
    async fn set_state(
        &mut self,
        to: SessionState,
        stage: Option<FailStage>,
        reason: Option<&str>,
    ) {
        let from = self.state();
        debug_assert!(
            from.can_transition_to(to),
            "{} -> {} isn't an allowed move",
            from.as_str(),
            to.as_str()
        );
        self.writer.meta_mut().state = to;
        self.append(RecordKind::State, wire::state_payload(to, stage, reason))
            .await;
        self.report_state(from, to);
    }

    /// Tells the driver, when one is installed, that the session moved from
    /// `from` to `to` ([`TurnDriver::state_changed`]); the move is recorded
    /// by now.
    fn report_state(&self, from: SessionState, to: SessionState) {
        if let Some(driver) = self.shared.driver() {
            driver.state_changed(&self.session_id, from, to);
        }
    }

    /// Cancels the open prompts, each asker hearing `None`, and closes each
    /// one's card: a `prompt_resolved` frame with `cancelled`, oldest first,
    /// for the windows that follow the session and for one that resumes.
    async fn cancel_prompts(&mut self) {
        for id in self.prompts.cancel_all() {
            let frame = json!({"type": "prompt_resolved", "id": id, "cancelled": true});
            self.append(RecordKind::Frame, frame).await;
        }
    }

    // ---- records and subscribers ----

    /// A frame from a turn or from outside one. Stream chunks go through the
    /// coalescer; every frame it releases is logged and published, in order.
    async fn emit(&mut self, frame: Value) {
        let released = self.coalescer.push(frame);
        let released_any = !released.is_empty();
        for frame in released {
            if is_chunk(&frame) {
                self.push_chunk(frame);
            } else {
                self.append(RecordKind::Frame, frame).await;
            }
        }
        if self.coalescer.is_empty() {
            self.tick_at = None;
        } else if released_any || self.tick_at.is_none() {
            // A chunk newly held: released at the tick unless one releases it first.
            self.tick_at = Some(deadline_after(self.shared.cfg.coalesce_tick));
        }
    }

    /// Releases the held chunk, if there is one, into the log.
    fn release_held(&mut self) {
        self.tick_at = None;
        if let Some(chunk) = self.coalescer.take() {
            self.push_chunk(chunk);
        }
    }

    /// Logs a stream chunk and publishes it. Its record is made durable by the
    /// next flush: the chunk flush, or the next record of another kind.
    fn push_chunk(&mut self, chunk: Value) {
        let record = self.log_record(RecordKind::Chunk, chunk, None);
        self.publish(&record);
    }

    /// Logs a record other than a chunk, flushing it at once, and publishes
    /// it. The held chunk goes first. A record that can't be written is
    /// published all the same. While a halt is applied, the flush waits for
    /// the halt's own at its end ([`Self::halt`]).
    async fn append(&mut self, kind: RecordKind, payload: Value) {
        self.release_held();
        let record = self.log_record(kind, payload, None);
        if !self.defer_flush {
            let _ = self.flush().await;
        }
        self.publish(&record);
    }

    /// Flushes the writer. A failure marks the log degraded, and while it is,
    /// nothing is flushed: a new epoch is the way back ([`Self::recover`]).
    /// While the session is being forgotten nothing is written at all. After a
    /// write outside a turn, a log grown too long is cut back
    /// ([`Self::trim`]).
    async fn flush(&mut self) -> Result<(), StoreError> {
        if self.degraded || self.forgetting.is_some() {
            return Err(StoreError::Unavailable);
        }
        let wrote = self.writer.has_pending();
        match self.writer.flush().await {
            Ok(()) => {
                self.flush_at = None;
                if wrote {
                    self.trim().await;
                }
                Ok(())
            }
            Err(error) => {
                self.mark_degraded(&error);
                Err(error)
            }
        }
    }

    /// Schedules the chunk flush while the writer holds records, and the next
    /// recovery while the log is degraded.
    fn arm_flush(&mut self) {
        let due = self.degraded || self.writer.has_pending();
        if !due || self.forgetting.is_some() {
            self.flush_at = None;
        } else if self.flush_at.is_none() {
            let wait = if self.degraded {
                self.retry_in
            } else {
                self.shared.cfg.chunk_flush
            };
            self.flush_at = Some(deadline_after(wait));
        }
    }

    /// Sends a record's frame to every subscriber.
    fn publish(&mut self, record: &Record) {
        self.subs.publish(&self.session_id, record);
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
