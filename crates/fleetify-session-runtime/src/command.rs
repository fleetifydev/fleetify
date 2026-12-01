//! The commands that steer a session, and whether one is admitted.
//!
//! Every [`Command`] carries an ID its sender mints, the owner epoch it
//! expects, and an expiry. [`admit`] decides whether a command is new, one
//! already recorded, or refused. A command's ID is written in the same
//! transaction as its record
//! ([`LogWriter::push_command`](crate::log::LogWriter::push_command)), so a
//! retried command is an [`Admission::Duplicate`] and never runs twice.

use serde_json::Value;

use crate::log::{LogPos, LogStore, SessionMeta, StoreError};

/// A command to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Minted by the sender. A retry sends the same ID, so the command is
    /// carried out once.
    pub id: String,
    /// The owner epoch the sender expects. A command naming any other than the
    /// session's is refused ([`RejectReason::StaleOwner`]). `None` takes
    /// whichever is current: the host trusts its own commands.
    pub owner_epoch: Option<u64>,
    /// When the command lapses, in Unix milliseconds: one that arrives later
    /// is refused ([`RejectReason::Expired`]). A retry keeps the first
    /// attempt's expiry, so once it has passed a retry is refused too, and
    /// [`LogStore::purge_commands`] can forget the command.
    pub expires_at_ms: i64,
    pub op: Op,
}

/// What a command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// A message for the agent. It starts a turn, or waits in the queue while
    /// one is in flight.
    Send { text: String },
    /// Ends the turn in flight.
    Interrupt,
    /// Ends the turn in flight as [`Op::Interrupt`] does, cancels the queued
    /// sends, and stops the session's container.
    Stop,
    /// Answers the open prompt `prompt_id`. `digest` is the digest of the
    /// request the person was shown, and the answer applies only while it is
    /// the prompt's ([`RejectReason::DigestMismatch`] otherwise). An approval
    /// whose `always_tool` names the prompt's own tool (its
    /// [`auto_key`](crate::PromptSpec::auto_key)) also approves that tool's
    /// later prompts without asking; any other name is ignored.
    Answer {
        prompt_id: String,
        digest: String,
        answer: Value,
        always_tool: Option<String>,
    },
    /// Changes the session's agent settings, or passes it a sign-in code.
    Control(ControlOp),
}

impl Op {
    /// The op's name in its command's record and frames: `"send"` for
    /// [`Op::Send`].
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Send { .. } => "send",
            Self::Interrupt => "interrupt",
            Self::Stop => "stop",
            Self::Answer { .. } => "answer",
            Self::Control(_) => "control",
        }
    }
}

/// A change to the session's agent settings, or a sign-in code for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlOp {
    /// Switches the session to this model.
    SetModel(String),
    /// Sets the agent's config option `id` to `value`.
    SetConfig { id: String, value: String },
    /// A sign-in code the person pasted, for an agent that waits for one.
    AuthCode(String),
}

/// What became of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Recorded at `pos`. `queued` is true for a send that waits behind the
    /// turn in flight.
    Accepted { pos: LogPos, queued: bool },
    /// Recorded before, at `pos`, so it wasn't carried out again.
    Duplicate { pos: LogPos },
    /// Refused; nothing was recorded.
    Rejected(RejectReason),
}

/// Why a command was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RejectReason {
    /// It arrived after its expiry.
    Expired,
    /// It names an owner epoch other than the session's.
    StaleOwner,
    /// It answers a prompt that isn't open: never asked, already answered, or
    /// cancelled.
    UnknownPrompt,
    /// It answers a prompt with the digest of another request than the one the
    /// prompt shows.
    DigestMismatch,
    /// The runtime wasn't ready to take it. It can be sent again.
    NotReady,
}

impl RejectReason {
    /// The reason's name as it is sent: `"stale_owner"` for
    /// [`RejectReason::StaleOwner`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::StaleOwner => "stale_owner",
            Self::UnknownPrompt => "unknown_prompt",
            Self::DigestMismatch => "digest_mismatch",
            Self::NotReady => "not_ready",
        }
    }
}

/// What [`admit`] decided about a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// Not recorded before, on time, and for the current owner: carry it out.
    Fresh,
    /// Already recorded, at this position: answer as before, without carrying
    /// it out again.
    Duplicate(LogPos),
    /// Refused, for this reason.
    Rejected(RejectReason),
}

/// Decides whether `cmd` is fresh, a duplicate or refused, for the session
/// whose meta is `meta`, at `now_ms` (Unix milliseconds).
///
/// The checks run in this order:
/// 1. A command whose ID the log has recorded is a duplicate, even past its
///    expiry, so a retry learns where it landed.
/// 2. A command that arrives after its expiry (`now_ms > expires_at_ms`) is
///    refused as [`RejectReason::Expired`]; one that arrives at it is on time.
/// 3. A command naming an owner epoch other than the session's is refused as
///    [`RejectReason::StaleOwner`]; one naming none is not.
///
/// It reads only flushed dedup rows, so a command whose record is still in a
/// writer's buffer isn't a duplicate yet. It writes nothing, and fails only
/// when the store can't be read.
pub async fn admit(
    store: &LogStore,
    session_id: &str,
    meta: &SessionMeta,
    cmd: &Command,
    now_ms: i64,
) -> Result<Admission, StoreError> {
    if let Some(pos) = store.command_pos(session_id, &cmd.id).await? {
        return Ok(Admission::Duplicate(pos));
    }
    Ok(admit_unrecorded(meta, cmd, now_ms))
}

/// [`admit`]'s checks after the first, for a command the log hasn't recorded
/// or whose ID couldn't be looked up: expiry, then owner epoch.
pub(crate) fn admit_unrecorded(meta: &SessionMeta, cmd: &Command, now_ms: i64) -> Admission {
    if now_ms > cmd.expires_at_ms {
        return Admission::Rejected(RejectReason::Expired);
    }
    if cmd
        .owner_epoch
        .is_some_and(|epoch| epoch != meta.owner_epoch)
    {
        return Admission::Rejected(RejectReason::StaleOwner);
    }
    Admission::Fresh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{LogStore, LogWriter};
    use serde_json::json;

    fn send(id: &str, expires_at_ms: i64, owner_epoch: Option<u64>) -> Command {
        Command {
            id: id.into(),
            owner_epoch,
            expires_at_ms,
            op: Op::Send { text: "hi".into() },
        }
    }

    #[tokio::test]
    async fn a_command_past_its_expiry_is_refused() {
        let store = LogStore::open_in_memory().await.unwrap();
        let w = LogWriter::load(store.clone(), "s1").await.unwrap();
        let on_time = admit(&store, "s1", w.meta(), &send("c1", 5_000, None), 5_000)
            .await
            .unwrap();
        let late = admit(&store, "s1", w.meta(), &send("c1", 5_000, None), 5_001)
            .await
            .unwrap();
        assert!(matches!(on_time, Admission::Fresh));
        assert!(matches!(late, Admission::Rejected(RejectReason::Expired)));
    }

    #[tokio::test]
    async fn a_command_from_an_old_owner_epoch_is_refused() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        w.meta_mut().owner_epoch = 2;
        let old = admit(&store, "s1", w.meta(), &send("c1", 9_000, Some(1)), 1)
            .await
            .unwrap();
        let current = admit(&store, "s1", w.meta(), &send("c2", 9_000, Some(2)), 1)
            .await
            .unwrap();
        let local = admit(&store, "s1", w.meta(), &send("c3", 9_000, None), 1)
            .await
            .unwrap();
        assert!(matches!(old, Admission::Rejected(RejectReason::StaleOwner)));
        assert!(matches!(
            (current, local),
            (Admission::Fresh, Admission::Fresh)
        ));
    }

    #[tokio::test]
    async fn a_command_that_already_landed_is_a_duplicate_even_after_it_expired() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        let rec = w.push_command("c1", 5_000, json!({"command_id":"c1","kind":"send"}), 1);
        w.flush().await.unwrap();
        let again = admit(&store, "s1", w.meta(), &send("c1", 5_000, None), 9_999)
            .await
            .unwrap();
        assert!(matches!(again, Admission::Duplicate(pos) if pos == rec.pos));
    }

    #[tokio::test]
    async fn dedup_rows_go_when_their_command_could_no_longer_arrive() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        w.push_command("c1", 5_000, json!({}), 1);
        w.push_command("c2", 9_000, json!({}), 1);
        w.flush().await.unwrap();
        assert_eq!(store.purge_commands(6_000).await.unwrap(), 1);
        assert!(store.command_pos("s1", "c1").await.unwrap().is_none());
        assert!(store.command_pos("s1", "c2").await.unwrap().is_some());
    }

    #[test]
    fn reasons_have_wire_names() {
        assert_eq!(RejectReason::Expired.as_str(), "expired");
        assert_eq!(RejectReason::DigestMismatch.as_str(), "digest_mismatch");
        assert_eq!(Op::Interrupt.kind(), "interrupt");
    }

    #[tokio::test]
    async fn the_checks_run_in_order_duplicate_then_expired_then_stale_owner() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        let rec = w.push_command("c1", 5_000, json!({}), 1);
        w.meta_mut().owner_epoch = 2;
        w.flush().await.unwrap();
        let landed = admit(&store, "s1", w.meta(), &send("c1", 5_000, Some(1)), 9_999)
            .await
            .unwrap();
        let unseen = admit(&store, "s1", w.meta(), &send("c2", 5_000, Some(1)), 9_999)
            .await
            .unwrap();
        assert_eq!(
            landed,
            Admission::Duplicate(rec.pos),
            "recorded beats expired and stale"
        );
        assert_eq!(
            unseen,
            Admission::Rejected(RejectReason::Expired),
            "expired beats stale"
        );
    }

    #[tokio::test]
    async fn a_command_naming_a_newer_owner_epoch_is_refused_too() {
        let store = LogStore::open_in_memory().await.unwrap();
        let w = LogWriter::load(store.clone(), "s1").await.unwrap();
        let ahead = admit(&store, "s1", w.meta(), &send("c1", 9_000, Some(1)), 1)
            .await
            .unwrap();
        assert_eq!(ahead, Admission::Rejected(RejectReason::StaleOwner));
    }

    #[tokio::test]
    async fn a_dedup_row_stays_while_a_retry_would_still_be_on_time() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        let rec = w.push_command("c1", 5_000, json!({}), 1);
        w.flush().await.unwrap();
        assert_eq!(store.purge_commands(5_000).await.unwrap(), 0);
        let retry = admit(&store, "s1", w.meta(), &send("c1", 5_000, None), 5_000)
            .await
            .unwrap();
        assert_eq!(retry, Admission::Duplicate(rec.pos));
    }

    #[tokio::test]
    async fn purging_fails_like_every_write_while_the_store_cannot_write() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
        w.push_command("c1", 5_000, json!({}), 1);
        w.flush().await.unwrap();
        store.fail_writes(true);
        assert!(matches!(
            store.purge_commands(9_999).await,
            Err(StoreError::Unavailable)
        ));
        assert!(
            store.command_pos("s1", "c1").await.unwrap().is_some(),
            "reads still work"
        );
        store.fail_writes(false);
        assert_eq!(store.purge_commands(9_999).await.unwrap(), 1);
    }
}
