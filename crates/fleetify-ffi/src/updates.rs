//! A view model's updates, read one at a time.

use std::future::poll_fn;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use fleetify_viewmodel::observe::{Observable, Snapshot, Subscription, Update};

/// One subscriber's updates, for an object that Swift holds. One caller at a
/// time waits for the next.
pub(crate) struct Updates<S: Snapshot>(Mutex<Reading<S>>);

struct Reading<S: Snapshot> {
    /// `None` once it is closed.
    subscription: Option<Subscription<S>>,
    waiting: Option<Waker>,
}

impl<S: Snapshot> Updates<S> {
    pub fn of(observable: &Observable<S>) -> Self {
        Self(Mutex::new(Reading {
            subscription: Some(observable.subscribe()),
            waiting: None,
        }))
    }

    /// The next update, or `None` once the view model is gone or this is
    /// closed.
    pub async fn next(&self) -> Option<Update<S>> {
        poll_fn(|cx| self.poll_next(cx)).await
    }

    /// As [`next`](Self::next), for whoever waits for more than one.
    pub fn poll_next(&self, cx: &mut Context<'_>) -> Poll<Option<Update<S>>> {
        let mut reading = self.reading();
        reading.waiting = Some(cx.waker().clone());
        match &mut reading.subscription {
            Some(subscription) => subscription.poll_next(cx),
            None => Poll::Ready(None),
        }
    }

    /// Reads what waits, and says whether something did. `None` once it is over.
    pub fn drain(&self, cx: &mut Context<'_>) -> Option<bool> {
        let mut has_changed = false;
        loop {
            match self.poll_next(cx) {
                Poll::Ready(Some(_)) => has_changed = true,
                Poll::Ready(None) => return None,
                Poll::Pending => return Some(has_changed),
            }
        }
    }

    /// Unsubscribes, and ends the wait of whoever waits. UniFFI doesn't pass
    /// the cancellation of a Swift task on to the future it awaits, so the task
    /// does it with this.
    pub fn close(&self) {
        let waiting = {
            let mut reading = self.reading();
            reading.subscription = None;
            reading.waiting.take()
        };
        if let Some(waiting) = waiting {
            waiting.wake();
        }
    }

    fn reading(&self) -> MutexGuard<'_, Reading<S>> {
        // Whole between any two calls, whoever panicked with it.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
