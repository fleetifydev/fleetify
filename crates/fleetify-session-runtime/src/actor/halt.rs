//! Interrupting and stopping: halting the turn in flight, cancelling the
//! queued sends, the calls to the driver and to an external turn's interrupt,
//! and cutting a turn off once its grace is over.

use std::future::Future;
use std::sync::atomic::Ordering;

use serde_json::json;

use super::{deadline_after, Actor, Done, Halt, HaltCall, Msg, Outcome, Queued};
use crate::log::RecordKind;
use crate::state::SessionState;
use crate::supervisor::{ExternalTurn, InterruptFn};

impl Actor {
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
    pub(super) async fn halt(&mut self, stop: bool, done: Done) {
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
    pub(super) async fn apply_halt(&mut self, stop: bool, done: Done) -> Option<Done> {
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
    pub(super) async fn cancel_queued(&mut self) {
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
    pub(super) fn call_driver(&mut self, stop: bool) {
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
    pub(super) fn call_interrupt(&mut self, interrupt: InterruptFn, done: Done) {
        self.halt_call(vec![done], async move { interrupt().await });
    }

    /// Makes a call that ends a turn, in a task of its own: the actor never
    /// waits on it. The call holds back the next turn until it returns, or
    /// until the grace since it was made is over, so it can't reach a turn
    /// that starts after it; `done` is called at the first of those. It keeps
    /// the actor from being evicted until it returns.
    pub(super) fn halt_call(
        &mut self,
        done: Vec<Done>,
        call: impl Future<Output = ()> + Send + 'static,
    ) {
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
    pub(super) fn halt_call_done(&mut self, call: u64) {
        self.outstanding = self.outstanding.saturating_sub(1);
        if let Some(i) = self.halt_calls.iter().position(|c| c.call == call) {
            let call = self.halt_calls.remove(i);
            call.done.into_iter().for_each(|done| done());
        }
    }

    /// The grace after Interrupt or Stop is over: aborts the turn's task, or
    /// stops waiting for an external turn to finish, and ends the turn.
    pub(super) async fn cut_off(&mut self) {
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
}
