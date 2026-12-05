//! Records and subscribers: frames through the coalescer, appending to the
//! log writer and flushing it, and publishing each record to the subscribers.

use serde_json::Value;

use super::{deadline_after, Actor};
use crate::coalesce::is_chunk;
use crate::log::{Record, RecordKind, StoreError};

impl Actor {
    /// A frame from a turn or from outside one. Stream chunks go through the
    /// coalescer; every frame it releases is logged and published, in order.
    pub(super) async fn emit(&mut self, frame: Value) {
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
    pub(super) fn release_held(&mut self) {
        self.tick_at = None;
        if let Some(chunk) = self.coalescer.take() {
            self.push_chunk(chunk);
        }
    }

    /// Logs a stream chunk and publishes it. Its record is made durable by the
    /// next flush: the chunk flush, or the next record of another kind.
    pub(super) fn push_chunk(&mut self, chunk: Value) {
        let record = self.log_record(RecordKind::Chunk, chunk, None);
        self.publish(&record);
    }

    /// Logs a record other than a chunk, flushing it at once, and publishes
    /// it. The held chunk goes first. A record that can't be written is
    /// published all the same. While a halt is applied, the flush waits for
    /// the halt's own at its end ([`Self::halt`]).
    pub(super) async fn append(&mut self, kind: RecordKind, payload: Value) {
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
    pub(super) async fn flush(&mut self) -> Result<(), StoreError> {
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
    pub(super) fn arm_flush(&mut self) {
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
    pub(super) fn publish(&mut self, record: &Record) {
        self.subs.publish(&self.session_id, record);
    }
}
