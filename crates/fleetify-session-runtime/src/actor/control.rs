//! What happens when a turn ends and what runs next: the end of the turn,
//! the queue of control calls, the next queued send, the upkeep after a turn,
//! and every state change.

use serde_json::{json, Value};

use super::{Actor, Msg, Outcome, Queued, DEDUP_RETENTION_MS};
use crate::driver::TurnEnd;
use crate::log::RecordKind;
use crate::state::{FailStage, SessionState};
use crate::wire;

impl Actor {
    /// Ends the turn in flight: its handles go dead, its prompts are
    /// cancelled, the remembered decisions it had are let go, the session
    /// takes the state the turn ended in, the log is compacted to the turn's
    /// start, and the next queued send starts, unless the driver has the
    /// session stop after this turn ([`TurnDriver::stops_after_turn`]). While
    /// the session is being forgotten, nothing of that is recorded.
    ///
    /// [`TurnDriver::stops_after_turn`]: crate::driver::TurnDriver::stops_after_turn
    pub(super) async fn end_turn(&mut self, outcome: Outcome) {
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
        let stopped = turn.halt.as_ref().is_some_and(|halt| halt.stop);
        if let Some(halt) = turn.halt.take() {
            halt.done.into_iter().for_each(|done| done());
        }
        let stops = !stopped
            && turn.external.is_none()
            && self
                .shared
                .driver()
                .is_some_and(|driver| driver.stops_after_turn(&self.session_id));
        if stops {
            // Before the next turn starts: its end would compact this turn's
            // records away. With no turn in flight there is nobody to tell.
            self.halt(true, Box::new(|| {})).await;
        }
        self.start_next().await;
    }

    /// Whether a turn may start now: none is in flight, no call that ends a
    /// turn is holding turns back, and no control is being applied or
    /// waiting.
    pub(super) fn may_start_turn(&self) -> bool {
        self.turn.is_none()
            && self.halt_calls.is_empty()
            && self.control.is_none()
            && self.controls.is_empty()
    }

    /// Hands the next waiting control to the driver, in a task of its own,
    /// unless one is being applied. Its result comes back as a message.
    pub(super) fn next_control(&mut self) {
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
    pub(super) async fn control_done(&mut self, call: u64, result: Result<Option<Value>, String>) {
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
    pub(super) fn release_control(&mut self) {
        self.control = None;
        self.next_control();
    }

    /// Starts the turn of what waits first in the queue, when nothing holds
    /// it back. An external turn whose runner stopped waiting is skipped.
    pub(super) async fn start_next(&mut self) {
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
    /// ended, or, when the log keeps the session's history, trims that to its
    /// limits, and purges the dedup rows of commands that can no longer come.
    pub(super) async fn upkeep(&mut self, turn_start_seq: u64) {
        let store = &self.shared.store;
        let compacted = match self.shared.cfg.history {
            None => store.compact(&self.session_id, turn_start_seq).await,
            Some(limits) => {
                store
                    .trim_history(&self.session_id, turn_start_seq, limits)
                    .await
            }
        };
        if let Err(error) = compacted {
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
    pub(super) async fn set_state(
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
    ///
    /// [`TurnDriver::state_changed`]: crate::driver::TurnDriver::state_changed
    pub(super) fn report_state(&self, from: SessionState, to: SessionState) {
        if let Some(driver) = self.shared.driver() {
            driver.state_changed(&self.session_id, from, to);
        }
    }

    /// Cancels the open prompts, each asker hearing `None`, and closes each
    /// one's card: a `prompt_resolved` frame with `cancelled`, oldest first,
    /// for the windows that follow the session and for one that resumes.
    pub(super) async fn cancel_prompts(&mut self) {
        for id in self.prompts.cancel_all() {
            let frame = json!({"type": "prompt_resolved", "id": id, "cancelled": true});
            self.append(RecordKind::Frame, frame).await;
        }
    }
}
