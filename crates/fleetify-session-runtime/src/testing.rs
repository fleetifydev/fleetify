//! A kit for testing the runtime and the hosts that drive it: a clock set by
//! hand, a driver that plays a script, a harness that wires them to a
//! [`Supervisor`], and a turn context with no runtime behind it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Semaphore};

use crate::clock::Clock;
use crate::command::{Command, ControlOp, Op, RejectReason};
use crate::driver::{Port, TurnContext, TurnDriver, TurnEnd, TurnInput, TurnMsg};
use crate::log::LogStore;
use crate::prompt::{Opened, PromptSpec, Prompts};
use crate::state::SessionState;
use crate::supervisor::{RuntimeConfig, Subscription, Supervisor};

/// How long [`frames`] and [`settle`] wait before they fail the test.
const PATIENCE: Duration = Duration::from_secs(2);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A clock that moves only when it is told to.
#[derive(Debug)]
pub struct ManualClock {
    now_ms: AtomicI64,
}

impl ManualClock {
    /// A clock that reads `ms`.
    pub fn at(ms: i64) -> Arc<Self> {
        Arc::new(Self {
            now_ms: AtomicI64::new(ms),
        })
    }

    /// Moves the clock on by `ms`.
    pub fn advance(&self, ms: i64) {
        self.now_ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// One step of a [`ScriptedDriver`]'s turn.
#[derive(Debug, Clone)]
pub enum Step {
    /// [`TurnContext::mark_running`].
    Running,
    /// Emits the frame.
    Emit(Value),
    /// [`TurnContext::set_meta`].
    Meta(Value),
    /// Asks the prompt and keeps the answer ([`ScriptedDriver::answers`]).
    Ask(PromptSpec),
    /// Waits for a [`ScriptedDriver::release`], or for the turn's session to be
    /// interrupted or stopped.
    Hold,
    /// Never returns.
    Park,
    /// Keeps [`TurnContext::is_interrupted`] ([`ScriptedDriver::seen_interrupted`]).
    SeeInterrupted,
    /// Panics.
    Panic,
    /// Ends the turn so.
    End(TurnEnd),
}

/// What a [`ScriptedDriver`] saw.
#[derive(Default)]
struct Seen {
    turns_started: Vec<String>,
    interrupts: usize,
    stops: usize,
    answers: Vec<Option<Value>>,
    seen_interrupted: Vec<bool>,
    last_context: Option<TurnContext>,
}

/// A driver whose turns play a script.
///
/// Every turn plays the script set last before it started, step by step; a
/// script with no [`Step::End`] ends [`TurnEnd::Completed`]. Its control
/// answers `SetModel(m)` with `{"type":"model_set","model":m}`, `SetConfig`
/// with no frame, and refuses `AuthCode` with `"no sign-in is waiting"`.
pub struct ScriptedDriver {
    script: Mutex<Vec<Step>>,
    /// One permit for each release not yet taken by a [`Step::Hold`].
    releases: Semaphore,
    /// How many times each session was interrupted or stopped.
    signals: watch::Sender<HashMap<String, u64>>,
    seen: Mutex<Seen>,
}

impl ScriptedDriver {
    /// A driver with an empty script: its turns end at once.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(Vec::new()),
            releases: Semaphore::new(0),
            signals: watch::Sender::new(HashMap::new()),
            seen: Mutex::new(Seen::default()),
        })
    }

    /// Sets the script every later turn plays.
    pub fn script(&self, steps: Vec<Step>) {
        *locked(&self.script) = steps;
    }

    /// Lets one [`Step::Hold`] pass: one waiting now, or the next one reached.
    pub fn release(&self) {
        self.releases.add_permits(1);
    }

    /// The command IDs of the turns started, in order.
    pub fn turns_started(&self) -> Vec<String> {
        locked(&self.seen).turns_started.clone()
    }

    /// How many times [`TurnDriver::interrupt`] was called.
    pub fn interrupts(&self) -> usize {
        locked(&self.seen).interrupts
    }

    /// How many times [`TurnDriver::stop`] was called.
    pub fn stops(&self) -> usize {
        locked(&self.seen).stops
    }

    /// What each [`Step::Ask`] got, in order.
    pub fn answers(&self) -> Vec<Option<Value>> {
        locked(&self.seen).answers.clone()
    }

    /// What each [`Step::SeeInterrupted`] saw, in order.
    pub fn seen_interrupted(&self) -> Vec<bool> {
        locked(&self.seen).seen_interrupted.clone()
    }

    /// A clone of the context the latest turn started with.
    pub fn last_context(&self) -> Option<TurnContext> {
        locked(&self.seen).last_context.clone()
    }

    fn signals(&self, session_id: &str) -> u64 {
        self.signals.borrow().get(session_id).copied().unwrap_or(0)
    }

    fn signal(&self, session_id: &str) {
        self.signals.send_modify(|signals| {
            *signals.entry(session_id.to_owned()).or_default() += 1;
        });
    }

    /// Waits for a release, or for the session to be signalled past `seen`.
    async fn hold(&self, session_id: &str, seen: u64) {
        let mut signals = self.signals.subscribe();
        tokio::select! {
            biased;
            _ = signals.wait_for(|s| s.get(session_id).copied().unwrap_or(0) > seen) => {}
            permit = self.releases.acquire() => {
                if let Ok(permit) = permit {
                    permit.forget();
                }
            }
        }
    }
}

#[async_trait::async_trait]
impl TurnDriver for ScriptedDriver {
    async fn run_turn(&self, ctx: TurnContext, input: TurnInput) -> TurnEnd {
        let steps = locked(&self.script).clone();
        let signalled = self.signals(&ctx.session_id);
        {
            let mut seen = locked(&self.seen);
            seen.turns_started.push(input.command_id);
            seen.last_context = Some(ctx.clone());
        }
        for step in steps {
            match step {
                Step::Running => ctx.mark_running().await,
                Step::Emit(frame) => ctx.emitter.emit(frame).await,
                Step::Meta(meta) => ctx.set_meta(meta).await,
                Step::Ask(spec) => {
                    let answer = ctx.prompts.ask(spec).await;
                    locked(&self.seen).answers.push(answer);
                }
                Step::Hold => self.hold(&ctx.session_id, signalled).await,
                Step::Park => std::future::pending::<()>().await,
                Step::SeeInterrupted => {
                    let interrupted = ctx.is_interrupted();
                    locked(&self.seen).seen_interrupted.push(interrupted);
                }
                Step::Panic => panic!("the script panics here"),
                Step::End(end) => return end,
            }
        }
        TurnEnd::Completed
    }

    async fn interrupt(&self, session_id: &str) {
        locked(&self.seen).interrupts += 1;
        self.signal(session_id);
    }

    async fn stop(&self, session_id: &str) {
        locked(&self.seen).stops += 1;
        self.signal(session_id);
    }

    async fn control(&self, _session_id: &str, op: ControlOp) -> Result<Option<Value>, String> {
        match op {
            ControlOp::SetModel(model) => Ok(Some(json!({"type": "model_set", "model": model}))),
            ControlOp::SetConfig { .. } => Ok(None),
            ControlOp::AuthCode(_) => Err("no sign-in is waiting".into()),
        }
    }
}

/// A supervisor over an in-memory log, with a [`ScriptedDriver`] installed.
pub struct Harness {
    pub rt: Arc<Supervisor>,
    pub driver: Arc<ScriptedDriver>,
    pub clock: Arc<ManualClock>,
    pub store: LogStore,
}

/// A [`Harness`] with the default settings and the clock at `1_000_000`.
pub async fn harness() -> Harness {
    harness_with(RuntimeConfig::default()).await
}

/// A [`Harness`] with these settings and the clock at `1_000_000`.
pub async fn harness_with(cfg: RuntimeConfig) -> Harness {
    let store = LogStore::open_in_memory()
        .await
        .expect("an in-memory log opens");
    let clock = ManualClock::at(1_000_000);
    let rt = Supervisor::new(store.clone(), cfg, clock.clone());
    let driver = ScriptedDriver::new();
    rt.install_driver(driver.clone());
    Harness {
        rt,
        driver,
        clock,
        store,
    }
}

/// A send with the ID `id`, for the current owner, expiring at `1_600_000`.
pub fn send(id: &str, text: &str) -> Command {
    op(id, Op::Send { text: text.into() })
}

/// A command with the ID `id`, for the current owner, expiring at `1_600_000`.
pub fn op(id: &str, op: Op) -> Command {
    Command {
        id: id.into(),
        owner_epoch: None,
        expires_at_ms: 1_600_000,
        op,
    }
}

/// The subscription's wire frames up to and including the first one `until`
/// matches. Panics when none has come within 2 s, or the subscription ends.
pub async fn frames(sub: &mut Subscription, until: impl Fn(&Value) -> bool) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    let mut got = Vec::new();
    loop {
        let event = tokio::time::timeout_at(deadline, sub.next())
            .await
            .unwrap_or_else(|_| panic!("no matching frame within 2 s; got {got:?}"));
        let Some(event) = event else {
            panic!("the subscription ended before a matching frame; got {got:?}");
        };
        let frame = event.to_wire(sub.session_id());
        let matched = until(&frame);
        got.push(frame);
        if matched {
            return got;
        }
    }
}

/// Waits until the session is in `state`. Panics when it isn't within 2 s.
pub async fn settle(rt: &Supervisor, session_id: &str, state: SessionState) {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let now = rt.state(session_id).await;
        if now == state {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{session_id} is still {} after 2 s, not {}",
            now.as_str(),
            state.as_str()
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The runtime's side of a [`detached_turn`].
pub(crate) struct Detached {
    frames: mpsc::UnboundedSender<Value>,
    prompts: Mutex<Prompts>,
}

impl Detached {
    pub(crate) fn handle(&self, msg: TurnMsg) {
        match msg {
            TurnMsg::Emit(frame) => {
                let _ = self.frames.send(frame);
            }
            TurnMsg::MarkRunning | TurnMsg::SetMeta(_) => {}
            TurnMsg::Ask(spec, resolve) => {
                let opened = locked(&self.prompts).open(spec, resolve);
                if let Opened::Asked { frame, .. } = opened {
                    let _ = self.frames.send(frame);
                }
            }
        }
    }
}

/// A turn context with no runtime behind it, for testing a host's turn code.
///
/// The receiver gets every frame the turn emits, as it was emitted, and the
/// frame of every prompt that waits for an answer; a prompt answered without
/// asking sends none. `mark_running` and `set_meta` do nothing. The
/// [`DetachedTurn`] answers and cancels the turn's prompts and interrupts it.
pub fn detached_turn(
    session_id: &str,
) -> (TurnContext, mpsc::UnboundedReceiver<Value>, DetachedTurn) {
    let (frames, rx) = mpsc::unbounded_channel();
    let detached = Arc::new(Detached {
        frames,
        prompts: Mutex::new(Prompts::default()),
    });
    let interrupted = Arc::new(AtomicBool::new(false));
    let ctx = TurnContext::new(
        session_id.to_owned(),
        Port::Detached(Arc::clone(&detached)),
        Arc::clone(&interrupted),
    );
    let turn = DetachedTurn {
        detached,
        interrupted,
    };
    (ctx, rx, turn)
}

/// Steers a [`detached_turn`] from outside, as the session's actor would.
pub struct DetachedTurn {
    detached: Arc<Detached>,
    interrupted: Arc<AtomicBool>,
}

impl DetachedTurn {
    /// Answers the open prompt `id`, as [`Prompts::answer`] does.
    pub async fn answer(
        &self,
        id: &str,
        digest: &str,
        answer: Value,
        always_tool: Option<&str>,
    ) -> Result<(), RejectReason> {
        locked(&self.detached.prompts).answer(id, digest, answer, always_tool)
    }

    /// Cancels every open prompt: each hears `None`.
    pub fn cancel_all(&self) {
        locked(&self.detached.prompts).cancel_all();
    }

    /// Interrupts the turn: [`TurnContext::is_interrupted`] is then true.
    pub fn interrupt(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
    }
}
