//! What keeps a session's actor and its log going beyond its turns: a log
//! that can't be written and its recovery, the reconcile at start-up,
//! clearing and forgetting the log, keeping it small, shutdown, and eviction.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::{deadline_after, Actor, Halt, Msg, Outcome};
use crate::command::{CommandOutcome, RejectReason};
use crate::log::{Record, RecordKind, Remembered, StoreError};
use crate::state::SessionState;
use crate::supervisor;
use crate::wire;

/// The longest wait between two tries at recovering a log that can't be
/// written, unless the chunk flush is longer.
const RECOVERY_BACKOFF_MAX: Duration = Duration::from_secs(30);

impl Actor {
    // ---- a log that can't be written ----

    /// A write failed, so the records published since aren't all written.
    /// The session carries on live, keeping its positions; nothing is flushed
    /// until a new epoch recovers the log, tried first one chunk flush later
    /// and then at waits that double up to 30 s ([`Self::recover`]). Logged
    /// once per spell.
    pub(super) fn mark_degraded(&mut self, error: &StoreError) {
        if !self.degraded {
            tracing::error!(
                session_id = %self.session_id, %error,
                "the session's log can't be written; the session carries on live"
            );
            self.degraded = true;
        }
        self.flush_at = Some(deadline_after(self.retry_in));
    }

    /// Makes what is buffered durable: a flush, or, while the log is
    /// degraded, its recovery.
    pub(super) async fn write_back(&mut self) {
        if self.degraded {
            self.recover().await;
        } else {
            let _ = self.flush().await;
        }
    }

    /// Recovers a degraded log with a new epoch, which drops what the buffer
    /// holds: what those records did lives on in the meta row the new epoch
    /// writes. A turn in flight starts again in the new epoch
    /// ([`Self::anchor_turn`]). Returns whether the log can be written again.
    ///
    /// A try fails at once on a log file another connection holds, instead of
    /// waiting out the busy timeout, so the session never stalls on it. After
    /// a failed try the next comes twice as long after as the one before, up
    /// to 30 s; once the log recovers, the waits start again from one chunk
    /// flush.
    pub(super) async fn recover(&mut self) -> bool {
        if self.forgetting.is_some() {
            return false;
        }
        if self.writer.bump_epoch_unless_busy().await.is_err() {
            let cfg = &self.shared.cfg;
            self.retry_in = (self.retry_in.saturating_mul(2))
                .min(RECOVERY_BACKOFF_MAX)
                .max(cfg.chunk_flush);
            self.flush_at = Some(deadline_after(self.retry_in));
            return false;
        }
        self.epoch_started();
        tracing::info!(
            session_id = %self.session_id, epoch = self.writer.meta().epoch,
            "the session's log can be written again; it goes on in a new epoch"
        );
        if self.turn.is_some() {
            tracing::warn!(
                session_id = %self.session_id,
                "what the turn in flight logged before the new epoch is left out of its replay"
            );
        }
        if std::mem::take(&mut self.clear_pending) {
            self.delete_old_epochs().await;
        }
        self.anchor_turn().await;
        !self.degraded
    }

    /// Starts a new epoch: drops the buffer and, as the write succeeded,
    /// clears a degraded mark. Every subscriber is detached, to come back
    /// with a `Resync`: the new epoch's seqs go on from the last durable
    /// record, so what a subscriber saw after it can't be continued from.
    async fn new_epoch(&mut self) -> Result<(), StoreError> {
        self.writer.bump_epoch().await?;
        self.epoch_started();
        Ok(())
    }

    /// What a new epoch, once written, changes in the actor
    /// ([`Self::new_epoch`]).
    fn epoch_started(&mut self) {
        self.degraded = false;
        self.unkept_logged = false;
        self.flush_at = None;
        self.retry_in = self.shared.cfg.chunk_flush;
        self.subs.detach_all();
    }

    /// After a new epoch, a turn in flight starts again at a `runtime_state`
    /// record of the session's state, the new epoch's next record, so a fresh
    /// attach replays it from there. The prompts still waiting for an answer
    /// follow it, so a window that starts afresh can show and answer them.
    /// The held chunk stays held, so it comes after them.
    async fn anchor_turn(&mut self) {
        let next = self.writer.meta().next_seq;
        let Some(turn) = self.turn.as_mut() else {
            return;
        };
        turn.start_seq = next;
        self.writer.meta_mut().turn_start_seq = Some(next);
        // The state doesn't change, so this isn't a move of the transition
        // table and doesn't go through `set_state`.
        let payload = wire::state_payload(self.state(), None, None);
        let mut records = vec![self.log_record(RecordKind::State, payload, None)];
        let prompts: Vec<Value> = self.prompts.open_frames().cloned().collect();
        for frame in prompts {
            records.push(self.log_record(RecordKind::Prompt, frame, None));
        }
        let _ = self.flush().await;
        for record in &records {
            self.publish(record);
        }
    }

    /// Numbers a record and buffers it for the next flush. While the log is
    /// degraded the buffer holds at most `max_retained` records: past that, a
    /// record goes out live but isn't kept, which is logged once.
    pub(super) fn log_record(
        &mut self,
        kind: RecordKind,
        payload: Value,
        command: Option<(&str, i64)>,
    ) -> Record {
        let now = self.now();
        if self.degraded && self.writer.pending().len() as u64 >= self.shared.cfg.max_retained {
            if !self.unkept_logged {
                tracing::warn!(
                    session_id = %self.session_id,
                    "the session holds as many unwritten records as it keeps; later ones go out live only"
                );
                self.unkept_logged = true;
            }
            return self.writer.push_unbuffered(kind, payload, now);
        }
        match command {
            Some((command_id, expires_at_ms)) => {
                self.writer
                    .push_command(command_id, expires_at_ms, payload, now)
            }
            None => self.writer.push(kind, payload, now),
        }
    }

    // ---- keeping the log small ----

    /// Outside a turn, a log holding more than `max_retained` records is
    /// compacted down to the newest `retain_after_cut`. One that keeps the
    /// session's history is trimmed to that history's limits instead.
    pub(super) async fn trim(&mut self) {
        let meta = self.writer.meta();
        if self.turn.is_some() || meta.turn_start_seq.is_some() {
            return;
        }
        let cfg = &self.shared.cfg;
        let max = cfg
            .history
            .map_or(cfg.max_retained, |limits| limits.max_records);
        if meta.next_seq.saturating_sub(meta.floor_seq) <= max {
            return;
        }
        let store = &self.shared.store;
        let cut = match cfg.history {
            None => {
                let keep_from = meta.next_seq.saturating_sub(cfg.retain_after_cut);
                store.compact(&self.session_id, keep_from).await
            }
            Some(limits) => {
                store
                    .trim_history(&self.session_id, meta.next_seq, limits)
                    .await
            }
        };
        if let Err(error) = cut {
            tracing::warn!(
                session_id = %self.session_id, %error,
                "the session's log couldn't be cut back"
            );
        }
    }

    // ---- start-up, clearing ----

    /// Marks the session interrupted when its log shows a turn in flight,
    /// which can only be a turn of a process that has gone, or, with `also`,
    /// when the log has never seen it. Returns whether it did.
    ///
    /// It starts a new epoch, moves the decisions recorded during that turn
    /// into the remembered ones, clears the turn, and records `interrupted`
    /// with the reason `process_restarted`, setting it directly: it records
    /// what happened to the last process, so the transition table doesn't
    /// apply. When the new epoch can't be written, the log is degraded and
    /// its recovery writes all that later.
    pub(super) async fn reconcile(&mut self, also: bool) -> bool {
        let stored = self.writer.is_stored();
        let crashed = stored && self.state().has_live_turn();
        let marks = crashed || (also && !stored);
        if self.turn.is_some() || !marks {
            return false;
        }
        self.mark_interrupted().await;
        true
    }

    /// Before a turn starts: when the log shows a turn in flight that this
    /// actor doesn't run (a process that has gone left it, and no reconcile
    /// came first), reconciles it as [`Self::reconcile`] does, so the new
    /// turn starts from `interrupted`, in a new epoch. Returns whether it did.
    pub(super) async fn reconcile_unowned_turn(&mut self) -> bool {
        let state = self.state();
        let unowned = self.turn.is_none()
            && state.has_live_turn()
            && !state.can_transition_to(SessionState::Preparing);
        if !unowned {
            return false;
        }
        tracing::warn!(
            session_id = %self.session_id, state = state.as_str(),
            "the log shows a turn in flight that no process runs; it is marked interrupted first"
        );
        self.mark_interrupted().await;
        true
    }

    /// What [`Self::reconcile`] records for a session it marks.
    async fn mark_interrupted(&mut self) {
        let recorded = self.decisions_of_the_turn().await;
        let from = self.state();
        let meta = self.writer.meta_mut();
        meta.remembered = remember_again(std::mem::take(&mut meta.remembered), recorded);
        meta.turn_start_seq = None;
        meta.state = SessionState::Interrupted;
        if let Err(error) = self.new_epoch().await {
            self.mark_degraded(&error);
        }
        let payload =
            wire::state_payload(SessionState::Interrupted, None, Some("process_restarted"));
        self.append(RecordKind::State, payload).await;
        // Not a move of the transition table, so `set_state` doesn't report
        // it: the driver hears of it here.
        self.report_state(from, SessionState::Interrupted);
    }

    /// The decisions recorded since the turn in flight started, oldest first,
    /// each with whether it was given without asking. None when no turn is in
    /// flight or the log can't be read. (`&mut`, as the actor isn't `Sync`:
    /// a future holding `&self` couldn't move between threads.)
    async fn decisions_of_the_turn(&mut self) -> Vec<(Remembered, bool)> {
        let Some(from) = self.writer.meta().turn_start_seq else {
            return Vec::new();
        };
        let records = match self.shared.store.range(&self.session_id, from).await {
            Ok(records) => records,
            Err(error) => {
                tracing::warn!(
                    session_id = %self.session_id, %error,
                    "the interrupted turn's decisions couldn't be read; its prompts will be asked again"
                );
                return Vec::new();
            }
        };
        records
            .into_iter()
            .filter(|record| record.kind == RecordKind::Decision)
            .filter_map(|mut record| {
                let digest = record.payload["digest"].as_str()?.to_owned();
                let auto = record.payload["auto"] == true;
                let answer = record.payload.get_mut("answer").map(Value::take)?;
                Some((Remembered { digest, answer }, auto))
            })
            .collect()
    }

    /// Starts a new epoch and, before it returns, deletes every record of the
    /// old ones. A turn in flight goes on in the new epoch.
    ///
    /// When the new epoch can't be written, the log is marked degraded, so no
    /// position from before the clear is resumed from and a new subscription
    /// starts afresh; the recovery's new epoch then finishes the clear.
    pub(super) async fn reset_log(&mut self) {
        if let Err(error) = self.new_epoch().await {
            self.mark_degraded(&error);
            self.clear_pending = true;
            return;
        }
        self.delete_old_epochs().await;
        self.anchor_turn().await;
    }

    /// Deletes every record of the epochs before the current one.
    async fn delete_old_epochs(&mut self) {
        let keep_from = self.writer.meta().next_seq;
        if let Err(error) = self.shared.store.compact(&self.session_id, keep_from).await {
            tracing::error!(
                session_id = %self.session_id, %error,
                "the session's old records couldn't be deleted"
            );
        }
    }

    // ---- forgetting and shutdown ----

    /// Starts forgetting the session: nothing is written from now on, what
    /// waits goes without a trace (a send is dropped, an external turn's
    /// runner gets a turn that has already ended), and a turn in flight is
    /// stopped. Once it has ended, or was cut off after the grace, the log is
    /// deleted and the actor ends ([`Self::finish_forget`]).
    pub(super) fn forget(&mut self, reply: oneshot::Sender<()>) {
        self.forgetting = Some(reply);
        self.queue.clear();
        self.controls.clear();
        self.control = None;
        self.prompts.cancel_all();
        let _ = self.coalescer.take();
        self.tick_at = None;
        self.flush_at = None;
        self.evict_at = None;
        let deadline = deadline_after(self.shared.cfg.turn_grace);
        let Some(turn) = self.turn.as_mut() else {
            return;
        };
        turn.interrupted.store(true, Ordering::SeqCst);
        let stopping = matches!(&turn.halt, Some(halt) if halt.stop);
        let external = turn.external.clone();
        let halt = turn.halt.get_or_insert_with(|| Halt {
            stop: true,
            deadline,
            done: Vec::new(),
        });
        halt.stop = true;
        if !stopping {
            self.call_driver(true);
        }
        if let Some(interrupt) = external {
            self.call_interrupt(interrupt, Box::new(|| {}));
        }
    }

    /// While the session is being forgotten: a command is refused as not
    /// ready, the turn's handles change nothing, and what would write is
    /// dropped.
    pub(super) async fn handle_forgetting(&mut self, msg: Msg) {
        match msg {
            Msg::Command { reply, .. } => {
                let _ = reply.send(CommandOutcome::Rejected(RejectReason::NotReady));
            }
            Msg::Halt { reply, .. } | Msg::ResetLog { reply } | Msg::Shutdown { reply } => {
                let _ = reply.send(());
            }
            Msg::State { reply } => {
                let _ = reply.send(self.state());
            }
            Msg::Reconcile { reply, .. } => {
                let _ = reply.send(false);
            }
            Msg::Turn { msg, .. } => msg.refuse(),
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
            Msg::HaltCallDone { call } => self.halt_call_done(call),
            Msg::ControlDone { .. } => {
                self.outstanding = self.outstanding.saturating_sub(1);
            }
            // A frame for the session, a subscription (which then ends), an
            // external turn's wait (whose runner gets a turn that has already
            // ended), and a second forget (which then deletes the log itself).
            Msg::Publish(_)
            | Msg::Subscribe(_)
            | Msg::BeginExternal { .. }
            | Msg::Forget { .. } => {}
        }
    }

    /// The forgotten session's turn has ended: deletes its log and says so.
    /// What the writer still holds is never written, since the actor ends
    /// right after, and every subscription ends with it.
    pub(super) async fn finish_forget(&mut self) {
        if let Err(error) = self.shared.store.delete_session(&self.session_id).await {
            tracing::error!(
                session_id = %self.session_id, %error,
                "the forgotten session's log couldn't be deleted"
            );
        }
        if let Some(reply) = self.forgetting.take() {
            let _ = reply.send(());
        }
    }

    /// Writes what the actor holds and ends it. A turn in flight is cut off
    /// where it is, without a state change: the log still shows it in flight,
    /// for the next process to reconcile. What waits for a turn is cancelled
    /// as a Stop cancels it, so a send whose record is durable (and so would
    /// be a duplicate if sent again) is recorded as never having run.
    pub(super) async fn shutdown(&mut self) {
        if let Some(abort) = self.turn.as_ref().and_then(|turn| turn.abort.as_ref()) {
            abort.abort();
        }
        self.prompts.cancel_all();
        self.cancel_queued().await;
        self.release_held();
        self.write_back().await;
        self.exit = true;
    }

    // ---- eviction ----

    /// Whether the actor has anything to do or to keep: a turn, something
    /// waiting for one, a prompt, a subscriber, a call that hasn't returned,
    /// a record not yet written, or a degraded log.
    fn busy(&mut self) -> bool {
        self.turn.is_some()
            || !self.queue.is_empty()
            || self.prompts.pending() > 0
            || self.subs.any_live()
            || self.outstanding > 0
            || !self.halt_calls.is_empty()
            || self.control.is_some()
            || !self.controls.is_empty()
            || self.writer.has_pending()
            || !self.coalescer.is_empty()
            || self.degraded
            || self.forgetting.is_some()
    }

    /// Schedules the eviction once the actor has nothing to do: `idle_evict`
    /// after the last message, or after it last became idle.
    pub(super) fn arm_evict(&mut self, after_a_message: bool) {
        if self.busy() {
            self.evict_at = None;
        } else if after_a_message || self.evict_at.is_none() {
            self.evict_at = Some(deadline_after(self.shared.cfg.idle_evict));
        }
    }

    /// Ends an actor that still has nothing to do, once everything it held
    /// is written. The next message for the session starts it again from the
    /// log.
    pub(super) async fn evict(&mut self, rx: &mpsc::Receiver<Msg>) {
        self.evict_at = None;
        if self.busy() || self.flush().await.is_err() {
            return;
        }
        self.exit = self.leave(rx);
    }

    /// Takes the actor out of the supervisor's registry, unless a message is
    /// on its way to it. Under the registry's lock, which the supervisor holds
    /// while it puts a message in the mailbox, an empty mailbox with no slot
    /// reserved means none is.
    fn leave(&self, rx: &mpsc::Receiver<Msg>) -> bool {
        let Some(registry) = self.registry.upgrade() else {
            return true; // the supervisor has gone
        };
        let mut registry = supervisor::lock(&registry);
        if rx.capacity() < rx.max_capacity() {
            return false;
        }
        if let Some(mailbox) = self.me.upgrade() {
            registry.remove(&self.session_id, &mailbox);
        }
        true
    }
}

/// The decisions to remember for the turn after an interrupted one: those
/// remembered before that it didn't use, then those it recorded. A remembered
/// decision it used is recorded as one given without asking, so it isn't kept
/// twice.
fn remember_again(
    mut before: Vec<Remembered>,
    recorded: Vec<(Remembered, bool)>,
) -> Vec<Remembered> {
    for (decision, auto) in &recorded {
        if *auto {
            if let Some(i) = before.iter().position(|kept| kept == decision) {
                before.remove(i);
            }
        }
    }
    before.extend(recorded.into_iter().map(|(decision, _)| decision));
    before
}
