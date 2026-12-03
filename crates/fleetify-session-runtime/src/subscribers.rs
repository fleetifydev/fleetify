//! A session's subscribers: the frames its actor fans out to them, and what a
//! subscriber gets when it attaches or comes back after falling behind.
//!
//! A subscriber's buffer holds only live frames. What it gets as it attaches,
//! its `Init` or `Resync` and the records it replays, goes back with the
//! attach's reply, outside that buffer, so a long replay can't fill it. A
//! subscriber whose buffer is full is detached, never skipped: its
//! [`Subscription`](crate::Subscription) delivers what was buffered, then
//! attaches again from the last position it delivered.
//!
//! Replay reads the durable log and then the records the log writer still
//! holds, so a write that failed never opens a gap for a subscriber.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};

use crate::log::{LogPos, LogStore, LogWriter, Record, Tail};
use crate::supervisor::{Attach, SubEvent, TurnView};
use crate::wire;

/// An event for a subscriber, with the position the subscriber stands at once
/// it has the event.
pub(crate) type Item = (LogPos, SubEvent);

/// Where an attach starts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Start {
    /// A new subscription, from the position it asked to resume from, if any.
    Subscribe(Option<LogPos>),
    /// A subscription coming back after it was detached, from the last
    /// position it delivered.
    Return(LogPos),
}

/// A subscriber asking to attach.
pub(crate) struct Request {
    pub(crate) start: Start,
    /// Its buffer of live frames.
    pub(crate) tx: mpsc::Sender<Item>,
    /// Set when it is detached because its buffer is full.
    pub(crate) detached: Arc<AtomicBool>,
    /// Gets what comes before the live frames: its `Init` or `Resync`, when
    /// it gets one, and the records it replays.
    pub(crate) reply: oneshot::Sender<Vec<Item>>,
}

/// An attached subscriber.
struct Subscriber {
    tx: mpsc::Sender<Item>,
    detached: Arc<AtomicBool>,
}

/// The subscribers attached to a session's live frames.
#[derive(Default)]
pub(crate) struct Subscribers {
    list: Vec<Subscriber>,
}

impl Subscribers {
    /// Sends a record's frame to every subscriber. One whose buffer is full is
    /// detached and told so, and one that has gone is dropped: neither is ever
    /// sent a frame with one before it missing.
    pub(crate) fn publish(&mut self, session_id: &str, record: &Record) {
        let Some(frame) = wire::record_frame(session_id, record) else {
            return;
        };
        self.list.retain(|sub| {
            match sub
                .tx
                .try_send((record.pos, SubEvent::Frame(frame.clone())))
            {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    // Set before the sender goes, so the subscription sees it
                    // once its buffer has run out.
                    sub.detached.store(true, Ordering::SeqCst);
                    false
                }
                Err(TrySendError::Closed(_)) => false,
            }
        });
    }

    /// Answers `request` with `opening` and, when its subscription still
    /// waits for it, attaches it to every frame published from now on.
    pub(crate) fn attach(&mut self, request: Request, opening: Vec<Item>) {
        let Request {
            tx,
            detached,
            reply,
            ..
        } = request;
        if reply.send(opening).is_ok() {
            self.list.push(Subscriber { tx, detached });
        }
    }

    /// Whether a subscriber is still attached. One whose subscription has
    /// gone is dropped first.
    pub(crate) fn any_live(&mut self) -> bool {
        self.list.retain(|sub| !sub.tx.is_closed());
        !self.list.is_empty()
    }

    /// Detaches every subscriber, as a full one is: each delivers what it has
    /// buffered, then attaches again from the last position it delivered. For
    /// a new epoch, whose seqs go on from the last durable record: what a
    /// subscriber saw of the old one can't be continued from, so each comes
    /// back with a `Resync`.
    pub(crate) fn detach_all(&mut self) {
        for sub in self.list.drain(..) {
            sub.detached.store(true, Ordering::SeqCst);
        }
    }
}

/// A session as an attach sees it. The actor builds one after flushing, so
/// the log and the writer's buffer hold every record published so far, unless
/// the log is degraded and the buffer is capped (a gap, which the replay
/// checks for).
pub(crate) struct Live<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) store: &'a LogStore,
    pub(crate) writer: &'a LogWriter,
    /// The turn in flight, with the seq of its first record.
    pub(crate) turn: Option<(u64, TurnView)>,
}

impl Live<'_> {
    /// What a subscriber starting at `start` gets before the live frames.
    ///
    /// From a position the log can go on from, the records after it, after an
    /// `Init { resumed: true }` for a new subscription and with nothing before
    /// them for one coming back. From anywhere else, a fresh attach: an `Init`
    /// for a new subscription, a `Resync` for one coming back, each with
    /// `resumed: false` and followed by the turn in flight from its first
    /// record.
    pub(crate) async fn opening(&self, start: Start) -> Vec<Item> {
        let (asked, returning) = match start {
            Start::Subscribe(pos) => (pos, false),
            Start::Return(pos) => (Some(pos), true),
        };
        if let Some(after) = asked {
            if let Some(records) = self.after(after).await {
                let init =
                    (!returning).then(|| (after, SubEvent::Init(self.attach_at(after, true))));
                return init.into_iter().chain(self.frames(&records)).collect();
            }
        }
        let (pos, records) = self.fresh().await;
        let attach = self.attach_at(pos, false);
        let event = if returning {
            SubEvent::Resync(attach)
        } else {
            SubEvent::Init(attach)
        };
        std::iter::once((pos, event))
            .chain(self.frames(&records))
            .collect()
    }

    /// The `Init` or `Resync` of an attach at `pos`.
    fn attach_at(&self, pos: LogPos, resumed: bool) -> Attach {
        Attach {
            pos,
            state: self.writer.meta().state,
            resumed,
            turn: self.turn.as_ref().map(|(_, view)| view.clone()),
        }
    }

    /// The frames of `records`, each at its record's position.
    fn frames<'r>(&'r self, records: &'r [Record]) -> impl Iterator<Item = Item> + 'r {
        records.iter().filter_map(|record| {
            let frame = wire::record_frame(self.session_id, record)?;
            Some((record.pos, SubEvent::Frame(frame)))
        })
    }

    /// The records after `after`, or `None` when the log can't go on from it:
    /// another epoch, a position the log never reached, or one compaction has
    /// deleted records after.
    async fn after(&self, after: LogPos) -> Option<Vec<Record>> {
        let meta = self.writer.meta();
        if after.epoch != meta.epoch || after.seq >= meta.next_seq {
            return None;
        }
        let from = after.seq + 1;
        let mut records = if from < self.unwritten_from() {
            match self.store.tail(self.session_id, after).await {
                Ok(Tail::Records(records)) => records,
                Ok(Tail::Gone) => return None,
                Err(error) => {
                    tracing::warn!(
                        session_id = %self.session_id, %error,
                        "the session's log couldn't be read; the subscriber starts afresh"
                    );
                    return None;
                }
            }
        } else {
            Vec::new()
        };
        records.extend(self.unwritten(from));
        self.unbroken(from, &records).then_some(records)
    }

    /// Where a fresh attach starts and the records it replays: with a turn in
    /// flight, just before the turn's first record and every record since;
    /// with none, the newest position and nothing. When the turn's records
    /// can't be read, it starts at the newest position with nothing.
    async fn fresh(&self) -> (LogPos, Vec<Record>) {
        let meta = self.writer.meta();
        let newest = LogPos {
            epoch: meta.epoch,
            seq: meta.next_seq.saturating_sub(1),
        };
        let Some((from, _)) = self.turn else {
            return (newest, Vec::new());
        };
        let written = if from < self.unwritten_from() {
            self.store.range(self.session_id, from).await
        } else {
            Ok(Vec::new())
        };
        match written {
            Ok(mut records) => {
                records.extend(self.unwritten(from));
                if self.unbroken(from, &records) {
                    let pos = LogPos {
                        epoch: meta.epoch,
                        seq: from.saturating_sub(1),
                    };
                    return (pos, records);
                }
            }
            Err(error) => tracing::warn!(
                session_id = %self.session_id, %error,
                "the turn's records couldn't be read; the subscriber starts without them"
            ),
        }
        (newest, Vec::new())
    }

    /// The seq of the first record the log hasn't written.
    fn unwritten_from(&self) -> u64 {
        let mut pending = self.writer.pending();
        pending
            .next()
            .map_or(self.writer.meta().next_seq, |record| record.pos.seq)
    }

    /// The records the writer holds from the seq `from` on.
    fn unwritten(&self, from: u64) -> impl Iterator<Item = Record> + '_ {
        self.writer
            .pending()
            .filter(move |record| record.pos.seq >= from)
            .cloned()
    }

    /// Whether `records` run from the seq `from` to the newest record of this
    /// epoch with none missing. A run that doesn't is never replayed.
    fn unbroken(&self, from: u64, records: &[Record]) -> bool {
        let meta = self.writer.meta();
        let unbroken = records
            .iter()
            .zip(from..)
            .all(|(record, seq)| record.pos.epoch == meta.epoch && record.pos.seq == seq)
            && from + records.len() as u64 == meta.next_seq;
        if !unbroken {
            tracing::error!(
                session_id = %self.session_id, from,
                "the session's log has a gap; the subscriber starts afresh"
            );
        }
        unbroken
    }
}
