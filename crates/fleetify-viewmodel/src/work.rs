//! How a view model's task takes orders and waits for its calls.
//!
//! Its state is the task's alone. A handle asks for something by sending a
//! step to take on it, and a call to the backend ends in one: no lock is held
//! and no call is cut short because whoever asked for it went away.

use std::future::Future;
use std::pin::Pin;

use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};

/// Something to do on the state.
pub(crate) type Step<S> = Box<dyn FnOnce(&mut S) + Send>;

/// The view model's task has ended: the app is closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the app is closing")]
pub struct Closed;

/// The handles' side.
pub(crate) struct Asks<S>(mpsc::UnboundedSender<Step<S>>);

impl<S> Clone for Asks<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S: 'static> Asks<S> {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<Step<S>>) {
        let (asks, asked) = mpsc::unbounded_channel();
        (Self(asks), asked)
    }

    /// Has the task do `step`. Nothing happens once it has ended.
    pub fn tell(&self, step: impl FnOnce(&mut S) + Send + 'static) {
        let _ = self.0.send(Box::new(step));
    }

    /// Has the task do `step`, and waits until something answers.
    pub fn ask<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut S, oneshot::Sender<T>) + Send + 'static,
    ) -> impl Future<Output = Result<T, Closed>> + Send + 'static {
        let (answer, answered) = oneshot::channel();
        // Before the first poll: a command is given when it is called.
        self.tell(|state| step(state, answer));
        async { answered.await.map_err(|_| Closed) }
    }
}

/// The calls a task waits for. Each ends in a step.
pub(crate) struct Calls<S>(FuturesUnordered<Pin<Box<dyn Future<Output = Step<S>> + Send>>>);

impl<S: 'static> Calls<S> {
    pub fn new() -> Self {
        Self(FuturesUnordered::new())
    }

    /// Makes `call`, then does `then` with what it answered.
    pub fn start<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut S, T) + Send + 'static,
    ) {
        self.0.push(Box::pin(async {
            let answer = call.await;
            Box::new(|state: &mut S| then(state, answer)) as Step<S>
        }));
    }

    /// The step of the next call that ends. Waits for ever while there is
    /// none.
    pub async fn next(&mut self) -> Step<S> {
        match self.0.next().await {
            Some(step) => step,
            None => std::future::pending().await,
        }
    }
}
