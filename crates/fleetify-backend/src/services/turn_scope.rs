//! The running turn of each session, for code outside the turn's task.
//!
//! A turn's prompts live in the session runtime's [`PromptBook`], which only
//! the turn's own task holds. A server tool's endpoint (`routers::remote_mcp`)
//! and the agentic executor's `RemoteTools` run outside that task, so each
//! running turn registers a [`TurnScope`] here: they ask through it, in the
//! turn's prompts, and race their server call against its halted signal,
//! which Interrupt and Stop fire.
//!
//! A scope also keeps its turn's [`WaitClock`]: how long the turn has spent
//! with a prompt open. A dispatched turn's time limits count only the rest
//! ([`within_budget`], [`quiet_for`]).
//!
//! The registry is process-wide, as `dispatch_prompts`'s handlers are,
//! because a dispatched turn runs with no `AppState` at hand.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fleetify_session_runtime::{PromptBook, PromptSpec, Supervisor};
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::Instant;

/// Who a turn's prompts go through.
#[derive(Clone)]
pub enum TurnAsker {
    /// A send's turn: its prompts wait until answered or cancelled.
    Window(PromptBook),
    /// A turn the Fleet dispatched: its prompts are refused when nobody
    /// answers within `dispatch_prompts::PROMPT_TIMEOUT`.
    Dispatched {
        rt: Arc<Supervisor>,
        book: PromptBook,
    },
}

/// The running turn of a session, as code outside the turn's task sees it.
#[derive(Clone)]
pub struct TurnScope {
    session_id: String,
    asker: TurnAsker,
    halted: Arc<watch::Sender<bool>>,
    /// Halted by a Stop or an Interrupt, not by the turn's end.
    stopped: Arc<AtomicBool>,
    waits: Arc<WaitClock>,
}

impl TurnScope {
    /// Puts `spec` to the person in the turn's prompts and waits for the
    /// answer; `None` means cancelled (Interrupt, Stop, the turn's end) or,
    /// on a dispatched turn, refused. The turn's wait clock counts the ask
    /// open while it waits, also when the ask is dropped midway.
    pub async fn ask(&self, spec: PromptSpec) -> Option<Value> {
        self.ask_or(spec, crate::services::dispatch_prompts::expired_refusal())
            .await
    }

    /// [`Self::ask`], where a dispatched turn's prompt nobody answers in
    /// time is closed with `expired` (a skipped question, say) instead of
    /// a refusal.
    pub async fn ask_or(&self, spec: PromptSpec, expired: Value) -> Option<Value> {
        let _open = self.waits.open();
        match &self.asker {
            TurnAsker::Window(book) => book.ask(spec).await,
            TurnAsker::Dispatched { rt, book } => {
                crate::services::dispatch_prompts::ask_expiring(
                    rt,
                    &self.session_id,
                    book,
                    spec,
                    expired,
                )
                .await
            }
        }
    }

    /// Resolves once the scope was halted ([`halt`]) or its guard dropped.
    pub async fn halted(&self) {
        let mut rx = self.halted.subscribe();
        // The sender lives as long as `self`, so this only returns once set.
        let _ = rx.wait_for(|halted| *halted).await;
    }

    /// Whether the scope was halted or its guard dropped.
    pub fn is_halted(&self) -> bool {
        *self.halted.borrow()
    }

    /// Whether a Stop or an Interrupt halted the scope ([`halt`]): false
    /// when only its turn ended.
    pub fn was_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn halt(&self) {
        self.halted.send_replace(true);
    }
}

struct Entry {
    generation: u64,
    scope: TurnScope,
}

/// session id → its running turn's scope.
fn scopes() -> MutexGuard<'static, HashMap<String, Entry>> {
    static MAP: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Registers the scope of `session_id`'s running turn, in place of any scope
/// the session had, until the returned guard is dropped.
pub fn register(session_id: &str, asker: TurnAsker) -> ScopeGuard {
    let scope = TurnScope {
        session_id: session_id.to_owned(),
        asker,
        halted: Arc::new(watch::Sender::new(false)),
        stopped: Arc::default(),
        waits: Arc::default(),
    };
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    scopes().insert(
        session_id.to_owned(),
        Entry {
            generation,
            scope: scope.clone(),
        },
    );
    ScopeGuard {
        session_id: session_id.to_owned(),
        generation,
        scope,
    }
}

/// Holds a turn's scope registered. Dropping it halts the scope and takes it
/// out of the registry, unless a later turn's scope has taken its place.
pub struct ScopeGuard {
    session_id: String,
    generation: u64,
    scope: TurnScope,
}

impl ScopeGuard {
    pub fn scope(&self) -> TurnScope {
        self.scope.clone()
    }

    pub fn waits(&self) -> Arc<WaitClock> {
        Arc::clone(&self.scope.waits)
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        self.scope.halt();
        let mut map = scopes();
        if map
            .get(&self.session_id)
            .is_some_and(|entry| entry.generation == self.generation)
        {
            map.remove(&self.session_id);
        }
    }
}

/// The scope of `session_id`'s running turn, if it has one.
pub fn current(session_id: &str) -> Option<TurnScope> {
    scopes().get(session_id).map(|entry| entry.scope.clone())
}

/// Halts the scope of `session_id`'s running turn; does nothing without one.
pub fn halt(session_id: &str) {
    if let Some(entry) = scopes().get(session_id) {
        // First: whoever the halt wakes asks why.
        entry.scope.stopped.store(true, Ordering::SeqCst);
        entry.scope.halt();
    }
}

/// How long a turn has spent with at least one prompt open.
#[derive(Default)]
pub struct WaitClock {
    inner: Mutex<Waits>,
}

#[derive(Default)]
struct Waits {
    open: usize,
    /// When the current stretch with a prompt open began.
    since: Option<Instant>,
    /// The stretches that are over.
    total: Duration,
}

impl WaitClock {
    fn lock(&self) -> MutexGuard<'_, Waits> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a prompt is open now.
    pub fn is_waiting(&self) -> bool {
        self.lock().open > 0
    }

    /// The total time with at least one prompt open, the current stretch
    /// included.
    pub fn waited(&self) -> Duration {
        let waits = self.lock();
        waits.total + waits.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    fn open(&self) -> OpenPrompt<'_> {
        let mut waits = self.lock();
        if waits.open == 0 {
            waits.since = Some(Instant::now());
        }
        waits.open += 1;
        OpenPrompt(self)
    }
}

/// One open prompt on a [`WaitClock`], closed when dropped.
struct OpenPrompt<'a>(&'a WaitClock);

impl Drop for OpenPrompt<'_> {
    fn drop(&mut self) {
        let mut waits = self.0.lock();
        waits.open = waits.open.saturating_sub(1);
        if waits.open == 0 {
            if let Some(since) = waits.since.take() {
                waits.total += since.elapsed();
            }
        }
    }
}

/// [`within_budget`]'s budget ran out.
#[derive(Debug)]
pub struct BudgetSpent;

/// Runs `fut` for at most `budget` of working time: time spent with a prompt
/// open on `waits` doesn't count. It gives up only while no prompt is open;
/// while one is, it checks again every second.
pub async fn within_budget<F: Future>(
    budget: Duration,
    waits: &WaitClock,
    fut: F,
) -> Result<F::Output, BudgetSpent> {
    let start = Instant::now();
    let waited_before = waits.waited();
    tokio::pin!(fut);
    loop {
        let wake_in = if waits.is_waiting() {
            Duration::from_secs(1)
        } else {
            let waited = waits.waited().saturating_sub(waited_before);
            let worked = start.elapsed().saturating_sub(waited);
            if worked >= budget {
                return Err(BudgetSpent);
            }
            budget - worked
        };
        tokio::select! {
            out = &mut fut => return Ok(out),
            () = tokio::time::sleep(wake_in) => {}
        }
    }
}

/// Resolves once `limit` has gone by with no prompt open on `waits`, counted
/// from the call: a turn's loop races each next event against it, so an agent
/// that has gone silent (a hung subprocess, a lost resume) is caught, and one
/// that keeps working never is. As in [`within_budget`], time with a prompt
/// open doesn't count.
pub async fn quiet_for(waits: &WaitClock, limit: Duration) {
    let start = Instant::now();
    let waited_before = waits.waited();
    loop {
        let wake_in = if waits.is_waiting() {
            Duration::from_secs(1)
        } else {
            let waited = waits.waited().saturating_sub(waited_before);
            let quiet = start.elapsed().saturating_sub(waited);
            if quiet >= limit {
                return;
            }
            limit - quiet
        };
        tokio::time::sleep(wake_in).await;
    }
}
