//! How a view model tells the apps what it shows
//! (docs/native/adr/0004-state-and-threads.md).
//!
//! A view model publishes snapshots. A subscriber first gets the current one,
//! then, for each later one, only what changed. Nobody waits for a slow
//! subscriber: the updates it hasn't read are dropped for one fresh snapshot.
//!
//! Nothing here needs an async runtime: a [`Subscription`] can be awaited on
//! any executor, a UI's own included.

pub(crate) mod list;
mod pace;

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};

pub use list::ListChange;
pub(crate) use pace::Pace;

/// How many updates may wait to be read by one subscriber.
const WAITING: usize = 64;

/// What a view model shows: immutable for whoever holds it, and cheap to
/// clone.
pub trait Snapshot: Clone + Send + 'static {
    /// One thing that differs between two snapshots.
    type Change: Clone + Send + 'static;

    /// What turns this snapshot into `next`, in the order to apply it. Empty
    /// when they show the same.
    fn changes_to(&self, next: &Self) -> Vec<Self::Change>;

    /// Carries out one change.
    fn apply(&mut self, change: Self::Change);
}

/// What a subscriber gets.
#[derive(Debug, Clone, PartialEq)]
pub enum Update<S: Snapshot> {
    /// All there is to show, at revision `rev`: the first update, and one
    /// after others were dropped.
    Reset { rev: u64, snapshot: S },
    /// What turns the snapshot of `rev - 1` into the one of `rev`.
    Changes { rev: u64, changes: Vec<S::Change> },
}

/// The publishing side, held by the view model.
pub(crate) struct Publisher<S: Snapshot>(Arc<Mutex<Published<S>>>);

/// Where to subscribe. Cheap to clone.
pub struct Observable<S: Snapshot>(Arc<Mutex<Published<S>>>);

struct Published<S: Snapshot> {
    rev: u64,
    snapshot: S,
    subscribers: Vec<Weak<Mutex<Queue<S>>>>,
    closed: bool,
}

struct Queue<S: Snapshot> {
    waiting: VecDeque<Update<S>>,
    waker: Option<Waker>,
    closed: bool,
}

/// One subscriber's updates. Dropping it unsubscribes.
pub struct Subscription<S: Snapshot>(Arc<Mutex<Queue<S>>>);

/// What these locks guard is whole between any two calls, so one that
/// panicked elsewhere left nothing half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<S: Snapshot> Publisher<S> {
    pub fn new(snapshot: S) -> Self {
        Self(Arc::new(Mutex::new(Published {
            rev: 0,
            snapshot,
            subscribers: Vec::new(),
            closed: false,
        })))
    }

    pub fn observable(&self) -> Observable<S> {
        Observable(self.0.clone())
    }

    /// Makes `next` the current snapshot and tells the subscribers what
    /// changed. Says nothing when nothing did.
    pub fn publish(&self, next: S) {
        let mut published = lock(&self.0);
        let changes = published.snapshot.changes_to(&next);
        if changes.is_empty() {
            return;
        }
        published.rev += 1;
        published.snapshot = next;
        let Published {
            rev,
            snapshot,
            subscribers,
            ..
        } = &mut *published;
        subscribers.retain(|subscriber| {
            let Some(queue) = subscriber.upgrade() else {
                return false;
            };
            let mut queue = lock(&queue);
            if queue.waiting.len() < WAITING {
                queue.waiting.push_back(Update::Changes {
                    rev: *rev,
                    changes: changes.clone(),
                });
            } else {
                queue.waiting.clear();
                queue.waiting.push_back(Update::Reset {
                    rev: *rev,
                    snapshot: snapshot.clone(),
                });
            }
            queue.wake();
            true
        });
    }
}

impl<S: Snapshot> Drop for Publisher<S> {
    fn drop(&mut self) {
        let mut published = lock(&self.0);
        published.closed = true;
        for queue in published.subscribers.drain(..) {
            if let Some(queue) = queue.upgrade() {
                let mut queue = lock(&queue);
                queue.closed = true;
                queue.wake();
            }
        }
    }
}

impl<S: Snapshot> Queue<S> {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }
}

impl<S: Snapshot> Clone for Observable<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S: Snapshot> Observable<S> {
    /// What is shown now.
    #[must_use]
    pub fn snapshot(&self) -> S {
        lock(&self.0).snapshot.clone()
    }

    /// Gets every update from now on, the first of them the current snapshot.
    #[must_use = "dropping it unsubscribes"]
    pub fn subscribe(&self) -> Subscription<S> {
        let mut published = lock(&self.0);
        let first = Update::Reset {
            rev: published.rev,
            snapshot: published.snapshot.clone(),
        };
        let queue = Arc::new(Mutex::new(Queue {
            waiting: VecDeque::from([first]),
            waker: None,
            closed: published.closed,
        }));
        published.subscribers.push(Arc::downgrade(&queue));
        Subscription(queue)
    }
}

impl<S: Snapshot> Subscription<S> {
    /// The next update, or `None` once the view model is gone. A future
    /// dropped before it is done loses no update.
    pub async fn next(&mut self) -> Option<Update<S>> {
        poll_fn(|cx| self.poll_next(cx)).await
    }

    /// [`next`](Self::next), for a caller that polls.
    pub fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<Update<S>>> {
        let mut queue = lock(&self.0);
        if let Some(update) = queue.waiting.pop_front() {
            return Poll::Ready(Some(update));
        }
        if queue.closed {
            return Poll::Ready(None);
        }
        queue.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// What a subscriber shows: a snapshot it keeps up to date.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown<S: Snapshot> {
    pub rev: u64,
    pub snapshot: S,
}

/// An update that doesn't follow what is shown. A new subscription starts
/// from a whole snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the update is of revision {got}, not {expected}")]
pub struct Gap {
    pub expected: u64,
    pub got: u64,
}

impl<S: Snapshot> Shown<S> {
    /// Carries out `update`.
    ///
    /// # Errors
    ///
    /// When it isn't the one after what is shown, which stays as it was.
    pub fn update(&mut self, update: Update<S>) -> Result<(), Gap> {
        match update {
            Update::Reset { rev, snapshot } => *self = Self { rev, snapshot },
            Update::Changes { rev, changes } => {
                let expected = self.rev + 1;
                if rev != expected {
                    return Err(Gap { expected, got: rev });
                }
                self.rev = rev;
                for change in changes {
                    self.snapshot.apply(change);
                }
            }
        }
        Ok(())
    }
}
