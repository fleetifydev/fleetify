//! A turn the host runs itself ([`ExternalTurn`]), and what stops its runner
//! ([`InterruptFn`]).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};

use crate::actor::Ending;
use crate::driver::{Emitter, Port, TurnEnd};
use crate::prompt::PromptBook;

/// What Interrupt and Stop call to end an [`ExternalTurn`]: the host's own
/// way to stop the runner that holds it. It runs in a task of its own, and
/// has to really end the runner: once the grace after the Interrupt or Stop
/// is over, the session ends the turn anyway. It must not call
/// [`Supervisor::stop`] or [`Supervisor::interrupt`] for its own session,
/// which would wait on it in turn until the grace ran out.
///
/// [`Supervisor::stop`]: super::Supervisor::stop
/// [`Supervisor::interrupt`]: super::Supervisor::interrupt
pub type InterruptFn = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A turn the host runs itself, holding the session's turn, from
/// [`Supervisor::begin_external_turn`].
///
/// Its frames go through its [`emitter`](Self::emitter), its permission
/// prompts through its [`prompts`](Self::prompts), and
/// [`finish`](Self::finish) ends it as a turn ends: after a Stop the session
/// is `stopped` whatever it ends with. Dropped without `finish`, it ends
/// `failed` at the stage `agent` with the reason `turn dropped`. Once the
/// grace after an Interrupt or a Stop has run out, the session ends it
/// whether or not its runner is still going, so the runner's
/// [`InterruptFn`] has to really stop it. Once it has ended, its emitter does
/// nothing, and every prompt it opens is cancelled at once.
///
/// [`Supervisor::begin_external_turn`]: super::Supervisor::begin_external_turn
#[must_use = "an external turn dropped without `finish` ends as failed"]
pub struct ExternalTurn {
    emitter: Emitter,
    prompts: PromptBook,
    /// Tells the session's actor how the turn ended. Dropping it says the
    /// turn was dropped.
    end: Option<oneshot::Sender<Ending>>,
}

impl ExternalTurn {
    pub(crate) fn new(port: Port, end: oneshot::Sender<Ending>) -> Self {
        Self {
            emitter: Emitter::new(port.clone()),
            prompts: PromptBook::new(port),
            end: Some(end),
        }
    }

    /// A turn that has already ended: its emitter reaches nothing, and its
    /// prompts are cancelled at once.
    pub(crate) fn ended() -> Self {
        let (tx, _) = mpsc::channel(1);
        let port = Port::Actor { tx, turn: 0 };
        Self {
            emitter: Emitter::new(port.clone()),
            prompts: PromptBook::new(port),
            end: None,
        }
    }

    /// Whether the turn had already ended when it was handed over: the
    /// session took no turn (it was forgotten or archived, or the runtime had
    /// shut down), or a Stop cancelled the wait. Its runner then runs nothing:
    /// the emitter reaches nothing and [`finish`](Self::finish) does nothing.
    ///
    /// It tells only how the turn stood at the hand-over: a turn handed over
    /// live stays `false` here after an Interrupt, a Stop or the grace has
    /// ended it.
    pub fn is_ended(&self) -> bool {
        self.end.is_none()
    }

    /// Sends the turn's frames to its session, as a driver's turn does.
    pub fn emitter(&self) -> Emitter {
        self.emitter.clone()
    }

    /// Puts the turn's permission prompts to the person, as a driver's turn
    /// does ([`TurnContext::prompts`](crate::TurnContext)): each is shown to
    /// every subscriber of the session, answered from any of them, and
    /// cancelled when the turn ends.
    pub fn prompts(&self) -> PromptBook {
        self.prompts.clone()
    }

    /// Ends the turn so, and returns once the session has carried that out.
    pub async fn finish(mut self, end: TurnEnd) {
        let Some(tx) = self.end.take() else {
            return;
        };
        let (applied, done) = oneshot::channel();
        if tx.send(Ending { end, applied }).is_ok() {
            let _ = done.await;
        }
    }
}
