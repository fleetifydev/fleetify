//! What is installed of the agents, and their sign-ins. One for the whole app:
//! a sign-in goes on when the page that started it closes, and whoever starts
//! it again joins it (`stores/agent-scan-store.ts`,
//! `stores/cli-login-store.ts`).

use std::collections::{HashMap, HashSet};
use std::future::{pending, Future};
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::providers;
use fleetify_desktop::pty::{self, Output};
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::settings::providers::Scan;
use fleetify_viewmodel::settings::sign_in::{failure, Asked, Phase, SignIn, SignInKey};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{interval_at, sleep, Instant, MissedTickBehavior};

const READ_EVERY: Duration = Duration::from_millis(400);
const ASK_EVERY: Duration = Duration::from_millis(2500);
/// How long a sign-in waits for a user who walked away.
const LIFETIME: Duration = Duration::from_secs(15 * 60);
/// How long an agent that is signed in may take to end by itself: it may
/// still be writing that down.
const GRACE: Duration = Duration::from_secs(3);
/// How long it is said that a sign-in worked.
const LINGER: Duration = Duration::from_secs(6);
/// How many times in a row a process has to be gone to count as ended. Its
/// end is told a moment after it.
const GONE_READS: u32 = 5;

/// The sign-ins that run, and those that have just ended.
pub type SignIns = HashMap<SignInKey, SignIn>;

/// Cheap to clone.
#[derive(Clone)]
pub struct AgentSetup {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    services: Arc<dyn DesktopHost>,
    runtime: Handle,
    scan: watch::Sender<Scan>,
    asking: Mutex<Asking>,
    sign_ins: watch::Sender<SignIns>,
    runs: Mutex<Runs>,
    /// The cards in chats that had one start by themselves.
    cards: Mutex<HashSet<String>>,
}

/// The scan that runs.
#[derive(Default)]
struct Asking {
    /// Whether it looks anew. `None` while none runs.
    now: Option<bool>,
    /// Whether another one that does has to follow.
    again: bool,
}

#[derive(Default)]
struct Runs {
    by_key: HashMap<SignInKey, Run>,
    last: u64,
}

struct Run {
    /// Tells it from an earlier one of the same key.
    id: u64,
    task: AbortHandle,
    process: Arc<OnceLock<String>>,
}

/// The process of a sign-in, which ends with this.
struct Process(String);

impl Drop for Process {
    fn drop(&mut self) {
        // One that has ended is no longer known by this ID.
        let _ = pty::kill(&self.0);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // What a panic left behind is still a whole value.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AgentSetup {
    pub fn new(client: Client, services: Arc<dyn DesktopHost>, runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                services,
                runtime,
                scan: watch::Sender::default(),
                asking: Mutex::default(),
                sign_ins: watch::Sender::default(),
                runs: Mutex::default(),
                cards: Mutex::default(),
            }),
        }
    }

    pub fn scan(&self) -> watch::Receiver<Scan> {
        self.kept.scan.subscribe()
    }

    pub fn sign_ins(&self) -> watch::Receiver<SignIns> {
        self.kept.sign_ins.subscribe()
    }

    /// Looks what there is of the agents. What the backend found a moment ago
    /// does, unless `anew`. One that already runs is enough, if it looks as
    /// closely.
    pub fn look(&self, anew: bool) {
        {
            let mut asking = lock(&self.kept.asking);
            match asking.now {
                Some(runs_anew) => {
                    asking.again |= anew && !runs_anew;
                    return;
                }
                None => asking.now = Some(anew),
            }
        }
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let mut anew = anew;
            loop {
                this.look_once(anew).await;
                let mut asking = lock(&this.kept.asking);
                if !std::mem::take(&mut asking.again) {
                    asking.now = None;
                    return;
                }
                anew = true;
                asking.now = Some(true);
            }
        });
    }

    async fn look_once(&self, anew: bool) {
        self.kept.scan.send_modify(|scan| {
            scan.is_running = true;
            scan.has_failed = false;
        });
        let found = self.kept.client.scan_agents(anew).await;
        self.kept.scan.send_modify(|scan| {
            scan.is_running = false;
            match found {
                Ok(agents) => scan.agents = Some(agents),
                Err(error) => {
                    tracing::warn!(%error, "the agents couldn't be scanned");
                    scan.has_failed = scan.agents.is_none();
                }
            }
        });
    }

    /// Starts a sign-in, or joins the one that runs.
    pub fn sign_in(&self, key: SignInKey) {
        let mut runs = lock(&self.kept.runs);
        let running = self
            .kept
            .sign_ins
            .borrow()
            .get(&key)
            .map(SignIn::is_running);
        if running == Some(true) {
            return;
        }
        let process = Arc::<OnceLock<String>>::default();
        let (this, its) = (self.clone(), process.clone());
        self.start(
            &mut runs,
            key,
            SignIn::default(),
            process,
            move |key, id| async move { this.run(&key, id, &its).await },
        );
    }

    /// Starts the sign-in that `card` in a chat is there for. A card does so once:
    /// what the user cancelled doesn't start again by itself.
    pub fn sign_in_for(&self, card: &str, key: SignInKey) {
        if lock(&self.kept.cards).insert(card.to_owned()) {
            self.sign_in(key);
        }
    }

    /// Whether the user signed an agent in by themselves, in a terminal. Where the
    /// agent can't say it counts as so: its next turn tells.
    pub async fn look_at(&self, key: SignInKey) -> bool {
        let account = key.account.as_deref();
        let answer = self.kept.client.agent_sign_in(&key.agent, account).await;
        if answer.is_ok_and(|now| !now.authenticated) {
            return false;
        }
        self.signed_in(key);
        true
    }

    /// Notes that an agent was signed in in another way: a key was saved.
    pub fn signed_in(&self, key: SignInKey) {
        let done = SignIn {
            phase: Phase::Done,
            ..SignIn::default()
        };
        let mut runs = lock(&self.kept.runs);
        let this = self.clone();
        self.start(
            &mut runs,
            key,
            done,
            Arc::default(),
            move |key, id| async move {
                this.look(true);
                sleep(LINGER).await;
                this.forget(&key, id);
            },
        );
    }

    /// Runs `work` for `key`, in place of what ran for it before. `now` is
    /// what shows of it at first.
    fn start<F: Future<Output = ()> + Send + 'static>(
        &self,
        runs: &mut Runs,
        key: SignInKey,
        now: SignIn,
        process: Arc<OnceLock<String>>,
        work: impl FnOnce(SignInKey, u64) -> F,
    ) {
        runs.last += 1;
        let id = runs.last;
        if let Some(run) = runs.by_key.remove(&key) {
            run.task.abort();
        }
        self.show(&key, now);
        let task = self
            .kept
            .runtime
            .spawn(work(key.clone(), id))
            .abort_handle();
        runs.by_key.insert(key, Run { id, task, process });
    }

    /// Stops a sign-in and its process.
    pub fn cancel(&self, key: &SignInKey) {
        let mut runs = lock(&self.kept.runs);
        if let Some(run) = runs.by_key.remove(key) {
            run.task.abort();
        }
        self.kept.sign_ins.send_modify(|all| {
            if let Some(sign_in) = all.get_mut(key) {
                sign_in.phase = Phase::Cancelled;
            }
        });
    }

    /// Hands a sign-in the code that its page showed.
    pub fn submit(&self, key: SignInKey, code: String) {
        let (id, process) = {
            let runs = lock(&self.kept.runs);
            let Some(run) = runs.by_key.get(&key) else {
                return;
            };
            let Some(process) = run.process.get() else {
                return;
            };
            (run.id, process.clone())
        };
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let answer = providers::agent_login_submit(process, code).await;
            this.change(&key, id, |sign_in| {
                if answer["ok"] == true {
                    sign_in.code_sent = true;
                    sign_in.error = None;
                } else {
                    let why = answer["error"].as_str().filter(|why| !why.is_empty());
                    sign_in.error = Some(why.unwrap_or("Couldn't send the code.").to_owned());
                }
            });
        });
    }

    fn show(&self, key: &SignInKey, sign_in: SignIn) {
        self.kept.sign_ins.send_modify(|all| {
            all.insert(key.clone(), sign_in);
        });
    }

    /// Changes what shows of the run `id`, unless another took its place.
    fn change(&self, key: &SignInKey, id: u64, change: impl FnOnce(&mut SignIn)) {
        // Held until it is changed, so what is cancelled stays so.
        let runs = lock(&self.kept.runs);
        if runs.by_key.get(key).is_none_or(|run| run.id != id) {
            return;
        }
        self.kept.sign_ins.send_if_modified(|all| {
            let Some(sign_in) = all.get_mut(key) else {
                return false;
            };
            let before = sign_in.clone();
            change(sign_in);
            *sign_in != before
        });
    }

    fn forget(&self, key: &SignInKey, id: u64) {
        let mut runs = lock(&self.kept.runs);
        if runs.by_key.get(key).is_some_and(|run| run.id == id) {
            runs.by_key.remove(key);
            self.kept.sign_ins.send_modify(|all| {
                all.remove(key);
            });
        }
    }

    async fn run(&self, key: &SignInKey, id: u64, process: &OnceLock<String>) {
        let ended = self.follow(key, id, process).await;
        match ended {
            Err(why) => self.change(key, id, |sign_in| {
                sign_in.phase = Phase::Failed;
                sign_in.error = Some(why);
            }),
            Ok(process) => {
                self.change(key, id, |sign_in| {
                    sign_in.phase = Phase::Done;
                    sign_in.error = None;
                });
                self.look(true);
                if let Some(process) = process {
                    sleep(GRACE).await;
                    drop(process);
                    sleep(LINGER - GRACE).await;
                } else {
                    sleep(LINGER).await;
                }
                self.forget(key, id);
            }
        }
    }

    /// Has the agent sign in, and waits until it has. Gives its process if
    /// that still runs, or why nobody was signed in.
    async fn follow(
        &self,
        key: &SignInKey,
        id: u64,
        process: &OnceLock<String>,
    ) -> Result<Option<Process>, String> {
        // One that was signed in before looks so all along, even when its
        // login no longer works. Only a clean end says something then.
        let mut before = pin!(self.is_signed_in(key));
        let mut was_signed_in = None;

        let events = self.kept.services.clone();
        let answer =
            providers::agent_login_default(events, key.agent.clone(), key.account.clone()).await;
        let Some(started) = answer["pty_id"].as_str() else {
            let why = answer["error"].as_str().filter(|why| !why.is_empty());
            return Err(why.unwrap_or("The sign-in couldn't start.").to_owned());
        };
        let running = Process(started.to_owned());
        let _ = process.set(started.to_owned());
        self.change(key, id, |sign_in| sign_in.phase = Phase::Waiting);

        let every = |period| {
            let mut ticks = interval_at(Instant::now() + period, period);
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            ticks
        };
        let (mut read, mut ask) = (every(READ_EVERY), every(ASK_EVERY));
        let mut time_is_up = pin!(sleep(LIFETIME));
        let mut asked: Option<Pin<Box<dyn Future<Output = bool> + Send + '_>>> = None;
        let mut output = String::new();
        let mut gone = 0;
        let exit_code = loop {
            tokio::select! {
                signed_in = &mut before, if was_signed_in.is_none() => {
                    was_signed_in = Some(signed_in);
                }
                _ = read.tick() => match pty::snapshot(started) {
                    Some(Output::Running(said)) => {
                        gone = 0;
                        self.heard(key, id, &mut output, said);
                    }
                    Some(Output::Exited { output: said, code }) => {
                        self.heard(key, id, &mut output, said);
                        break Some(code);
                    }
                    None => {
                        gone += 1;
                        if gone == GONE_READS {
                            break None;
                        }
                    }
                },
                _ = ask.tick(), if asked.is_none() && was_signed_in == Some(false) => {
                    asked = Some(Box::pin(self.is_signed_in(key)));
                }
                signed_in = answered(&mut asked) => {
                    asked = None;
                    if signed_in {
                        return Ok(Some(running));
                    }
                }
                () = &mut time_is_up => {
                    return Err("The sign-in timed out. Try again when you're ready.".to_owned());
                }
            }
        };

        drop(running);
        self.change(key, id, |sign_in| sign_in.phase = Phase::Checking);
        let worked = exit_code == Some(0) || was_signed_in == Some(false);
        if self.is_signed_in(key).await && worked {
            Ok(None)
        } else {
            Err(failure(&output, exit_code))
        }
    }

    /// Takes everything a sign-in has said so far.
    fn heard(&self, key: &SignInKey, id: u64, before: &mut String, said: String) {
        if !said.is_empty() && said != *before {
            let asked = Asked::read(&said);
            self.change(key, id, |sign_in| sign_in.asked = asked);
            *before = said;
        }
    }

    async fn is_signed_in(&self, key: &SignInKey) -> bool {
        let account = key.account.as_deref();
        let answer = self.kept.client.agent_sign_in(&key.agent, account).await;
        answer.is_ok_and(|agent| agent.authenticated)
    }
}

/// Waits for `asked`, for ever while there is nothing asked.
async fn answered(asked: &mut Option<Pin<Box<dyn Future<Output = bool> + Send + '_>>>) -> bool {
    match asked {
        Some(asked) => asked.await,
        None => pending().await,
    }
}

/// Has the messages go out again that waited for one of the `sign_ins`, until
/// these end.
pub async fn resume_chats(mut sign_ins: watch::Receiver<SignIns>, chats: ChatsVm) {
    let mut before = HashSet::new();
    loop {
        let done: HashSet<_> = {
            let now = sign_ins.borrow_and_update();
            let done = now
                .iter()
                .filter(|(_, sign_in)| sign_in.phase == Phase::Done);
            done.map(|(key, _)| key.clone()).collect()
        };
        for key in done.difference(&before) {
            chats.signed_in(&key.agent, key.account.as_deref());
        }
        before = done;
        if sign_ins.changed().await.is_err() {
            return;
        }
    }
}
