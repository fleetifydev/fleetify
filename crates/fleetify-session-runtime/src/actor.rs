//! One session's actor: the task that owns the session's turn, its queue of
//! sends, its prompts, its log writer and its subscribers.
//!
//! Everything that touches a session is a message to its actor, handled one
//! at a time, so nothing else needs a lock. The actor never waits on a turn, a
//! subscriber or the driver: a turn and every call to the driver run in a
//! task of their own and report back as a message, and a subscriber whose
//! buffer is full is detached, to come back by itself ([`crate::subscribers`]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::clock::Clock;
use crate::coalesce::{is_chunk, Coalescer};
use crate::command::{admit, Admission, Command, CommandOutcome, ControlOp, Op, RejectReason};
use crate::driver::{Port, TurnContext, TurnDriver, TurnEnd, TurnInput, TurnMsg};
use crate::log::{LogPos, LogStore, LogWriter, Record, RecordKind, StoreError};
use crate::prompt::{Opened, PromptSpec, Prompts, Resolver};
use crate::state::{FailStage, SessionState};
use crate::subscribers::{Live, Request, Subscribers};
use crate::supervisor::{RuntimeConfig, TurnView};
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
    pub(crate) driver: OnceLock<Arc<dyn TurnDriver>>,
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
    /// The driver's interrupt or stop numbered `call` has returned.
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

/// Starts the actor of `session_id` and returns its mailbox. The actor loads
/// the session's log first; when it can't, it ends, and the messages it was
/// sent are dropped.
pub(crate) fn spawn(shared: Arc<Shared>, session_id: String) -> mpsc::Sender<Msg> {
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
        let actor = Actor {
            shared,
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
            subs: Subscribers::default(),
            tick_at: None,
            flush_at: None,
            write_failing: false,
        };
        actor.run(rx).await;
    });
    tx
}

/// Called once an Interrupt or a Stop has been carried out.
type Done = Box<dyn FnOnce() + Send>;

/// A send waiting for its turn: behind the turn in flight, or behind a call to
/// the driver that holds turns back.
struct Queued {
    command_id: String,
    text: String,
    /// Its command record's seq.
    seq: u64,
    /// Whether it was accepted as queued: its turn then starts at its own
    /// first record, not at its command record ([`Actor::start_turn`]).
    queued: bool,
}

/// The turn in flight.
struct Turn {
    /// Its handles carry this number; a message with any other is dropped.
    number: u64,
    command_id: Option<String>,
    start_seq: u64,
    abort: AbortHandle,
    interrupted: Arc<AtomicBool>,
    meta: Value,
    /// Set once Interrupt or Stop has reached the turn.
    halt: Option<Halt>,
}

/// An Interrupt or a Stop waiting for its turn to end.
struct Halt {
    stop: bool,
    /// When the turn's task is aborted if it hasn't returned.
    deadline: Instant,
    done: Vec<Done>,
}

/// A call to the driver's interrupt or stop that hasn't returned. It holds
/// back the next turn until it returns, or until the grace since it was made
/// is over, so it can't reach a turn that starts after it.
struct HaltCall {
    call: u64,
    deadline: Instant,
}

/// What woke the actor.
enum Event {
    Msg(Msg),
    Tick,
    Flush,
    Grace,
    HaltCallsDue,
}

struct Actor {
    shared: Arc<Shared>,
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
    /// The driver's interrupts and stops still under way.
    halt_calls: Vec<HaltCall>,
    /// The number of the driver's control being applied. While one is, no
    /// turn starts and later controls wait, so commands apply in order.
    control: Option<u64>,
    /// Controls waiting for the one being applied.
    controls: VecDeque<ControlOp>,
    /// The last number handed out to a call to the driver.
    calls: u64,
    subs: Subscribers,
    /// When the held stream chunk is released.
    tick_at: Option<Instant>,
    /// When buffered records are flushed.
    flush_at: Option<Instant>,
    /// Whether the last flush failed, so a run of failures is logged once.
    write_failing: bool,
}

/// Sleeps until `at`, or forever when it is `None`.
async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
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
            };
            match event {
                Event::Msg(msg) => self.handle(msg).await,
                Event::Tick => self.release_held(),
                Event::Flush => {
                    let _ = self.flush().await;
                }
                Event::Grace => self.cut_off().await,
                Event::HaltCallsDue => {
                    let now = Instant::now();
                    self.halt_calls.retain(|call| call.deadline > now);
                    self.start_next().await;
                }
            }
            self.arm_flush();
        }
        self.close().await;
    }

    async fn handle(&mut self, msg: Msg) {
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
            Msg::Turn { turn, msg } => self.on_turn_msg(turn, msg).await,
            Msg::TurnDone { turn, outcome } => {
                if self.is_current(turn) {
                    self.end_turn(outcome).await;
                }
            }
            Msg::HaltCallDone { call } => {
                self.halt_calls.retain(|c| c.call != call);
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
        let admission = admit(
            &self.shared.store,
            &self.session_id,
            self.writer.meta(),
            &cmd,
            self.now(),
        )
        .await;
        let refuse = |reply: oneshot::Sender<CommandOutcome>, reason| {
            let _ = reply.send(CommandOutcome::Rejected(reason));
        };
        match admission {
            Ok(Admission::Fresh) => {}
            Ok(Admission::Duplicate(pos)) => {
                let _ = reply.send(CommandOutcome::Duplicate { pos });
                return;
            }
            Ok(Admission::Rejected(reason)) => return refuse(reply, reason),
            Err(error) => {
                tracing::warn!(
                    session_id = %self.session_id, command_id = %cmd.id, kind, %error,
                    "a command couldn't be checked against the log"
                );
                return refuse(reply, RejectReason::NotReady);
            }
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
                if self.shared.driver.get().is_none() {
                    return not_ready(reply);
                }
                let queued = !self.may_start_turn() || !self.queue.is_empty();
                let payload = wire::command_payload(&id, kind, queued, Some(&text));
                let Some(pos) = self.record_command(&id, expires_at_ms, payload, None).await else {
                    return not_ready(reply);
                };
                let _ = reply.send(CommandOutcome::Accepted { pos, queued });
                self.queue.push_back(Queued {
                    command_id: id,
                    text,
                    seq: pos.seq,
                    queued,
                });
                self.start_next().await;
            }
            Op::Interrupt | Op::Stop => {
                let payload = wire::command_payload(&id, kind, false, None);
                let pos = self.record_halt(&id, expires_at_ms, payload).await;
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
                if self.shared.driver.get().is_none() {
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
    async fn record_command(
        &mut self,
        command_id: &str,
        expires_at_ms: i64,
        payload: Value,
        extra: Option<(RecordKind, Value)>,
    ) -> Option<LogPos> {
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
        if self.flush().await.is_err() {
            self.writer.discard_pending();
            return None;
        }
        for record in &records {
            self.publish(record);
        }
        Some(records[0].pos)
    }

    /// Records an Interrupt or a Stop, which apply whether or not the log can
    /// be written: a person must always be able to end a turn. A record the
    /// flush can't write stays in the buffer, with any left before it, for
    /// the next flush; nothing of it is dropped.
    async fn record_halt(
        &mut self,
        command_id: &str,
        expires_at_ms: i64,
        payload: Value,
    ) -> LogPos {
        self.release_held();
        let now = self.now();
        let record = self
            .writer
            .push_command(command_id, expires_at_ms, payload, now);
        let _ = self.flush().await;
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
        let (Some(driver), Some(tx)) = (self.shared.driver.get().cloned(), self.me.upgrade())
        else {
            // No driver, which a send checks for, or nothing left to reach
            // this actor: the runtime is going away.
            tracing::warn!(session_id = %self.session_id, %command_id, "a turn couldn't start");
            return;
        };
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
        // of the turn before it, isn't replayed as part of its turn. A held
        // chunk goes to the log first, so `preparing` takes the seq read here.
        self.release_held();
        let start_seq = if queued {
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
            abort,
            interrupted,
            meta: Value::Null,
            halt: None,
        });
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

    /// Interrupt (`stop: false`) or Stop. A Stop first cancels the sends
    /// waiting in the queue, also when it follows an Interrupt, and lets go of
    /// the control being applied.
    ///
    /// With a turn in flight it sets the turn's interrupted flag, cancels its
    /// prompts, asks the driver to end it, and calls `done` once the turn has
    /// ended or been cut off after the grace. With none, an Interrupt does
    /// nothing, and a Stop asks the driver to stop and moves the session to
    /// `stopped`; `done` is called at once.
    async fn halt(&mut self, stop: bool, done: Done) {
        if stop {
            self.cancel_queued().await;
            self.release_control();
        }
        let deadline = Instant::now() + self.shared.cfg.turn_grace;
        let Some(turn) = self.turn.as_mut() else {
            if stop {
                self.call_driver(true);
                if self.state() != SessionState::Stopped {
                    self.set_state(SessionState::Stopped, None, None).await;
                }
            }
            return done();
        };
        turn.interrupted.store(true, Ordering::SeqCst);
        let call = match &mut turn.halt {
            None => {
                turn.halt = Some(Halt {
                    stop,
                    deadline,
                    done: vec![done],
                });
                true
            }
            Some(halt) => {
                halt.done.push(done);
                let escalate = stop && !halt.stop; // a Stop after an Interrupt
                halt.stop |= stop;
                escalate
            }
        };
        self.prompts.cancel_all();
        if call {
            self.call_driver(stop);
        }
    }

    /// Cancels every send waiting in the queue, as a Stop does when it is
    /// applied: each gets a `send_cancelled` frame. A send accepted after the
    /// Stop waits, and runs once the turn has ended.
    async fn cancel_queued(&mut self) {
        let cancelled: Vec<Queued> = self.queue.drain(..).collect();
        for send in cancelled {
            let frame = json!({"type": "send_cancelled", "command_id": send.command_id});
            self.append(RecordKind::Frame, frame).await;
        }
    }

    /// Asks the driver to interrupt or stop the session, in a task of its own:
    /// the actor never waits on it. The call is outstanding until it returns,
    /// or until the grace since it was made is over, and no turn starts while
    /// it is, so it can't reach a turn that starts after it.
    fn call_driver(&mut self, stop: bool) {
        let Some(driver) = self.shared.driver.get().cloned() else {
            return;
        };
        self.calls += 1;
        let call = self.calls;
        self.halt_calls.push(HaltCall {
            call,
            deadline: Instant::now() + self.shared.cfg.turn_grace,
        });
        let session_id = self.session_id.clone();
        let me = self.me.clone();
        tokio::spawn(async move {
            if stop {
                driver.stop(&session_id).await;
            } else {
                driver.interrupt(&session_id).await;
            }
            if let Some(tx) = me.upgrade() {
                let _ = tx.send(Msg::HaltCallDone { call }).await;
            }
        });
    }

    /// The grace after Interrupt or Stop is over: aborts the turn's task and
    /// ends the turn.
    async fn cut_off(&mut self) {
        if let Some(turn) = &self.turn {
            tracing::warn!(
                session_id = %self.session_id,
                "the turn didn't return within the grace, so its task was aborted"
            );
            turn.abort.abort();
        }
        self.end_turn(Outcome::Aborted).await;
    }

    /// Ends the turn in flight: its handles go dead, its prompts are
    /// cancelled, the session takes the state the turn ended in, the log is
    /// compacted to the turn's start, and the next queued send starts.
    async fn end_turn(&mut self, outcome: Outcome) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.prompts.cancel_all();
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
        self.writer.meta_mut().turn_start_seq = None;
        self.set_state(state, stage, reason.as_deref()).await;
        self.upkeep(turn.start_seq).await;
        if let Some(halt) = turn.halt {
            halt.done.into_iter().for_each(|done| done());
        }
        self.start_next().await;
    }

    /// Whether a turn may start now: none is in flight, no call to the
    /// driver's interrupt or stop is still under way, and no control is being
    /// applied or waiting.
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
        let Some(driver) = self.shared.driver.get().cloned() else {
            return;
        };
        let Some(op) = self.controls.pop_front() else {
            return;
        };
        self.calls += 1;
        let call = self.calls;
        self.control = Some(call);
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
    /// it go on.
    async fn control_done(&mut self, call: u64, result: Result<Option<Value>, String>) {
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

    /// Starts the next queued send's turn, when nothing holds it back.
    async fn start_next(&mut self) {
        if !self.may_start_turn() {
            return;
        }
        if let Some(next) = self.queue.pop_front() {
            self.start_turn(next.command_id, next.text, next.seq, next.queued)
                .await;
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
    /// table allows.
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
            self.tick_at = Some(Instant::now() + self.shared.cfg.coalesce_tick);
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
        let record = self.writer.push(RecordKind::Chunk, chunk, self.now());
        self.publish(&record);
    }

    /// Logs a record other than a chunk, flushing it at once, and publishes
    /// it. The held chunk goes first. A failed flush keeps the record for the
    /// next one, and the record is published all the same.
    async fn append(&mut self, kind: RecordKind, payload: Value) {
        self.release_held();
        let record = self.writer.push(kind, payload, self.now());
        let _ = self.flush().await;
        self.publish(&record);
    }

    /// Flushes the writer. After a failure the next try comes one chunk flush
    /// later, never sooner.
    async fn flush(&mut self) -> Result<(), StoreError> {
        let flushed = self.writer.flush().await;
        match &flushed {
            Ok(()) => {
                self.flush_at = None;
                self.write_failing = false;
            }
            Err(error) => {
                self.flush_at = Some(Instant::now() + self.shared.cfg.chunk_flush);
                if !self.write_failing {
                    tracing::error!(
                        session_id = %self.session_id, %error,
                        "the session's log can't be written; the session carries on live"
                    );
                }
                self.write_failing = true;
            }
        }
        flushed
    }

    /// Schedules the chunk flush while the writer holds records.
    fn arm_flush(&mut self) {
        if !self.writer.has_pending() {
            self.flush_at = None;
        } else if self.flush_at.is_none() {
            self.flush_at = Some(Instant::now() + self.shared.cfg.chunk_flush);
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
    async fn attach(&mut self, request: Request) {
        self.release_held();
        let _ = self.flush().await;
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
        let opening = live.opening(request.start).await;
        self.subs.attach(request, opening);
    }

    /// Nothing can reach the actor any more. No turn is in flight, since a
    /// turn's handles reach it; what is left is flushed.
    async fn close(&mut self) {
        self.prompts.cancel_all();
        self.release_held();
        let _ = self.flush().await;
    }
}
