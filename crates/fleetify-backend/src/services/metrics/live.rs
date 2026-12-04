//! The turns running now, one per session at most: where the flows feed their events, where a
//! user's stop and waits reach the turn they belong to, and what the metrics read while it runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::meter::{LiveTurn, TurnMeter};
use super::record::TurnRecord;
use crate::bridges::BridgeEvent;

type Shared = Arc<Mutex<TurnMeter>>;

fn running() -> &'static Mutex<HashMap<String, Shared>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Shared>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn current(session_id: &str) -> Option<Shared> {
    lock(running()).get(session_id).cloned()
}

/// A turn being measured. Dropped without [`Running::finish`] (its task ended some other way),
/// it leaves nothing behind.
pub struct Running {
    meter: Shared,
    session_id: String,
}

/// Start measuring a turn of `meter`'s session; it is that session's running turn from now.
pub fn begin(meter: TurnMeter) -> Running {
    let session_id = meter.session_id().to_string();
    let meter = Arc::new(Mutex::new(meter));
    lock(running()).insert(session_id.clone(), Arc::clone(&meter));
    Running { meter, session_id }
}

impl Running {
    pub fn set_message(&self, id: &str) {
        lock(&self.meter).set_message(id);
    }
    pub fn observe(&self, ev: &BridgeEvent) {
        lock(&self.meter).observe_at(ev, Instant::now());
    }
    pub fn time_out(&self) {
        lock(&self.meter).time_out();
    }
    pub fn fail(&self, why: String) {
        lock(&self.meter).fail(why);
    }
    /// The turn is over: its row, and it is no longer its session's running turn.
    pub fn finish(self) -> TurnRecord {
        self.leave();
        let at = Instant::now();
        let meter = Arc::clone(&self.meter);
        drop(self);
        match Arc::try_unwrap(meter) {
            Ok(m) => m.into_inner().unwrap_or_else(|e| e.into_inner()).finish(at),
            // a wait guard still holds it: end with a copy of what it measured
            Err(shared) => {
                let m = lock(&shared).clone();
                m.finish(at)
            }
        }
    }
    fn leave(&self) {
        let mut map = lock(running());
        if map
            .get(&self.session_id)
            .is_some_and(|m| Arc::ptr_eq(m, &self.meter))
        {
            map.remove(&self.session_id);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.leave();
    }
}

/// The user stopped the session's running turn.
pub fn stop(session_id: &str) {
    if let Some(m) = current(session_id) {
        lock(&m).stop();
    }
}

/// The session's running turn waits on the user until the guard is dropped: a permission prompt
/// or a question is open.
pub fn waiting(session_id: &str) -> Option<WaitGuard> {
    let meter = current(session_id)?;
    lock(&meter).wait_begin(Instant::now());
    Some(WaitGuard { meter })
}

pub struct WaitGuard {
    meter: Shared,
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        lock(&self.meter).wait_end(Instant::now());
    }
}

/// The session's running turn, as far as it has got.
pub fn snapshot(session_id: &str) -> Option<LiveTurn> {
    current(session_id).map(|m| lock(&m).live(Instant::now()))
}

/// Every running turn, by session.
pub fn snapshots() -> HashMap<String, LiveTurn> {
    let now = Instant::now();
    let all: Vec<(String, Shared)> = lock(running())
        .iter()
        .map(|(k, v)| (k.clone(), Arc::clone(v)))
        .collect();
    all.into_iter()
        .map(|(k, m)| (k, lock(&m).live(now)))
        .collect()
}

/// The message the session's running turn writes, which its derived turns leave alone.
pub fn message_of(session_id: &str) -> Option<String> {
    current(session_id).and_then(|m| lock(&m).message().map(str::to_string))
}
