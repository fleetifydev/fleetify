//! What a host implements to run a session's turns, and the handles a turn
//! holds while it runs.
//!
//! The runtime knows nothing of agents. It hands each turn to the host's
//! [`TurnDriver`], with a [`TurnContext`] whose handles reach the session's
//! actor: an [`Emitter`] for the turn's frames and a
//! [`PromptBook`] for its permission prompts.
//! Every handle carries its turn's number, and once that turn has ended the
//! actor ignores it, so a straggler can't write.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::mpsc;

use crate::actor::Msg;
use crate::command::ControlOp;
use crate::prompt::{PromptBook, PromptSpec, Resolver};
use crate::state::{FailStage, SessionState};

/// What a turn does through its handles, as a message to the session's actor.
pub(crate) enum TurnMsg {
    /// A frame of the turn's output.
    Emit(Value),
    /// The agent has started working on the turn.
    MarkRunning,
    /// The host's notes on the turn, for a subscriber that attaches mid-turn.
    SetMeta(Value),
    /// A prompt to put to the person, whose answer the resolver hears.
    Ask(PromptSpec, Resolver),
}

impl TurnMsg {
    /// Drops a message that can't be carried out. A prompt's resolver hears
    /// `None`, so nothing waits on it.
    pub(crate) fn refuse(self) {
        if let Self::Ask(_, resolve) = self {
            resolve(None);
        }
    }
}

/// Where a turn's handles send what the turn does.
#[derive(Clone)]
pub(crate) enum Port {
    /// The session's actor, for the turn numbered `turn`.
    Actor { tx: mpsc::Sender<Msg>, turn: u64 },
    /// A turn with no runtime behind it ([`crate::testing::detached_turn`]).
    #[cfg(any(test, feature = "test-util"))]
    Detached(Arc<crate::testing::Detached>),
}

impl Port {
    pub(crate) async fn send(&self, msg: TurnMsg) {
        match self {
            Self::Actor { tx, turn } => {
                let sent = tx.send(Msg::Turn { turn: *turn, msg }).await;
                if let Err(mpsc::error::SendError(Msg::Turn { msg, .. })) = sent {
                    msg.refuse(); // the actor has gone
                }
            }
            #[cfg(any(test, feature = "test-util"))]
            Self::Detached(turn) => turn.handle(msg),
        }
    }
}

/// Sends a turn's frames to its session: each is logged and published to the
/// session's subscribers. Once the turn has ended it does nothing.
#[derive(Clone)]
pub struct Emitter {
    port: Port,
}

impl Emitter {
    pub(crate) fn new(port: Port) -> Self {
        Self { port }
    }

    /// Logs `frame` and publishes it. A stream chunk (`message_delta`,
    /// `thinking`) may be merged with the chunks next to it first.
    pub async fn emit(&self, frame: Value) {
        self.port.send(TurnMsg::Emit(frame)).await;
    }
}

/// What a running turn holds: its session, its handles, and whether it was
/// interrupted.
#[derive(Clone)]
pub struct TurnContext {
    pub session_id: String,
    pub emitter: Emitter,
    pub prompts: PromptBook,
    port: Port,
    interrupted: Arc<AtomicBool>,
}

impl TurnContext {
    pub(crate) fn new(session_id: String, port: Port, interrupted: Arc<AtomicBool>) -> Self {
        Self {
            session_id,
            emitter: Emitter::new(port.clone()),
            prompts: PromptBook::new(port.clone()),
            port,
            interrupted,
        }
    }

    /// Tells the session the agent has started on the turn: its state moves
    /// from `preparing` to `running`.
    pub async fn mark_running(&self) {
        self.port.send(TurnMsg::MarkRunning).await;
    }

    /// Whether Interrupt or Stop has reached the turn. A turn that is still
    /// preparing checks it before it starts the agent.
    pub fn is_interrupted(&self) -> bool {
        self.interrupted.load(Ordering::SeqCst)
    }

    /// Keeps `meta` as the turn's notes, such as the transcript row it writes
    /// to. A subscriber that attaches mid-turn gets them with the turn.
    pub async fn set_meta(&self, meta: Value) {
        self.port.send(TurnMsg::SetMeta(meta)).await;
    }
}

/// The message a turn answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnInput {
    /// The ID of the send that started the turn.
    pub command_id: String,
    pub text: String,
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq)]
pub enum TurnEnd {
    Completed,
    Failed { stage: FailStage, reason: String },
}

/// What a host implements to run turns. Each call runs in a task of its own,
/// so the session's actor never waits on one, and each method gets the
/// session's ID.
#[async_trait::async_trait]
pub trait TurnDriver: Send + Sync + 'static {
    /// Runs one turn to its end. It runs in a task of its own, which is
    /// aborted when the turn hasn't returned within the grace after Interrupt
    /// or Stop.
    async fn run_turn(&self, ctx: TurnContext, input: TurnInput) -> TurnEnd;
    /// Asks the session's agent to end the turn in flight. It runs in a task
    /// of its own; no turn starts until it returns, or until the grace after
    /// it was called is over.
    async fn interrupt(&self, session_id: &str);
    /// Ends the turn in flight as [`interrupt`](Self::interrupt) does, and
    /// stops the session's container. It is called with no turn in flight too,
    /// and holds back the next turn as `interrupt` does.
    async fn stop(&self, session_id: &str);
    /// Applies a settings change or a sign-in code. It runs in a task of its
    /// own; until it returns, no turn starts and the session's later controls
    /// wait, so commands apply in order. A Stop stops waiting for it.
    ///
    /// Its result is published to the session when it arrives, also after a
    /// Stop stopped waiting: `Ok(Some(frame))` as that frame, `Err(text)` as
    /// an `error` frame. `Ok(None)`, or a control that panics, publishes
    /// nothing.
    async fn control(&self, session_id: &str, op: ControlOp) -> Result<Option<Value>, String>;
    /// Whether the session stops now that a turn of a send has ended: asked
    /// once per turn, however it ended (it returned, was interrupted or cut
    /// off, or panicked), unless a Stop ended it. When it does, the runtime
    /// carries out a Stop after the turn's end is recorded and before a
    /// queued send can start, so the log keeps the turn and how it ended. It
    /// is synchronous and called on the session's actor's task, as
    /// [`state_changed`](Self::state_changed) is. The default never does.
    fn stops_after_turn(&self, session_id: &str) -> bool {
        let _ = session_id;
        false
    }
    /// Called after every state move, once the move is recorded: the session
    /// went from `from` to `to`. It is synchronous and called on the
    /// session's actor's task, so it must hand the news on and return, never
    /// block. The default does nothing.
    fn state_changed(&self, session_id: &str, from: SessionState, to: SessionState) {
        let _ = (session_id, from, to);
    }
}
