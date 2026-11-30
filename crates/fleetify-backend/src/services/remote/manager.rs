//! The connection manager: one live connection per saved server. On macOS
//! and Linux that is an OpenSSH master (`ControlMaster`) every command rides;
//! without a control directory (Windows, whose ssh has no masters) each
//! command connects by itself and "connected" means the last try got through.
//!
//! A connection goes Disconnected → Connecting (→ NeedsYou while ssh waits
//! for the user) → Connected, or ends in Error; concurrent callers share one
//! attempt. While connected, a heartbeat checks it and measures the round
//! trip. One that drops is reconnected with backoff while it is wanted
//! (pinned by [`RemoteManager::connect`] or held by a [`Lease`]); one nobody
//! wants is closed once idle. Every change goes out as [`RemoteEvent::State`].
//!
//! A connection's ssh processes belong to one task, its link, which holds the
//! manager weakly: dropping the manager stops its links and their masters. A
//! link changes its entry only while its generation is current, so a stopped
//! or replaced link can't overwrite a newer state.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt, Shared};
use sqlx::SqlitePool;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{broadcast, oneshot, watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};

use super::errors::{classify, stderr_tail, user_message, ErrorKind, RemoteError};
use super::model::RemoteConnection;
use super::prompts::{PromptBroker, TokenGuard};
use super::ssh_cmd::{askpass_env, common_options, control_options, AskpassEnv, SshDest};
use super::state::{ConnState, RemoteEvent};

/// How often a connect looks at ssh: its questions, its exit, the socket.
const POLL: Duration = Duration::from_millis(200);
/// Longest an `-O check`/`-O exit` or a heartbeat command may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a master told to exit gets before it is killed.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// How long ssh's stderr may stay open after ssh exited (a process it
/// started, such as askpass, can hold it).
const STDERR_EOF_WAIT: Duration = Duration::from_millis(500);
/// Most bytes of a master's stderr kept.
const STDERR_KEEP: usize = 16 * 1024;
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// How often a connection without a master is tried while it is wanted.
const DIRECT_HEARTBEAT: Duration = Duration::from_secs(60);
/// What a connection without a master runs to connect, and to stay checked.
const DIRECT_CHECK: &str = "echo fleetify-ok";
const ASKPASS_ROUTE: &str = "/api/internal/remote/askpass";
/// The status ssh exits with when it fails itself; any other is the remote
/// command's.
const SSH_FAILED: i32 = 255;
const EVENT_CAPACITY: usize = 256;

/// What the manager runs, where, and how often.
#[derive(Clone, Debug)]
pub struct RemoteManagerConfig {
    pub ssh_program: PathBuf,
    /// The program ssh asks its questions through; without one ssh can't ask.
    pub askpass_program: Option<PathBuf>,
    /// Where the masters' sockets go; without one, no masters.
    pub control_dir: Option<PathBuf>,
    /// The user's home, for a `~` in a key path.
    pub home: PathBuf,
    /// How often a live connection is checked.
    pub heartbeat: Duration,
    /// How often a master's round trip is measured.
    pub latency_every: Duration,
    /// How long a connection nobody wants stays open.
    pub idle_after: Duration,
    /// How long a connect may take, not counting time a question waits for
    /// the user.
    pub connect_wait: Duration,
}

impl RemoteManagerConfig {
    /// `ssh` from `PATH`, this binary as the askpass program, and masters on
    /// macOS and Linux.
    pub fn production() -> Self {
        #[cfg(unix)]
        // SAFETY: getuid has no preconditions and can't fail.
        let control_dir = Some(super::ssh_cmd::control_dir(
            &fleetify_core::fleetify_home(),
            unsafe { libc::getuid() },
        ));
        #[cfg(not(unix))]
        let control_dir = None;
        Self {
            ssh_program: "ssh".into(),
            askpass_program: std::env::current_exe().ok(),
            control_dir,
            home: fleetify_core::user_home(),
            heartbeat: Duration::from_secs(15),
            latency_every: Duration::from_secs(30),
            idle_after: Duration::from_secs(10 * 60),
            connect_wait: Duration::from_secs(20),
        }
    }

    /// A manager that never runs ssh unless a test points it at a fake, with
    /// short timings.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self {
            ssh_program: "ssh-not-used".into(),
            askpass_program: None,
            control_dir: None,
            home: "/nonexistent-home".into(),
            heartbeat: Duration::from_millis(500),
            latency_every: Duration::from_secs(1),
            idle_after: Duration::from_secs(60),
            connect_wait: Duration::from_secs(10),
        }
    }
}

/// What a remote command left: its exit status (-1 when killed by a
/// signal), its output, and its stderr. Not classified: a remote command's
/// failure is its own business.
#[derive(Debug)]
pub struct CmdOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// A use of a connection: while one lives the connection is wanted, so it
/// stays open and reconnects if it drops.
pub struct Lease {
    id: String,
    dest: SshDest,
    interactive: bool,
    usage: Arc<Usage>,
}

impl Lease {
    fn new(conn: &RemoteConnection, interactive: bool, usage: Arc<Usage>) -> Self {
        usage.leases.fetch_add(1, Ordering::SeqCst);
        usage.touch();
        Self {
            id: conn.id.clone(),
            dest: SshDest::from_connection(conn),
            interactive,
            usage,
        }
    }

    pub fn connection_id(&self) -> &str {
        &self.id
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Stamped first: the idle check never sees the last lease gone with
        // an old stamp.
        self.usage.touch();
        self.usage.leases.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How many leases hold a connection, and when one was last taken or
/// returned. Leases drop without the manager's lock, hence atomics.
struct Usage {
    leases: AtomicUsize,
    last_use: parking_lot::Mutex<Instant>,
}

impl Usage {
    fn touch(&self) {
        *self.last_use.lock() = Instant::now();
    }

    fn in_use(&self) -> bool {
        self.leases.load(Ordering::SeqCst) > 0
    }
}

/// A connect's outcome, once there is one.
type Outcome = Option<Result<(), RemoteError>>;
/// Resolves once a link's task has ended.
type Done = Shared<BoxFuture<'static, ()>>;

struct Entry {
    id: String,
    state: ConnState,
    /// Connected by the user: wanted until they disconnect.
    pinned: bool,
    usage: Arc<Usage>,
    /// Which link may change this entry: a fresh generation whenever one
    /// starts or stops, unique in the manager, so a link from before a
    /// `forget` can't pass for a later one.
    gen: u64,
    /// The connect under way, whose outcome every caller awaits.
    attempt: Option<watch::Receiver<Outcome>>,
    /// Dropping it stops the current link, which closes its master.
    stop: Option<oneshot::Sender<()>>,
    done: Option<Done>,
}

impl Entry {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            state: ConnState::Disconnected,
            pinned: false,
            usage: Arc::new(Usage {
                leases: AtomicUsize::new(0),
                last_use: parking_lot::Mutex::new(Instant::now()),
            }),
            gen: 0,
            attempt: None,
            stop: None,
            done: None,
        }
    }

    /// Moves to `state`, announcing it if it changed.
    fn set(&mut self, events: &broadcast::Sender<RemoteEvent>, state: ConnState) {
        if self.state != state {
            self.state = state.clone();
            let _ = events.send(RemoteEvent::State {
                id: self.id.clone(),
                state,
            });
        }
    }

    fn wanted(&self) -> bool {
        self.pinned || self.usage.in_use()
    }

    fn idle(&self, after: Duration) -> bool {
        !self.wanted() && self.usage.last_use.lock().elapsed() >= after
    }

    /// Stops the link (`gen`: a fresh generation) and marks the connection
    /// disconnected. What resolves once the link's task is over.
    fn stop_link(&mut self, gen: u64, events: &broadcast::Sender<RemoteEvent>) -> Option<Done> {
        self.gen = gen;
        self.stop = None;
        self.attempt = None;
        self.set(events, ConnState::Disconnected);
        self.done.clone()
    }
}

/// Keeps one connection per saved server. See the module docs.
pub struct RemoteManager {
    ssh: Arc<Ssh>,
    events: broadcast::Sender<RemoteEvent>,
    entries: Mutex<HashMap<String, Entry>>,
    /// The last generation handed out.
    gens: AtomicU64,
    /// Links of forgotten connections, by id, until they end: the next link
    /// for that id waits for its predecessor to close its master.
    closing: parking_lot::Mutex<HashMap<String, Done>>,
}

impl RemoteManager {
    /// `_pool`: the app's database, which nothing here reads yet.
    pub fn new(_pool: SqlitePool, cfg: RemoteManagerConfig) -> Arc<Self> {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let broker = Arc::new(PromptBroker::new(events.clone()));
        Arc::new(Self {
            ssh: Arc::new(Ssh { cfg, broker }),
            events,
            entries: Mutex::default(),
            gens: AtomicU64::new(0),
            closing: parking_lot::Mutex::default(),
        })
    }

    fn next_gen(&self) -> u64 {
        self.gens.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// State changes and ssh's questions, as they happen.
    pub fn subscribe(&self) -> broadcast::Receiver<RemoteEvent> {
        self.events.subscribe()
    }

    pub fn broker(&self) -> &PromptBroker {
        &self.ssh.broker
    }

    pub fn broker_arc(&self) -> Arc<PromptBroker> {
        Arc::clone(&self.ssh.broker)
    }

    /// Where connection `id` stands; `Disconnected` if it never connected.
    pub async fn state(&self, id: &str) -> ConnState {
        let entries = self.entries.lock().await;
        entries
            .get(id)
            .map_or(ConnState::Disconnected, |e| e.state.clone())
    }

    /// Every connection the manager knows, by id.
    pub async fn snapshot(&self) -> Vec<(String, ConnState)> {
        let entries = self.entries.lock().await;
        let mut all: Vec<_> = entries
            .values()
            .map(|e| (e.id.clone(), e.state.clone()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    /// Connects `conn` and keeps it connected until
    /// [`disconnect`](Self::disconnect). `interactive`: the user asked, so
    /// ssh's questions open a dialog.
    pub async fn connect(
        self: &Arc<Self>,
        conn: &RemoteConnection,
        interactive: bool,
    ) -> Result<(), RemoteError> {
        self.ensure(conn, interactive).await?;
        let mut entries = self.entries.lock().await;
        if let Some(entry) = entries.get_mut(&conn.id) {
            // Not if it was disconnected meanwhile.
            entry.pinned |= matches!(entry.state, ConnState::Connected { .. });
        }
        Ok(())
    }

    /// Closes connection `id` and stops keeping it; returns once its ssh
    /// processes are gone.
    pub async fn disconnect(&self, id: &str) {
        let done = {
            let mut entries = self.entries.lock().await;
            let Some(entry) = entries.get_mut(id) else {
                return;
            };
            entry.pinned = false;
            entry.stop_link(self.next_gen(), &self.events)
        };
        if let Some(done) = done {
            done.await;
        }
    }

    /// Connects `conn` unless it is connected, and keeps it open while the
    /// lease lives.
    pub async fn lease(
        self: &Arc<Self>,
        conn: &RemoteConnection,
        interactive: bool,
    ) -> Result<Lease, RemoteError> {
        let usage = {
            let mut entries = self.entries.lock().await;
            let entry = entries
                .entry(conn.id.clone())
                .or_insert_with(|| Entry::new(&conn.id));
            Arc::clone(&entry.usage)
        };
        // Taken first: the connection is wanted while it connects, and the
        // use is returned if connecting fails.
        let lease = Lease::new(conn, interactive, usage);
        self.ensure(conn, interactive).await?;
        Ok(lease)
    }

    /// Runs `remote_cmd` on the lease's server (through its master when
    /// there is one), feeding it `stdin`. Killed after `timeout`.
    pub async fn run(
        &self,
        lease: &Lease,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<CmdOutput, RemoteError> {
        let (id, dest) = (&lease.id, &lease.dest);
        self.ssh
            .exec(id, dest, remote_cmd, stdin, timeout, lease.interactive)
            .await
    }

    /// Disconnects `id` and drops all it knew: the connection was deleted,
    /// or its destination changed.
    pub async fn forget(&self, id: &str) {
        let done = {
            let mut entries = self.entries.lock().await;
            let Some(mut entry) = entries.remove(id) else {
                return;
            };
            let done = entry.stop_link(self.next_gen(), &self.events);
            if let Some(done) = &done {
                // Under the lock: a connect for `id` after this finds it.
                self.closing.lock().insert(id.to_owned(), done.clone());
            }
            done
        };
        let Some(done) = done else {
            return;
        };
        done.clone().await;
        let mut closing = self.closing.lock();
        if closing.get(id).is_some_and(|d| d.ptr_eq(&done)) {
            closing.remove(id);
        }
    }

    /// Returns once `conn` is connected, starting a connect unless one is
    /// under way; then it shares that one's outcome.
    async fn ensure(
        self: &Arc<Self>,
        conn: &RemoteConnection,
        interactive: bool,
    ) -> Result<(), RemoteError> {
        let mut attempt = {
            let mut entries = self.entries.lock().await;
            let entry = entries
                .entry(conn.id.clone())
                .or_insert_with(|| Entry::new(&conn.id));
            // A fresh connect isn't idle, even before anyone pins or leases.
            entry.usage.touch();
            if matches!(entry.state, ConnState::Connected { .. }) {
                return Ok(());
            }
            match &entry.attempt {
                Some(attempt) => attempt.clone(),
                None => self.start_link(entry, conn, interactive),
            }
        };
        let outcome = match attempt.wait_for(Option::is_some).await {
            Ok(outcome) => outcome.clone(),
            Err(_) => None,
        };
        // No outcome: the link stopped without one.
        outcome.unwrap_or_else(|| {
            let label = SshDest::from_connection(conn).label();
            Err(ssh_error(ErrorKind::Cancelled, &label, String::new()))
        })
    }

    /// Starts a link that connects `conn`, replacing (and stopping) the
    /// entry's last one. The receiver of its first connect's outcome.
    fn start_link(
        self: &Arc<Self>,
        entry: &mut Entry,
        conn: &RemoteConnection,
        interactive: bool,
    ) -> watch::Receiver<Outcome> {
        let (stop_tx, stop) = oneshot::channel();
        let (outcome, attempt) = watch::channel(None);
        entry.gen = self.next_gen();
        entry.stop = Some(stop_tx);
        entry.attempt = Some(attempt.clone());
        entry.set(&self.events, ConnState::Connecting);
        let dest = SshDest::from_connection(conn);
        let link = Link {
            mgr: Arc::downgrade(self),
            ssh: Arc::clone(&self.ssh),
            id: conn.id.clone(),
            gen: entry.gen,
            label: dest.label(),
            dest,
            stop,
        };
        let previous = entry
            .done
            .take()
            .or_else(|| self.closing.lock().remove(&conn.id));
        let task = tokio::spawn(link.run(interactive, outcome, previous));
        entry.done = Some(task.map(|_| ()).boxed().shared());
        attempt
    }
}

/// Runs ssh: the config and the broker its questions go to. Links hold it
/// without holding the manager.
struct Ssh {
    cfg: RemoteManagerConfig,
    broker: Arc<PromptBroker>,
}

impl Ssh {
    /// An `ssh` whose questions go to the broker under `token`, with null
    /// stdio and killed when dropped.
    fn command(&self, token: &TokenGuard) -> tokio::process::Command {
        let mut cmd = fleetify_core::process::tokio_command(&self.cfg.ssh_program);
        if let Some(program) = &self.cfg.askpass_program {
            let askpass = AskpassEnv {
                program: program.clone(),
                url: askpass_url(),
                token: token.token.clone(),
            };
            cmd.envs(askpass_env(&askpass, std::env::var_os("DISPLAY").is_some()));
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        cmd
    }

    /// `ssh -O <op>` on `dest`'s socket in `dir`. None when ssh didn't start
    /// or took too long.
    async fn control(&self, id: &str, dir: &Path, dest: &SshDest, op: &str) -> Option<Output> {
        let token = self.broker.issue_token(id, false);
        let mut cmd = self.command(&token);
        cmd.args(control_options(dir, false))
            .args(["-O", op])
            .args(dest.args(&self.cfg.home))
            .stderr(Stdio::piped());
        timeout(CHECK_TIMEOUT, cmd.output()).await.ok()?.ok()
    }

    async fn master_up(&self, id: &str, dir: &Path, dest: &SshDest) -> bool {
        let check = self.control(id, dir, dest, "check").await;
        check.is_some_and(|out| out.status.success())
    }

    /// Removes the socket a killed master left for `dest`: while it is there
    /// a new master can't listen, and ssh carries on without one.
    async fn clear_stale_socket(&self, id: &str, dir: &Path, dest: &SshDest) {
        let Some(check) = self.control(id, dir, dest, "check").await else {
            return;
        };
        if let Some(path) = stale_socket(&String::from_utf8_lossy(&check.stderr), dir) {
            let _ = std::fs::remove_file(path);
        }
    }

    async fn exec(
        &self,
        id: &str,
        dest: &SshDest,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
        limit: Duration,
        interactive: bool,
    ) -> Result<CmdOutput, RemoteError> {
        let label = dest.label();
        let token = self.broker.issue_token(id, interactive);
        let mut cmd = self.command(&token);
        if let Some(dir) = &self.cfg.control_dir {
            cmd.args(control_options(dir, false));
        }
        cmd.args(common_options())
            .args(dest.args(&self.cfg.home))
            .args(["--", remote_cmd])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|e| spawn_error(&e, &label))?;
        let pipe = child.stdin.take();
        let finished = async move {
            let feed = async move {
                if let (Some(mut pipe), Some(input)) = (pipe, stdin) {
                    // A command that stops reading early closes the pipe.
                    let _ = pipe.write_all(&input).await;
                }
            };
            tokio::join!(feed, child.wait_with_output()).1
        };
        match timeout(limit, finished).await {
            Ok(Ok(out)) => Ok(CmdOutput {
                status: out.status.code().unwrap_or(-1),
                stdout: out.stdout,
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            }),
            Ok(Err(e)) => Err(RemoteError::Io(format!(
                "Couldn't run the command on {label}: {e}"
            ))),
            // Dropping the child killed it.
            Err(_) => Err(RemoteError::Timeout(user_message(
                ErrorKind::Timeout,
                &label,
            ))),
        }
    }
}

/// How a connect ended.
enum Attempt {
    Up(Box<Master>),
    Failed(RemoteError),
    /// The link was told to stop.
    Stopped,
}

/// A live connection: the master (none without a control directory), its
/// stderr, and the token its questions go under.
struct Master {
    child: Option<Child>,
    stderr: Collector,
    _token: TokenGuard,
}

/// The task that owns one connection's ssh processes, from a connect until
/// it is stopped, gives up, or goes idle.
struct Link {
    mgr: Weak<RemoteManager>,
    ssh: Arc<Ssh>,
    id: String,
    gen: u64,
    dest: SshDest,
    label: String,
    /// Resolves when the link is to stop; never polled again after that.
    stop: oneshot::Receiver<()>,
}

impl Link {
    async fn run(
        mut self,
        mut interactive: bool,
        first: watch::Sender<Outcome>,
        previous: Option<Done>,
    ) {
        // The last link closes its master before this one opens another on
        // the same socket.
        if let Some(previous) = previous {
            previous.await;
        }
        let (mut first, mut reconnecting, mut backoff) = (Some(first), false, BACKOFF_START);
        loop {
            let outcome = match first.take() {
                Some(outcome) => outcome,
                None => {
                    tokio::select! {
                        _ = &mut self.stop => return,
                        () = sleep(backoff) => {}
                    }
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    match self.begin_reconnect().await {
                        Some(outcome) => outcome,
                        None => return,
                    }
                }
            };
            let mut master = match self.establish(interactive).await {
                Attempt::Up(master) => master,
                Attempt::Failed(err) => {
                    let state = error_state(&err);
                    self.with_entry(|e, m| {
                        e.attempt = None;
                        e.set(&m.events, state);
                    })
                    .await;
                    // A connect someone asked for ends here. A reconnect
                    // tries again while wanted, unless the user turned down
                    // its question.
                    let give_up = !reconnecting || err.kind() == ErrorKind::Cancelled;
                    let _ = outcome.send(Some(Err(err)));
                    if give_up {
                        return;
                    }
                    continue;
                }
                // Dropping `outcome` tells the callers.
                Attempt::Stopped => return,
            };
            let since = chrono::Utc::now().to_rfc3339();
            let current = self
                .with_entry(|e, m| {
                    e.attempt = None;
                    e.set(
                        &m.events,
                        ConnState::Connected {
                            latency_ms: None,
                            since,
                        },
                    );
                })
                .await;
            if current.is_none() {
                // Disconnected or replaced as it came up.
                self.close(&mut master).await;
                return;
            }
            let _ = outcome.send(Some(Ok(())));
            (interactive, reconnecting, backoff) = (false, true, BACKOFF_START);
            if !self.supervise(*master).await || !self.wanted().await {
                return;
            }
        }
    }

    /// Runs `f` on this link's entry while the link is current: none once
    /// the manager is gone or the link was stopped or replaced.
    async fn with_entry<R>(&self, f: impl FnOnce(&mut Entry, &RemoteManager) -> R) -> Option<R> {
        let mgr = self.mgr.upgrade()?;
        let mut entries = mgr.entries.lock().await;
        let entry = entries.get_mut(&self.id).filter(|e| e.gen == self.gen)?;
        Some(f(entry, &mgr))
    }

    async fn wanted(&self) -> bool {
        self.with_entry(|e, _| e.wanted()).await.unwrap_or(false)
    }

    /// Announces a reconnect, if the connection is still wanted: the sender
    /// of its outcome, which callers meanwhile share.
    async fn begin_reconnect(&self) -> Option<watch::Sender<Outcome>> {
        let (outcome, attempt) = watch::channel(None);
        let wanted = self.with_entry(|e, m| {
            let wanted = e.wanted();
            if wanted {
                e.attempt = Some(attempt);
                e.set(&m.events, ConnState::Connecting);
            }
            wanted
        });
        wanted.await.unwrap_or(false).then_some(outcome)
    }

    /// Starts ssh and waits until it is connected: the master's socket
    /// answers, or (without masters) the check command ran.
    async fn establish(&mut self, interactive: bool) -> Attempt {
        let ssh = Arc::clone(&self.ssh);
        let dir = ssh.cfg.control_dir.as_deref();
        if let Some(dir) = dir {
            if let Err(err) = ensure_private_dir(dir) {
                return Attempt::Failed(err);
            }
            ssh.clear_stale_socket(&self.id, dir, &self.dest).await;
        }
        let token = ssh.broker.issue_token(&self.id, interactive);
        let mut cmd = ssh.command(&token);
        if let Some(dir) = dir {
            cmd.args(control_options(dir, true));
        }
        cmd.args(common_options());
        if dir.is_some() {
            // `ControlMaster=yes` makes it the master; adding `-M` would turn
            // on ask mode, where every command must be allowed via askpass.
            cmd.arg("-N");
        }
        cmd.args(self.dest.args(&ssh.cfg.home));
        if dir.is_none() {
            cmd.args(["--", DIRECT_CHECK]);
        }
        let mut child = match cmd.stderr(Stdio::piped()).spawn() {
            Ok(child) => child,
            Err(e) => return Attempt::Failed(spawn_error(&e, &self.label)),
        };
        let mut stderr = Collector::start(child.stderr.take());
        let cancelled = || ssh_error(ErrorKind::Cancelled, &self.label, String::new());
        let mut deadline = Instant::now() + ssh.cfg.connect_wait;
        let mut asking: Option<String> = None;
        loop {
            // ssh asks a turned-down password again: stop it at once.
            if token.cancelled() {
                let _ = child.kill().await;
                return Attempt::Failed(cancelled());
            }
            let pending = ssh.broker.pending_for(&token.token).map(|p| p.id);
            if pending != asking {
                let state = match &pending {
                    Some(prompt_id) => ConnState::NeedsYou {
                        prompt_id: prompt_id.clone(),
                    },
                    None => ConnState::Connecting,
                };
                self.with_entry(|e, m| e.set(&m.events, state)).await;
                asking = pending;
            }
            if asking.is_some() {
                // The wait for the user doesn't count.
                deadline = Instant::now() + ssh.cfg.connect_wait;
            }
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(_)) if token.cancelled() => return Attempt::Failed(cancelled()),
                // Without a master: any status but ssh's own failure is the
                // check command's, so ssh got in.
                Ok(Some(status))
                    if dir.is_none() && status.code().is_some_and(|c| c != SSH_FAILED) =>
                {
                    return Attempt::Up(Box::new(Master {
                        child: None,
                        stderr,
                        _token: token,
                    }));
                }
                Ok(Some(_)) => {
                    let text = stderr.finish().await;
                    return Attempt::Failed(RemoteError::from_ssh(&text, &self.label));
                }
                Err(e) => return Attempt::Failed(RemoteError::Io(format!("ssh: {e}"))),
            }
            if let (Some(dir), None) = (dir, &asking) {
                if ssh.master_up(&self.id, dir, &self.dest).await {
                    return Attempt::Up(Box::new(Master {
                        child: Some(child),
                        stderr,
                        _token: token,
                    }));
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let detail = stderr_tail(&stderr.text());
                return Attempt::Failed(ssh_error(ErrorKind::Timeout, &self.label, detail));
            }
            tokio::select! {
                () = sleep(POLL) => {}
                _ = child.wait() => {}
                _ = &mut self.stop => {
                    let _ = child.kill().await;
                    return Attempt::Stopped;
                }
            }
        }
    }

    /// Watches a live connection until it is stopped or idle (false) or
    /// drops (true, its state set).
    async fn supervise(&mut self, mut master: Master) -> bool {
        let ssh = Arc::clone(&self.ssh);
        let mut last_measured = Instant::now();
        loop {
            let exited = tokio::select! {
                _ = &mut self.stop => {
                    self.close(&mut master).await;
                    return false;
                }
                () = exited(&mut master.child) => true,
                () = sleep(ssh.cfg.heartbeat) => false,
            };
            let gone = if exited {
                death_state(&master.stderr.finish().await, &self.label)
            } else {
                let idle_after = ssh.cfg.idle_after;
                let looked = self.with_entry(|e, m| {
                    let idle = e.idle(idle_after);
                    if idle {
                        // Disconnected and retired before it closes: a
                        // connect meanwhile starts a link that waits for
                        // this one.
                        let _ = e.stop_link(m.next_gen(), &m.events);
                    }
                    (idle, e.wanted())
                });
                let Some((idle, wanted)) = looked.await else {
                    // The manager is gone, or another link took over.
                    self.close(&mut master).await;
                    return false;
                };
                if idle {
                    self.close(&mut master).await;
                    return false;
                }
                match self.beat(&mut master, &mut last_measured, wanted).await {
                    Ok(()) => continue,
                    Err(state) => state,
                }
            };
            self.with_entry(|e, m| e.set(&m.events, gone)).await;
            return true;
        }
    }

    /// One heartbeat. With a master: `-O check`, and every `latency_every`
    /// a timed `true`. Without one: a timed check command every
    /// `DIRECT_HEARTBEAT` while wanted. Err: the connection is gone, and
    /// the state that leaves.
    async fn beat(
        &self,
        master: &mut Master,
        last_measured: &mut Instant,
        wanted: bool,
    ) -> Result<(), ConnState> {
        let cfg = &self.ssh.cfg;
        match (cfg.control_dir.as_deref(), master.child.as_mut()) {
            (Some(dir), Some(child)) => {
                if !self.ssh.master_up(&self.id, dir, &self.dest).await {
                    let _ = child.kill().await;
                    return Err(death_state(&master.stderr.finish().await, &self.label));
                }
                if last_measured.elapsed() >= cfg.latency_every {
                    *last_measured = Instant::now();
                    // The check passed: a failed measurement isn't a drop.
                    let _ = self.measure("true").await;
                }
                Ok(())
            }
            _ if wanted && last_measured.elapsed() >= DIRECT_HEARTBEAT => {
                *last_measured = Instant::now();
                self.measure(DIRECT_CHECK).await
            }
            _ => Ok(()),
        }
    }

    /// Times `remote_cmd` and shows the round trip. Err: it failed, and the
    /// state that leaves.
    async fn measure(&self, remote_cmd: &str) -> Result<(), ConnState> {
        let started = Instant::now();
        let out = self
            .ssh
            .exec(&self.id, &self.dest, remote_cmd, None, CHECK_TIMEOUT, false)
            .await
            .map_err(|e| error_state(&e))?;
        // Another status is the command's: ssh got through.
        if out.status == SSH_FAILED {
            return Err(death_state(&out.stderr, &self.label));
        }
        let ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        self.with_entry(|e, m| {
            if let ConnState::Connected { since, .. } = &e.state {
                let state = ConnState::Connected {
                    latency_ms: Some(ms),
                    since: since.clone(),
                };
                e.set(&m.events, state);
            }
        })
        .await;
        Ok(())
    }

    /// Closes the master with `-O exit`, so ssh removes its socket; kills it
    /// if it lingers.
    async fn close(&self, master: &mut Master) {
        let Some(child) = master.child.as_mut() else {
            return;
        };
        if let Some(dir) = &self.ssh.cfg.control_dir {
            let _ = self.ssh.control(&self.id, dir, &self.dest, "exit").await;
        }
        if timeout(STOP_WAIT, child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

/// Resolves when the master exits; never without one.
async fn exited(child: &mut Option<Child>) {
    match child {
        Some(child) => {
            let _ = child.wait().await;
        }
        None => std::future::pending().await,
    }
}

/// Collects what a process writes to a pipe, keeping the last
/// [`STDERR_KEEP`] bytes.
struct Collector {
    buf: Arc<parking_lot::Mutex<Vec<u8>>>,
    task: Option<JoinHandle<()>>,
}

impl Collector {
    fn start(pipe: Option<impl AsyncRead + Unpin + Send + 'static>) -> Self {
        let buf = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let task = pipe.map(|mut pipe| {
            let buf = Arc::clone(&buf);
            tokio::spawn(async move {
                let mut chunk = [0u8; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
                    let mut buf = buf.lock();
                    buf.extend_from_slice(&chunk[..n]);
                    let excess = buf.len().saturating_sub(STDERR_KEEP);
                    buf.drain(..excess);
                }
            })
        });
        Self { buf, task }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.buf.lock()).into_owned()
    }

    /// All of it, once the pipe closed or [`STDERR_EOF_WAIT`] passed.
    async fn finish(&mut self) -> String {
        if let Some(mut task) = self.task.take() {
            if timeout(STDERR_EOF_WAIT, &mut task).await.is_err() {
                task.abort();
            }
        }
        self.text()
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// Where a connection that dropped ends: Error when ssh's stderr names a
/// failure, else Disconnected.
fn death_state(stderr: &str, label: &str) -> ConnState {
    match classify(stderr) {
        ErrorKind::Other => ConnState::Disconnected,
        kind => ConnState::Error {
            error: kind,
            message: user_message(kind, label),
            detail: stderr_tail(stderr),
        },
    }
}

fn error_state(err: &RemoteError) -> ConnState {
    match err {
        RemoteError::Ssh {
            kind,
            message,
            detail,
        } => ConnState::Error {
            error: *kind,
            message: message.clone(),
            detail: detail.clone(),
        },
        other => ConnState::Error {
            error: other.kind(),
            message: other.to_string(),
            detail: String::new(),
        },
    }
}

/// An error of `kind` the manager decides, not ssh's stderr.
fn ssh_error(kind: ErrorKind, label: &str, detail: String) -> RemoteError {
    RemoteError::Ssh {
        kind,
        message: user_message(kind, label),
        detail,
    }
}

/// ssh not starting: a missing program gets the install hint.
fn spawn_error(e: &std::io::Error, label: &str) -> RemoteError {
    if e.kind() == std::io::ErrorKind::NotFound {
        ssh_error(ErrorKind::SshMissing, label, e.to_string())
    } else {
        RemoteError::Io(format!("Couldn't start ssh: {e}"))
    }
}

/// The askpass route on the running backend. Read when ssh starts: `serve`
/// sets the variable once it has bound its port.
fn askpass_url() -> String {
    let base =
        std::env::var("FLEETIFY_BACKEND_URL").unwrap_or_else(|_| "http://127.0.0.1:8765".into());
    format!("{}{ASKPASS_ROUTE}", base.trim_end_matches('/'))
}

/// The socket an `-O check` found dead ("Connection refused": nothing
/// listens on it), if it lies in `dir`.
fn stale_socket(stderr: &str, dir: &Path) -> Option<PathBuf> {
    stderr.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Control socket connect(")?;
        let path = PathBuf::from(rest.strip_suffix("): Connection refused")?);
        (path.parent() == Some(dir)).then_some(path)
    })
}

/// Creates `dir` (mode 0700) when missing. An existing one must be a
/// directory of this user that nobody else can open: the `/tmp` fallback
/// lies in a shared directory.
#[cfg(unix)]
fn ensure_private_dir(dir: &Path) -> Result<(), RemoteError> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let shown = dir.display();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| RemoteError::Io(format!("Couldn't create {shown}: {e}")))?;
    // SAFETY: getuid has no preconditions and can't fail.
    let uid = unsafe { libc::getuid() };
    // Not followed: a link planted in /tmp doesn't pass.
    let private = std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0);
    if private {
        Ok(())
    } else {
        Err(RemoteError::Io(format!(
            "Fleetify won't keep ssh connections in {shown}: the folder must be yours and private (chmod 700)."
        )))
    }
}

#[cfg(not(unix))]
fn ensure_private_dir(dir: &Path) -> Result<(), RemoteError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| RemoteError::Io(format!("Couldn't create {}: {e}", dir.display())))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::services::remote::errors::ErrorKind;
    use crate::services::remote::model::{ConnKind, DefaultMode, Policy};
    use crate::services::remote::prompts::{PromptKind, PromptRequest};
    use crate::services::remote::testing::{bridge_fake_askpass, fake_ssh, master_pid, FakeSsh};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use tokio::time::{timeout, Instant};

    /// Longest a test waits for one step.
    const WAIT: Duration = Duration::from_secs(10);

    /// A saved manual connection to `ubuntu@<host>`; the host picks the
    /// fake's scenario.
    fn conn(host: &str) -> RemoteConnection {
        RemoteConnection {
            id: format!("c-{host}"),
            user_id: None,
            name: host.into(),
            kind: ConnKind::Ssh,
            ssh_alias: None,
            host: Some(host.into()),
            user: Some("ubuntu".into()),
            port: None,
            identity_file: None,
            default_path: None,
            default_mode: DefaultMode::Run,
            policy: Policy::Ask,
            forward_api_keys: false,
            created_at: "t0".into(),
            updated_at: "t0".into(),
        }
    }

    struct Rig {
        fake: FakeSsh,
        /// The control directory, which the manager creates.
        ctl: PathBuf,
        cfg_heartbeat: Duration,
        mgr: Arc<RemoteManager>,
        events: broadcast::Receiver<RemoteEvent>,
    }

    /// A manager on a fake ssh whose questions go through its broker.
    fn rig(tweak: impl FnOnce(&mut RemoteManagerConfig)) -> Rig {
        let fake = fake_ssh();
        let ctl = fake.dir().join("ctl");
        let mut cfg = RemoteManagerConfig::for_tests();
        cfg.ssh_program = fake.program.clone();
        cfg.askpass_program = Some(fake.askpass.clone());
        cfg.control_dir = Some(ctl.clone());
        tweak(&mut cfg);
        let cfg_heartbeat = cfg.heartbeat;
        let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let mgr = RemoteManager::new(pool, cfg);
        let events = mgr.subscribe();
        bridge_fake_askpass(mgr.broker_arc(), &fake);
        Rig {
            fake,
            ctl,
            cfg_heartbeat,
            mgr,
            events,
        }
    }

    async fn next_event(events: &mut broadcast::Receiver<RemoteEvent>) -> RemoteEvent {
        timeout(WAIT, events.recv())
            .await
            .expect("an event in time")
            .expect("the event channel")
    }

    /// The first state change that matches `want`.
    async fn state_where(
        events: &mut broadcast::Receiver<RemoteEvent>,
        want: impl Fn(&ConnState) -> bool,
    ) -> ConnState {
        loop {
            if let RemoteEvent::State { state, .. } = next_event(events).await {
                if want(&state) {
                    return state;
                }
            }
        }
    }

    async fn next_state(events: &mut broadcast::Receiver<RemoteEvent>) -> ConnState {
        state_where(events, |_| true).await
    }

    async fn next_prompt(events: &mut broadcast::Receiver<RemoteEvent>) -> PromptRequest {
        loop {
            if let RemoteEvent::Prompt { prompt } = next_event(events).await {
                return prompt;
            }
        }
    }

    /// The state's `kind`, as the UI gets it.
    fn kind(state: &ConnState) -> String {
        serde_json::to_value(state).unwrap()["kind"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Whether a master process of `fake` runs. Not the pidfile: a killed
    /// master leaves its pidfile behind.
    fn master_running(fake: &FakeSsh) -> bool {
        let pattern = format!("{} .*ControlMaster=yes", fake.program.display());
        fleetify_core::process::command("pgrep")
            .args(["-f", &pattern])
            .output()
            .expect("pgrep runs")
            .status
            .success()
    }

    fn masters_started(fake: &FakeSsh) -> usize {
        fake.calls()
            .iter()
            .filter(|l| l.contains("ControlMaster=yes"))
            .count()
    }

    #[tokio::test]
    async fn connecting_to_a_good_server_reaches_connected_through_connecting() {
        let mut r = rig(|_| {});
        r.mgr.connect(&conn("ok.test"), true).await.unwrap();
        assert_eq!(kind(&next_state(&mut r.events).await), "connecting");
        let state = next_state(&mut r.events).await;
        assert!(
            matches!(
                state,
                ConnState::Connected {
                    latency_ms: None,
                    ..
                }
            ),
            "{state:?}"
        );
        assert!(master_pid(&r.ctl).is_some());
        let mode = std::fs::metadata(&r.ctl).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "the control directory is private");
        assert_eq!(
            r.mgr.snapshot().await,
            vec![("c-ok.test".to_owned(), state)]
        );
    }

    #[tokio::test]
    async fn auth_failures_end_in_an_explained_error() {
        let r = rig(|_| {});
        let c = conn("authfail.test");
        let err = r.mgr.connect(&c, true).await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AuthFailed);
        match r.mgr.state(&c.id).await {
            ConnState::Error {
                error,
                message,
                detail,
            } => {
                assert_eq!(error, ErrorKind::AuthFailed);
                assert!(message.contains("authfail.test"), "{message}");
                assert!(detail.contains("Permission denied"), "{detail}");
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    /// Starts connecting to `host` and waits for its question: the
    /// question and the connect.
    async fn connect_until_asked(
        r: &mut Rig,
        host: &str,
    ) -> (
        PromptRequest,
        tokio::task::JoinHandle<Result<(), RemoteError>>,
    ) {
        let (mgr, c) = (Arc::clone(&r.mgr), conn(host));
        let connect = tokio::spawn(async move { mgr.connect(&c, true).await });
        let prompt = next_prompt(&mut r.events).await;
        assert_eq!(prompt.kind, PromptKind::Password);
        assert!(prompt.interactive);
        let id = prompt.id.clone();
        state_where(
            &mut r.events,
            |s| matches!(s, ConnState::NeedsYou { prompt_id } if *prompt_id == id),
        )
        .await;
        assert_eq!(
            r.mgr.state(&conn(host).id).await,
            ConnState::NeedsYou {
                prompt_id: prompt.id.clone()
            }
        );
        (prompt, connect)
    }

    #[tokio::test]
    async fn a_password_prompt_waits_for_the_user_and_succeeds() {
        let connect_wait = Duration::from_secs(1);
        let mut r = rig(|cfg| cfg.connect_wait = connect_wait);
        let (prompt, connect) = connect_until_asked(&mut r, "needpass.test").await;
        // The user takes longer than a connect may: the wait doesn't count.
        tokio::time::sleep(connect_wait * 3 / 2).await;
        assert!(!connect.is_finished(), "the connect gave up on the user");
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        timeout(WAIT, connect).await.unwrap().unwrap().unwrap();
        let state = r.mgr.state("c-needpass.test").await;
        assert_eq!(kind(&state), "connected", "{state:?}");
    }

    #[tokio::test]
    async fn cancelling_the_password_prompt_ends_in_cancelled() {
        let mut r = rig(|_| {});
        let (prompt, connect) = connect_until_asked(&mut r, "needpass.test").await;
        assert!(r.mgr.broker().answer(&prompt.id, None));
        let err = timeout(WAIT, connect).await.unwrap().unwrap().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cancelled);
        let state = r.mgr.state("c-needpass.test").await;
        assert!(
            matches!(
                state,
                ConnState::Error {
                    error: ErrorKind::Cancelled,
                    ..
                }
            ),
            "{state:?}"
        );
        assert!(!master_running(&r.fake), "the master was left running");
    }

    #[tokio::test]
    async fn concurrent_connects_share_one_master() {
        let r = rig(|_| {});
        let c = conn("ok.test");
        let (a, b, d) = tokio::join!(
            r.mgr.connect(&c, true),
            r.mgr.lease(&c, true),
            r.mgr.connect(&c, false)
        );
        a.unwrap();
        assert_eq!(b.unwrap().connection_id(), c.id);
        d.unwrap();
        assert_eq!(masters_started(&r.fake), 1, "{:?}", r.fake.calls());
    }

    #[tokio::test]
    async fn a_dead_master_is_noticed_and_a_wanted_connection_reconnects() {
        let mut r = rig(|_| {});
        let c = conn("ok.test");
        r.mgr.connect(&c, true).await.unwrap();
        let pid = master_pid(&r.ctl).unwrap();
        // SAFETY: `kill` takes plain integers; `pid` is the fake master.
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) }, 0);

        let noticed = timeout(
            r.cfg_heartbeat * 2,
            state_where(&mut r.events, |s| *s == ConnState::Disconnected),
        )
        .await;
        assert!(noticed.is_ok(), "the death went unnoticed");
        assert_eq!(kind(&next_state(&mut r.events).await), "connecting");
        assert_eq!(kind(&next_state(&mut r.events).await), "connected");
        assert_eq!(masters_started(&r.fake), 2, "{:?}", r.fake.calls());
        assert_ne!(master_pid(&r.ctl), Some(pid));
    }

    #[tokio::test]
    async fn an_unwanted_idle_connection_is_closed() {
        let idle = Duration::from_millis(300);
        let mut r = rig(|cfg| cfg.idle_after = idle);
        let c = conn("ok.test");
        let lease = r.mgr.lease(&c, true).await.unwrap();
        // In use, it stays however long it sits.
        tokio::time::sleep(idle + r.cfg_heartbeat * 2).await;
        assert_eq!(kind(&r.mgr.state(&c.id).await), "connected");

        drop(lease);
        let started = Instant::now();
        state_where(&mut r.events, |s| *s == ConnState::Disconnected).await;
        assert!(started.elapsed() >= idle);
        // Announced as it starts closing.
        while master_running(&r.fake) {
            assert!(started.elapsed() < WAIT, "the master was left running");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            r.fake.calls().iter().any(|l| l.contains(" -O exit ")),
            "{:?}",
            r.fake.calls()
        );
    }

    #[tokio::test]
    async fn run_goes_through_the_master_and_feeds_stdin() {
        let r = rig(|_| {});
        let lease = r.mgr.lease(&conn("ok.test"), true).await.unwrap();
        let five = Duration::from_secs(5);
        let script = b"echo $((1+2))".to_vec();
        let out = r
            .mgr
            .run(&lease, "sh -s", Some(script), five)
            .await
            .unwrap();
        assert_eq!((out.status, out.stdout.as_slice()), (0, &b"3\n"[..]));
        let calls = r.fake.calls();
        let line = calls.iter().find(|l| l.ends_with(" -- sh -s")).unwrap();
        assert!(line.contains("ControlMaster=no"), "{line}");

        // A failing command is its own business, not a connection error.
        let out = r.mgr.run(&lease, "echo no >&2; exit 3", None, five).await;
        let out = out.unwrap();
        assert_eq!((out.status, out.stderr.as_str()), (3, "no\n"));
        // `exec`: the fake runs the command itself, so killing ssh kills it.
        let slow = r
            .mgr
            .run(&lease, "exec sleep 5", None, Duration::from_millis(200));
        assert!(matches!(slow.await, Err(RemoteError::Timeout(_))));
    }

    #[tokio::test]
    async fn a_missing_ssh_program_says_so() {
        let r = rig(|cfg| cfg.ssh_program = "/nonexistent/ssh".into());
        let c = conn("ok.test");
        let err = r.mgr.connect(&c, true).await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::SshMissing);
        let state = r.mgr.state(&c.id).await;
        assert!(
            matches!(
                state,
                ConnState::Error {
                    error: ErrorKind::SshMissing,
                    ..
                }
            ),
            "{state:?}"
        );
    }

    #[tokio::test]
    async fn a_control_directory_others_can_open_is_refused() {
        let r = rig(|_| {});
        std::fs::create_dir(&r.ctl).unwrap();
        std::fs::set_permissions(&r.ctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = r.mgr.connect(&conn("ok.test"), true).await.unwrap_err();
        assert!(err.to_string().contains("private"), "{err}");
        assert_eq!(masters_started(&r.fake), 0);
    }

    #[tokio::test]
    async fn without_a_control_directory_each_call_connects_by_itself() {
        // How Windows works: no master.
        let r = rig(|cfg| cfg.control_dir = None);
        let c = conn("ok.test");
        let lease = r.mgr.lease(&c, true).await.unwrap();
        assert_eq!(kind(&r.mgr.state(&c.id).await), "connected");
        let out = r.mgr.run(&lease, "echo hi", None, WAIT).await.unwrap();
        assert_eq!(out.stdout, b"hi\n");
        let calls = r.fake.calls();
        assert!(calls[0].ends_with(" -- echo fleetify-ok"), "{calls:?}");
        assert!(!calls.iter().any(|l| l.contains("Control")), "{calls:?}");
    }

    #[tokio::test]
    async fn without_a_master_only_ssh_failing_fails_the_connect() {
        let r = rig(|cfg| cfg.control_dir = None);
        // ssh got in; the command failed (as cmd.exe fails a POSIX one).
        let c = conn("cmdfails.test");
        r.mgr.connect(&c, true).await.unwrap();
        assert_eq!(kind(&r.mgr.state(&c.id).await), "connected");
        // ssh itself failing (exit 255) does.
        let err = r.mgr.connect(&conn("authfail.test"), true).await;
        assert_eq!(err.unwrap_err().kind(), ErrorKind::AuthFailed);
    }

    #[tokio::test]
    async fn disconnecting_closes_the_master() {
        let mut r = rig(|_| {});
        let c = conn("ok.test");
        r.mgr.connect(&c, true).await.unwrap();
        r.mgr.disconnect(&c.id).await;
        assert_eq!(r.mgr.state(&c.id).await, ConnState::Disconnected);
        assert!(!master_running(&r.fake), "the master was left running");
        state_where(&mut r.events, |s| *s == ConnState::Disconnected).await;
        r.mgr.forget(&c.id).await;
        assert!(r.mgr.snapshot().await.is_empty());
    }

    #[tokio::test]
    async fn connecting_again_after_forget_waits_for_the_old_master() {
        let mut r = rig(|_| {});
        // `slowexit`: the old master takes a second to leave its socket.
        let c = conn("slowexit.test");
        r.mgr.connect(&c, true).await.unwrap();
        // Edited (same socket) and used again at once.
        let (_, again) = tokio::join!(r.mgr.forget(&c.id), r.mgr.connect(&c, true));
        again.unwrap();
        state_where(&mut r.events, |s| *s == ConnState::Disconnected).await;
        state_where(&mut r.events, |s| kind(s) == "connected").await;
        let dropped = timeout(
            Duration::from_millis(500),
            state_where(&mut r.events, |s| *s == ConnState::Disconnected),
        );
        assert!(dropped.await.is_err(), "the old link closed the new master");
        assert!(master_running(&r.fake));
        let calls = r.fake.calls();
        let exit = calls.iter().position(|l| l.contains(" -O exit "));
        let second = calls
            .iter()
            .enumerate()
            .filter(|(_, l)| l.contains("ControlMaster=yes"))
            .nth(1)
            .map(|(i, _)| i);
        assert!(
            matches!((exit, second), (Some(exit), Some(second)) if exit < second),
            "two masters overlapped: {calls:?}"
        );
    }

    #[tokio::test]
    async fn a_lease_taken_while_an_idle_connection_closes_gets_a_new_one() {
        let r = rig(|cfg| cfg.idle_after = Duration::from_millis(300));
        let c = conn("slowexit.test");
        drop(r.mgr.lease(&c, true).await.unwrap());
        // The reaper's `-O exit` started; the master lives a second more.
        let started = Instant::now();
        while !r.fake.calls().iter().any(|l| l.contains(" -O exit ")) {
            assert!(started.elapsed() < WAIT, "the idle connection stayed open");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let lease = r.mgr.lease(&c, true).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let state = r.mgr.state(&c.id).await;
        assert_eq!(kind(&state), "connected", "{state:?}");
        assert!(master_running(&r.fake), "the lease has no master");
        assert_eq!(masters_started(&r.fake), 2, "{:?}", r.fake.calls());
        drop(lease);
    }

    #[test]
    fn only_a_refused_socket_in_the_control_directory_is_stale() {
        let dir = Path::new("/tmp/fleetify-1000");
        let refused = "Control socket connect(/tmp/fleetify-1000/0a1b): Connection refused\n";
        assert_eq!(
            stale_socket(refused, dir),
            Some(PathBuf::from("/tmp/fleetify-1000/0a1b"))
        );
        let missing = "Control socket connect(/tmp/fleetify-1000/0a1b): No such file or directory";
        assert_eq!(stale_socket(missing, dir), None);
        let elsewhere = "Control socket connect(/home/me/.ssh/0a1b): Connection refused";
        assert_eq!(stale_socket(elsewhere, dir), None);
    }
}
