//! Commands: what the actor does with each command it is sent, how it
//! records one, and the record of an Interrupt or a Stop.

use serde_json::Value;
use tokio::sync::oneshot;

use super::{Actor, Done, Queued};
use crate::command::{
    admit, admit_unrecorded, Admission, Command, CommandOutcome, Op, RejectReason,
};
use crate::log::{LogPos, RecordKind};
use crate::state::SessionState;
use crate::wire;

impl Actor {
    pub(super) async fn command(&mut self, cmd: Command, reply: oneshot::Sender<CommandOutcome>) {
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
    pub(super) async fn record_command(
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
    pub(super) fn record_halt(
        &mut self,
        command_id: &str,
        expires_at_ms: i64,
        payload: Value,
    ) -> LogPos {
        self.release_held();
        let command = Some((command_id, expires_at_ms));
        let record = self.log_record(RecordKind::Command, payload, command);
        self.publish(&record);
        record.pos
    }
}
