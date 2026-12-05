//! Starting a turn, the actor's own or an external one, and what a turn
//! sends back while it runs: its frames and its prompts.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::oneshot;

use super::{Actor, Ending, Msg, Outcome, Turn};
use crate::driver::{Port, TurnContext, TurnEnd, TurnInput, TurnMsg};
use crate::log::RecordKind;
use crate::prompt::{Opened, PromptSpec, Resolver};
use crate::state::{FailStage, SessionState};
use crate::supervisor::{ExternalTurn, InterruptFn};
use crate::wire;

impl Actor {
    /// Starts the turn of the send `command_id`, whose command record is at
    /// `command_seq`.
    pub(super) async fn start_turn(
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
    pub(super) async fn start_external(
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

    pub(super) async fn on_turn_msg(&mut self, turn: u64, msg: TurnMsg) {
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

    pub(super) async fn ask(&mut self, spec: PromptSpec, resolve: Resolver) {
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
}
