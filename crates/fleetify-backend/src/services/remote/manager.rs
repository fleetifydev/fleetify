//! The connection manager: one live connection per saved server. On macOS
//! and Linux that is an OpenSSH master (`ControlMaster`) every command rides;
//! without a control directory (Windows, whose ssh has no masters) each
//! command connects by itself and "connected" means the last try got through.
//! There an agent's reverse forward is an `ssh -N -R` of the connection's own
//! ([`RemoteManager::forward_remote`]), and a key passphrase the user types is
//! kept in memory until the connection ends ([`PromptBroker::forget_answers`]).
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
//!
//! After each connect the link probes the server ([`super::probe`]) beside
//! the connection; the manager keeps each connection's last probe and
//! announces it as [`RemoteEvent::Probe`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt, Shared};
use sqlx::SqlitePool;
use tokio::sync::{broadcast, oneshot, watch, Mutex};
use tokio::time::Instant;

use super::errors::{stderr_tail, ErrorKind, RemoteError};
use super::link::Link;
use super::model::RemoteConnection;
use super::probe::{probe_agents, run_check, run_probe, run_probe_asking, ProbeResult, TurnCheck};
use super::prompts::{PromptBroker, TokenGuard};
use super::ssh_cmd::{common_options, no_master_options, SshDest};
use super::ssh_proc::{ssh_error, Ssh, CHECK_TIMEOUT, SSH_FAILED};
use super::state::{ConnState, RemoteEvent};

const EVENT_CAPACITY: usize = 256;

/// The app's manager, for code with no `AppState`
/// ([`RemoteManager::global`]). Held weakly: dropping the manager still
/// stops its links.
static GLOBAL: std::sync::OnceLock<Weak<RemoteManager>> = std::sync::OnceLock::new();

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
    /// How often a connection without a master is tried while it is
    /// wanted.
    pub direct_every: Duration,
    /// How long a connection nobody wants stays open.
    pub idle_after: Duration,
    /// How long a connect may take, not counting time a question waits for
    /// the user.
    pub connect_wait: Duration,
    /// How long a probe may take; for the dialog's test, not counting time a
    /// question waits for the user.
    pub probe_wait: Duration,
    /// How long one of ssh's questions waits for the user before it counts
    /// as cancelled. At most [`PROMPT_TIMEOUT`](super::prompts::PROMPT_TIMEOUT):
    /// the askpass program gives up a little after that.
    pub prompt_timeout: Duration,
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
            direct_every: Duration::from_secs(60),
            idle_after: Duration::from_secs(10 * 60),
            connect_wait: Duration::from_secs(20),
            probe_wait: Duration::from_secs(30),
            prompt_timeout: super::prompts::PROMPT_TIMEOUT,
        }
    }

    /// A manager that never runs ssh unless a test points it at a fake, with
    /// short timings. Also for a dependent crate's tests (`test-util`),
    /// whose `test_support::app_state` builds one.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests() -> Self {
        Self {
            ssh_program: "ssh-not-used".into(),
            askpass_program: None,
            control_dir: None,
            home: "/nonexistent-home".into(),
            heartbeat: Duration::from_millis(500),
            latency_every: Duration::from_secs(1),
            direct_every: Duration::from_secs(1),
            idle_after: Duration::from_secs(60),
            connect_wait: Duration::from_secs(10),
            probe_wait: Duration::from_secs(10),
            prompt_timeout: super::prompts::PROMPT_TIMEOUT,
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

impl CmdOutput {
    /// Whether ssh itself failed (exit 255: it couldn't connect or sign
    /// in), so the remote command never ran.
    pub fn ssh_failed(&self) -> bool {
        self.status == SSH_FAILED
    }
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

    /// How the server is named to the user ([`SshDest::label`]).
    pub fn dest_label(&self) -> String {
        self.dest.label()
    }

    /// Another use of the same connection, asking nothing: for work that
    /// outlives this lease, such as stopping a command it started.
    pub(super) fn another(&self) -> Lease {
        self.usage.leases.fetch_add(1, Ordering::SeqCst);
        self.usage.touch();
        Lease {
            id: self.id.clone(),
            dest: self.dest.clone(),
            interactive: false,
            usage: Arc::clone(&self.usage),
        }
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
pub(super) type Outcome = Option<Result<(), RemoteError>>;
/// Resolves once a link's task has ended.
pub(super) type Done = Shared<BoxFuture<'static, ()>>;

pub(super) struct Entry {
    id: String,
    /// Whose saved server it is (`RemoteConnection::user_id`): a sign-out
    /// closes the connections of the account that signed out.
    owner: Option<String>,
    /// Where the connection goes. A connect or lease for another
    /// destination finds the server changed and starts over.
    dest: SshDest,
    pub(super) state: ConnState,
    /// Connected by the user: wanted until they disconnect.
    pinned: bool,
    usage: Arc<Usage>,
    /// Which link may change this entry: a fresh generation whenever one
    /// starts or stops, unique in the manager, so a link from before a
    /// `forget` can't pass for a later one.
    pub(super) gen: u64,
    /// The connect under way, whose outcome every caller awaits.
    pub(super) attempt: Option<watch::Receiver<Outcome>>,
    /// Dropping it stops the current link, which closes its master.
    stop: Option<oneshot::Sender<()>>,
    done: Option<Done>,
    /// The last probe, kept while disconnected, until a `forget`.
    probe: Option<ProbeResult>,
    /// The reverse forward open on the current master, `(local port,
    /// remote port)`: it lives as long as that master, and the link clears
    /// it when the master ends.
    pub(super) forward: Option<(u16, u16)>,
    /// Without masters (Windows): the ssh that holds the reverse forward,
    /// until the connection ends or it dies.
    tunnel: Option<DirectTunnel>,
    /// Where the connection's key passphrases are kept without a master,
    /// wiped when it ends.
    broker: Arc<PromptBroker>,
}

/// The reverse forward of a connection without a master: an `ssh -N -R`
/// of its own ([`Ssh::tunnel_command`]), killed when dropped.
struct DirectTunnel {
    child: tokio::process::Child,
    /// Its askpass token, kept as long as the ssh.
    _token: TokenGuard,
    local: u16,
    remote: u16,
}

impl DirectTunnel {
    /// Whether its ssh still runs, forwarding `local_port`.
    fn serves(&mut self, local_port: u16) -> bool {
        self.local == local_port && matches!(self.child.try_wait(), Ok(None))
    }
}

impl Entry {
    fn new(id: &str, owner: Option<String>, dest: SshDest, broker: Arc<PromptBroker>) -> Self {
        Self {
            id: id.to_owned(),
            owner,
            dest,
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
            probe: None,
            forward: None,
            tunnel: None,
            broker,
        }
    }

    /// Moves to `state`, announcing it if it changed. A new kind of state
    /// (or of failure) is logged by the connection's id alone: the name,
    /// host, user and paths stay out of the log.
    pub(super) fn set(&mut self, events: &broadcast::Sender<RemoteEvent>, state: ConnState) {
        if self.state != state {
            let key = |s: &ConnState| (s.kind_name(), s.error_kind());
            if key(&self.state) != key(&state) {
                match state.error_kind() {
                    Some(error) => tracing::info!(
                        connection = %self.id,
                        state = %state.kind_name(),
                        error = %error.as_str(),
                        "remote: connection state changed"
                    ),
                    None => tracing::info!(
                        connection = %self.id,
                        state = %state.kind_name(),
                        "remote: connection state changed"
                    ),
                }
            }
            self.state = state.clone();
            let _ = events.send(RemoteEvent::State {
                id: self.id.clone(),
                state,
            });
        }
    }

    /// Keeps `probe` as the last one and announces it.
    fn set_probe(&mut self, events: &broadcast::Sender<RemoteEvent>, probe: ProbeResult) {
        self.probe = Some(probe.clone());
        let _ = events.send(RemoteEvent::Probe {
            id: self.id.clone(),
            probe,
        });
    }

    pub(super) fn wanted(&self) -> bool {
        self.pinned || self.usage.in_use()
    }

    pub(super) fn idle(&self, after: Duration) -> bool {
        !self.wanted() && self.usage.last_use.lock().elapsed() >= after
    }

    /// Stops the link (`gen`: a fresh generation) and marks the connection
    /// disconnected. What resolves once the link's task is over.
    pub(super) fn stop_link(
        &mut self,
        gen: u64,
        events: &broadcast::Sender<RemoteEvent>,
    ) -> Option<Done> {
        let done = self.retire(gen);
        self.set(events, ConnState::Disconnected);
        done
    }

    /// [`stop_link`](Self::stop_link) without a word: for an entry that is
    /// going away with its server, whose id the UI no longer shows.
    fn retire(&mut self, gen: u64) -> Option<Done> {
        self.gen = gen;
        self.stop = None;
        self.attempt = None;
        self.forward = None;
        self.tunnel = None;
        self.broker.forget_answers(&self.id);
        self.done.clone()
    }
}

/// The dialog tests under way: temporary id → owner.
type TestOwners = parking_lot::Mutex<HashMap<String, Option<String>>>;

/// A dialog test's entry in [`RemoteManager::test_owner`]'s list, taken
/// out when the test ends or is dropped.
struct RunningTest<'a> {
    tests: &'a TestOwners,
    id: String,
}

impl<'a> RunningTest<'a> {
    fn start(tests: &'a TestOwners, id: &str, owner: Option<String>) -> Self {
        tests.lock().insert(id.to_owned(), owner);
        Self {
            tests,
            id: id.to_owned(),
        }
    }
}

impl Drop for RunningTest<'_> {
    fn drop(&mut self) {
        self.tests.lock().remove(&self.id);
    }
}

/// Keeps one connection per saved server. See the module docs.
pub struct RemoteManager {
    ssh: Arc<Ssh>,
    pub(super) events: broadcast::Sender<RemoteEvent>,
    pub(super) entries: Mutex<HashMap<String, Entry>>,
    /// The last generation handed out.
    gens: AtomicU64,
    /// Links of forgotten connections, by id, until they end: the next link
    /// for that id waits for its predecessor to close its master.
    closing: parking_lot::Mutex<HashMap<String, Done>>,
    /// The dialog tests under way, by their temporary id: the owner of the
    /// connection each one tests.
    tests: TestOwners,
    /// Saved servers deleted since the app started. A connect or lease that
    /// read the row before its delete finds the id here and starts nothing.
    /// Ids are never reused, so these only add up to the deletes made.
    deleted: parking_lot::Mutex<HashSet<String>>,
}

impl RemoteManager {
    /// `_pool`: the app's database, which nothing here reads yet.
    pub fn new(_pool: SqlitePool, cfg: RemoteManagerConfig) -> Arc<Self> {
        #[cfg(unix)]
        if let Some(dir) = &cfg.control_dir {
            super::masters::sweep(&cfg.ssh_program, dir);
        }
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let broker = Arc::new(PromptBroker::with_timeout(
            events.clone(),
            cfg.prompt_timeout,
        ));
        Arc::new(Self {
            ssh: Arc::new(Ssh::new(cfg, broker)),
            events,
            entries: Mutex::default(),
            gens: AtomicU64::new(0),
            closing: parking_lot::Mutex::default(),
            tests: TestOwners::default(),
            deleted: parking_lot::Mutex::default(),
        })
    }

    /// The user's home, where their `~/.ssh/config` is.
    pub fn home(&self) -> &Path {
        &self.ssh.cfg.home
    }

    pub(super) fn next_gen(&self) -> u64 {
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

    /// The connections the manager keeps that aren't `user_id`'s, by id:
    /// every one of them when `user_id` is none. A sign-out, or another
    /// account's sign-in, closes these.
    pub async fn connections_not_of(&self, user_id: Option<&str>) -> Vec<String> {
        let entries = self.entries.lock().await;
        entries
            .values()
            .filter(|e| user_id.is_none() || e.owner.as_deref() != user_id)
            .map(|e| e.id.clone())
            .collect()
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
            self.refuse_deleted(conn)?;
            Arc::clone(&self.entry_for(&mut entries, conn).usage)
        };
        // Taken first: the connection is wanted while it connects, and the
        // use is returned if connecting fails.
        let lease = Lease::new(conn, interactive, usage);
        self.ensure(conn, interactive).await?;
        // Forgotten meanwhile (its destination changed): what connected is
        // a new entry, which this lease doesn't hold open.
        let entries = self.entries.lock().await;
        let held = entries
            .get(&conn.id)
            .is_some_and(|e| Arc::ptr_eq(&e.usage, &lease.usage));
        drop(entries);
        if !held {
            let label = lease.dest_label();
            return Err(ssh_error(ErrorKind::Cancelled, &label, String::new()));
        }
        Ok(lease)
    }

    /// A lease on connection `id` while it is connected, asking nothing;
    /// none otherwise. For work on a connection that just came up, such as
    /// stopping what ran on it before it dropped ([`super::run`]), and for
    /// the Files and Git panels ([`super::workspace`]), which never connect.
    pub(crate) async fn lease_connected(&self, id: &str) -> Option<Lease> {
        let entries = self.entries.lock().await;
        let entry = entries
            .get(id)
            .filter(|e| matches!(e.state, ConnState::Connected { .. }))?;
        let usage = Arc::clone(&entry.usage);
        usage.leases.fetch_add(1, Ordering::SeqCst);
        usage.touch();
        Some(Lease {
            id: id.to_owned(),
            dest: entry.dest.clone(),
            interactive: false,
            usage,
        })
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

    /// [`run`](Self::run) asking nothing (`BatchMode=yes`): for work
    /// nobody waits on, such as stopping a command that was dropped.
    pub(super) async fn run_quiet(
        &self,
        lease: &Lease,
        remote_cmd: &str,
        stdin: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<CmdOutput, RemoteError> {
        let (id, dest) = (&lease.id, &lease.dest);
        self.ssh
            .batch()
            .exec(id, dest, remote_cmd, stdin, timeout, false)
            .await
    }

    /// Starts `remote_cmd` on the lease's server (through its master when
    /// there is one) and hands back its ssh, killed when dropped, with
    /// stdin, stdout and stderr piped. It asks nothing: a connect that
    /// needs the user happens in [`lease`](Self::lease).
    pub async fn spawn(
        &self,
        lease: &Lease,
        remote_cmd: &str,
    ) -> Result<tokio::process::Child, RemoteError> {
        self.ssh.spawn(&lease.id, &lease.dest, remote_cmd)
    }

    /// Probes the lease's server and keeps the result as the connection's
    /// last probe, announced as [`RemoteEvent::Probe`]. A failed probe
    /// leaves the last one.
    pub async fn probe(&self, lease: &Lease) -> Result<ProbeResult, RemoteError> {
        let result = run_probe(&self.ssh, &lease.id, &lease.dest, lease.interactive).await?;
        let mut entries = self.entries.lock().await;
        // Not once the connection was forgotten: an entry under its id now
        // is a new destination's.
        let entry = entries
            .get_mut(&lease.id)
            .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage));
        if let Some(entry) = entry {
            entry.set_probe(&self.events, result.clone());
        }
        Ok(result)
    }

    /// The quick check before a turn on the lease's server ([`TurnCheck`]):
    /// the server, agent `provider_id` (none for an agent without a CLI)
    /// and whether `workdir` exists. It asks nothing: the lease connected
    /// already. What it learns of the agent goes into the last probe,
    /// announced as [`RemoteEvent::Probe`].
    pub async fn check(
        &self,
        lease: &Lease,
        provider_id: Option<&str>,
        workdir: &str,
    ) -> Result<TurnCheck, RemoteError> {
        let agent = provider_id.and_then(|id| probe_agents().into_iter().find(|(p, _)| *p == id));
        let hint = self.last_probe(&lease.id).await.map(|p| p.platform);
        let check = run_check(&self.ssh, &lease.id, &lease.dest, agent, workdir, hint).await?;
        if let Some(found) = &check.agent {
            let mut entries = self.entries.lock().await;
            // Not once the connection was forgotten, as in `probe`.
            let entry = entries
                .get_mut(&lease.id)
                .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage));
            if let Some(entry) = entry {
                if let Some(mut probe) = entry.probe.clone() {
                    match probe
                        .agents
                        .iter_mut()
                        .find(|a| a.provider_id == found.provider_id)
                    {
                        Some(slot) => *slot = found.clone(),
                        None => probe.agents.push(found.clone()),
                    }
                    probe.login_noise = check.login_noise;
                    if let (Some(kept), Some(now)) = (&mut probe.windows, &check.windows) {
                        kept.launch.retain(|l| l.provider_id != found.provider_id);
                        kept.launch.extend(
                            now.launch
                                .iter()
                                .find(|l| l.provider_id == found.provider_id)
                                .cloned(),
                        );
                    }
                    entry.set_probe(&self.events, probe);
                }
            }
        }
        Ok(check)
    }

    /// The ssh that runs an agent's `remote_cmd` on the lease's server,
    /// through its master, with stdin, stdout and stderr piped, killed
    /// when dropped. It asks nothing.
    pub fn agent_command(&self, lease: &Lease, remote_cmd: &str) -> tokio::process::Command {
        self.ssh.agent_command(&lease.id, &lease.dest, remote_cmd)
    }

    /// A reverse forward on the lease's master from a port sshd picks on
    /// the server's loopback to `local_port` on this machine's: the port on
    /// the server. One per master, reused while it lives. Without masters
    /// (Windows) an ssh of its own holds it ([`forward_direct`](Self::forward_direct)).
    /// A server that refuses forwarding fails with ssh's words.
    pub async fn forward_remote(&self, lease: &Lease, local_port: u16) -> Result<u16, RemoteError> {
        let Some(sock) = self.ssh.socket(&lease.id, &lease.dest) else {
            return self.forward_direct(lease, local_port).await;
        };
        // When this entry's master came up: a later one holds no forward
        // opened on it.
        let up_since = |e: &Entry| match &e.state {
            ConnState::Connected { since, .. } => Some(since.clone()),
            _ => None,
        };
        let opened_on = {
            let entries = self.entries.lock().await;
            let entry = entries
                .get(&lease.id)
                .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage));
            let since = entry.and_then(up_since);
            let open = entry.filter(|_| since.is_some()).and_then(|e| e.forward);
            if let Some((local, remote)) = open {
                if local == local_port {
                    return Ok(remote);
                }
            }
            since
        };
        let spec = format!("127.0.0.1:0:127.0.0.1:{local_port}");
        let out = self
            .ssh
            .control_with(
                &lease.id,
                &sock,
                &lease.dest,
                "forward",
                &["-R".to_string(), spec],
            )
            .await
            .ok_or_else(|| {
                RemoteError::Io(format!(
                    "Couldn't open a port forward to {}.",
                    lease.dest.label()
                ))
            })?;
        if !out.status.success() {
            return Err(RemoteError::Io(stderr_tail(&String::from_utf8_lossy(
                &out.stderr,
            ))));
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let remote = stdout
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|line| line.parse::<u16>().ok())
            .filter(|port| *port != 0)
            .ok_or_else(|| {
                RemoteError::Io(format!(
                    "{} didn't say which port it forwards.",
                    lease.dest.label()
                ))
            })?;
        let mut entries = self.entries.lock().await;
        if let Some(entry) = entries
            .get_mut(&lease.id)
            .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage))
            .filter(|e| opened_on.is_some() && up_since(e) == opened_on)
        {
            entry.forward = Some((local_port, remote));
        }
        Ok(remote)
    }

    /// [`forward_remote`](Self::forward_remote) without a master: an
    /// `ssh -N -R` of the connection's own, kept while the connection lives
    /// and reused while it runs. ssh says which port the server picked on
    /// its stderr, which is read until then and drained after, so ssh never
    /// blocks on it. Two runs that open one at once share whichever is kept
    /// first; the other ssh is dropped.
    async fn forward_direct(&self, lease: &Lease, local_port: u16) -> Result<u16, RemoteError> {
        let label = lease.dest.label();
        let closed = || RemoteError::Io(format!("The connection to {label} closed."));
        // The link it opens under: a disconnect retires it.
        let gen = {
            let mut entries = self.entries.lock().await;
            let entry = entries
                .get_mut(&lease.id)
                .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage))
                .filter(|e| !matches!(e.state, ConnState::Disconnected))
                .ok_or_else(closed)?;
            if matches!(entry.state, ConnState::Connected { .. }) {
                if let Some(tunnel) = entry.tunnel.as_mut() {
                    if tunnel.serves(local_port) {
                        return Ok(tunnel.remote);
                    }
                }
                entry.tunnel = None;
            }
            entry.gen
        };
        let (mut cmd, token) = self.ssh.tunnel_command(&lease.id, &lease.dest, local_port);
        let mut child = cmd
            .spawn()
            .map_err(|e| RemoteError::Io(format!("Couldn't start ssh for {label}: {e}")))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RemoteError::Io(format!("Couldn't read ssh's output for {label}.")))?;
        // A passphrase question waits for the user; the sign-in after it
        // gets the usual time.
        let limit = self.ssh.cfg.prompt_timeout + CHECK_TIMEOUT;
        let remote = match tokio::time::timeout(limit, allocated_port(stderr)).await {
            Ok(Ok(port)) => port,
            Ok(Err(said)) if said.trim().is_empty() => {
                return Err(RemoteError::Io(format!(
                    "{label} didn't say which port it forwards."
                )));
            }
            Ok(Err(said)) => return Err(RemoteError::Io(stderr_tail(&said))),
            Err(_) => {
                return Err(RemoteError::Io(format!(
                    "{label} took too long to open a port forward."
                )));
            }
        };
        let mut entries = self.entries.lock().await;
        let entry = entries
            .get_mut(&lease.id)
            .filter(|e| Arc::ptr_eq(&e.usage, &lease.usage) && e.gen == gen)
            .ok_or_else(closed)?;
        if let Some(kept) = entry.tunnel.as_mut() {
            if kept.serves(local_port) {
                return Ok(kept.remote);
            }
        }
        entry.tunnel = Some(DirectTunnel {
            child,
            _token: token,
            local: local_port,
            remote,
        });
        Ok(remote)
    }

    /// The argv of a terminal on `conn` (`ssh -t …`), running `remote_cmd`
    /// when given, else the login shell, and forwarding `local_forward` on
    /// this machine's loopback to the same port on the server's (a
    /// sign-in's browser callback). It signs in by itself, off every
    /// master: a master may close while the terminal is open, and in a
    /// terminal ssh asks its questions there, so no askpass is set.
    pub fn terminal_argv(
        &self,
        conn: &RemoteConnection,
        remote_cmd: Option<&str>,
        local_forward: Option<u16>,
    ) -> Vec<String> {
        let mut argv = vec![
            self.ssh.cfg.ssh_program.to_string_lossy().into_owned(),
            "-t".to_string(),
        ];
        argv.extend(no_master_options());
        argv.extend(common_options());
        if let Some(port) = local_forward {
            argv.push("-L".into());
            argv.push(format!("127.0.0.1:{port}:127.0.0.1:{port}"));
        }
        argv.extend(SshDest::from_connection(conn).args(&self.ssh.cfg.home));
        if let Some(cmd) = remote_cmd {
            argv.push("--".into());
            argv.push(cmd.to_string());
        }
        argv
    }

    /// Makes this the manager [`global`](Self::global) hands out, for code
    /// with no `AppState` (dispatched turns, bridges). The first call wins.
    pub fn install_global(self: &Arc<Self>) {
        let _ = GLOBAL.set(Arc::downgrade(self));
    }

    /// The manager [`install_global`](Self::install_global) installed,
    /// while it lives.
    pub fn global() -> Option<Arc<RemoteManager>> {
        GLOBAL.get().and_then(Weak::upgrade)
    }

    /// Connection `id`'s last probe, until it is forgotten.
    pub async fn last_probe(&self, id: &str) -> Option<ProbeResult> {
        let entries = self.entries.lock().await;
        entries.get(id).and_then(|e| e.probe.clone())
    }

    /// The add-server dialog's "Test connection": probes `conn`, saved or
    /// not, signing in by itself with ssh's questions put to the user (under
    /// a temporary id, `test:<uuid>`), never over a master, so it proves the
    /// sign-in the dialog describes. The user's time on a question doesn't
    /// count; one they turn down ends it as Cancelled. Keeps nothing, but
    /// while it runs [`test_owner`](Self::test_owner) tells whose it is.
    pub async fn test_and_probe(
        &self,
        conn: &RemoteConnection,
    ) -> Result<ProbeResult, RemoteError> {
        let id = format!("test:{}", uuid::Uuid::new_v4());
        let _running = RunningTest::start(&self.tests, &id, conn.user_id.clone());
        let dest = SshDest::from_connection(conn);
        run_probe_asking(&self.ssh.direct(), &id, &dest).await
    }

    /// Whose test runs under the temporary id `id`: the owner of the
    /// connection it tests (`Some(None)`: the no-auth owner). `None` when no
    /// test runs under it.
    pub fn test_owner(&self, id: &str) -> Option<Option<String>> {
        self.tests.lock().get(id).cloned()
    }

    /// Probes connection `id` over the connection its link `gen` just made,
    /// and keeps the result while that link is current. A link spawns it
    /// after each connect; a failure is only logged, and leaves the last
    /// probe. It asks nothing (`BatchMode=yes`): without a master, or once
    /// the master dropped, ssh signs in by itself, and a question here
    /// would wait for nobody.
    pub(super) async fn probe_after_connect(
        mgr: Weak<Self>,
        ssh: Arc<Ssh>,
        id: String,
        gen: u64,
        dest: SshDest,
    ) {
        let ssh = ssh.batch();
        match run_probe(&ssh, &id, &dest, false).await {
            Ok(result) => {
                let Some(mgr) = mgr.upgrade() else {
                    return;
                };
                let mut entries = mgr.entries.lock().await;
                if let Some(entry) = entries.get_mut(&id).filter(|e| e.gen == gen) {
                    entry.set_probe(&mgr.events, result);
                }
            }
            // The kind alone: the message names the server.
            Err(err) => {
                tracing::debug!(error = ?err.kind(), "remote: the probe after a connect failed")
            }
        }
    }

    /// Disconnects `id` and drops all it knew: its destination changed.
    pub async fn forget(&self, id: &str) {
        self.drop_entry(id, false).await;
    }

    /// Connection `id` was deleted: disconnects it and drops all it knew,
    /// as [`forget`](Self::forget) does, without a state frame for an id the
    /// UI no longer shows. From now on a connect or lease for it starts
    /// nothing, one that read the row before the delete included. Returns
    /// once its ssh processes are gone.
    pub async fn delete(&self, id: &str) {
        self.drop_entry(id, true).await;
    }

    /// Whether connection `id` was deleted ([`delete`](Self::delete)).
    pub fn was_deleted(&self, id: &str) -> bool {
        self.deleted.lock().contains(id)
    }

    /// Cancelled when `conn` was deleted: nothing may connect it again.
    /// Called under the entries lock, which [`delete`](Self::delete) holds
    /// as it marks the id, so a connect either finds the mark or made its
    /// entry first, for the delete to stop.
    fn refuse_deleted(&self, conn: &RemoteConnection) -> Result<(), RemoteError> {
        if self.was_deleted(&conn.id) {
            let label = SshDest::from_connection(conn).label();
            return Err(ssh_error(ErrorKind::Cancelled, &label, String::new()));
        }
        Ok(())
    }

    /// [`forget`](Self::forget), or (`deleted`) [`delete`](Self::delete).
    async fn drop_entry(&self, id: &str, deleted: bool) {
        let done = {
            let mut entries = self.entries.lock().await;
            if deleted {
                self.deleted.lock().insert(id.to_owned());
            }
            let Some(mut entry) = entries.remove(id) else {
                return;
            };
            let gen = self.next_gen();
            let done = if deleted {
                entry.retire(gen)
            } else {
                entry.stop_link(gen, &self.events)
            };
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

    /// `conn`'s entry, made if there is none. One kept for another
    /// destination is the old server's (the row was edited meanwhile): it
    /// is dropped as [`forget`](Self::forget) drops it, its link closing in
    /// the background, and a fresh entry takes its place.
    fn entry_for<'a>(
        &self,
        entries: &'a mut HashMap<String, Entry>,
        conn: &RemoteConnection,
    ) -> &'a mut Entry {
        let dest = SshDest::from_connection(conn);
        if let Some(mut old) = entries.remove(&conn.id) {
            if old.dest == dest {
                entries.insert(conn.id.clone(), old);
            } else if let Some(done) = old.stop_link(self.next_gen(), &self.events) {
                // The next link for this id waits for the old one to close.
                self.closing.lock().insert(conn.id.clone(), done);
            }
        }
        entries.entry(conn.id.clone()).or_insert_with(|| {
            Entry::new(
                &conn.id,
                conn.user_id.clone(),
                dest,
                Arc::clone(&self.ssh.broker),
            )
        })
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
            self.refuse_deleted(conn)?;
            let entry = self.entry_for(&mut entries, conn);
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
        let dest = entry.dest.clone();
        let link = Link {
            mgr: Arc::downgrade(self),
            ssh: Arc::clone(&self.ssh),
            id: conn.id.clone(),
            gen: entry.gen,
            label: dest.label(),
            sock: self.ssh.socket(&conn.id, &dest),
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

/// Most bytes of what a tunnel's ssh said that are kept for its error.
const TUNNEL_SAID_KEEP: usize = 4096;

/// Reads the stderr of an `ssh -R 127.0.0.1:0:…` up to the line naming the
/// port the server picked, then drains the rest in the background. Err:
/// what ssh said before its stderr closed without one.
async fn allocated_port(stderr: tokio::process::ChildStderr) -> Result<u16, String> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut lines = BufReader::new(stderr).split(b'\n');
    let mut said = String::new();
    while let Ok(Some(line)) = lines.next_segment().await {
        let line = String::from_utf8_lossy(&line);
        if let Some(port) = allocated_port_in(&line) {
            tokio::spawn(async move { while let Ok(Some(_)) = lines.next_segment().await {} });
            return Ok(port);
        }
        if said.len() < TUNNEL_SAID_KEEP {
            said.push_str(line.trim_end());
            said.push('\n');
        }
    }
    Err(said)
}

/// The port in ssh's `Allocated port N for remote forward to HOST:PORT`,
/// which it logs at INFO once the server picked one.
fn allocated_port_in(line: &str) -> Option<u16> {
    let rest = line.trim().strip_prefix("Allocated port ")?;
    let (port, tail) = rest.split_once(' ')?;
    if !tail.starts_with("for remote forward") {
        return None;
    }
    port.parse::<u16>().ok().filter(|port| *port != 0)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::services::remote::errors::{user_message, ErrorKind};
    use crate::services::remote::masters::MASTERS;
    use crate::services::remote::model::{ConnKind, DefaultMode, Policy};
    use crate::services::remote::probe::{AgentProbe, Platform};
    use crate::services::remote::prompts::{PromptKind, PromptRequest};
    use crate::services::remote::testing::{bridge_fake_askpass, fake_ssh, master_pid, FakeSsh};
    use std::os::unix::fs::PermissionsExt;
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

    /// The next probe announced, within [`WAIT`] however many other events
    /// come first.
    async fn next_probe(events: &mut broadcast::Receiver<RemoteEvent>) -> (String, ProbeResult) {
        let probe = async {
            loop {
                if let RemoteEvent::Probe { id, probe } = next_event(events).await {
                    return (id, probe);
                }
            }
        };
        timeout(WAIT, probe).await.expect("a probe in time")
    }

    /// Waits until a fresh connection has done what follows a connect: its
    /// probe and its first round trip.
    async fn settled(events: &mut broadcast::Receiver<RemoteEvent>) {
        let (mut probed, mut measured) = (false, false);
        while !(probed && measured) {
            match next_event(events).await {
                RemoteEvent::Probe { .. } => probed = true,
                RemoteEvent::State {
                    state:
                        ConnState::Connected {
                            latency_ms: Some(_),
                            ..
                        },
                    ..
                } => measured = true,
                _ => {}
            }
        }
    }

    /// How many times the probe ran, by `fake`'s log.
    fn probes_run(fake: &FakeSsh) -> usize {
        fake.calls()
            .iter()
            .filter(|l| l.ends_with(" -- sh -s"))
            .count()
    }

    /// A Claude Code that is signed in; its status is JSON over lines.
    const FAKE_CLAUDE: &str = r#"#!/bin/sh
case $* in
--version) echo '2.1.332 (Claude Code)' ;;
'auth status --json') printf '{\n  "loggedIn": true,\n  "authMethod": "claude.ai"\n}\n' ;;
*) exit 2 ;;
esac
"#;

    /// A Codex that isn't signed in, and says so on stderr.
    const FAKE_CODEX: &str = r#"#!/bin/sh
case $* in
--version) echo 'codex-cli 0.63.0' ;;
'login status') echo 'Not logged in' >&2; exit 1 ;;
*) exit 2 ;;
esac
"#;

    fn agent<'a>(probe: &'a ProbeResult, id: &str) -> &'a AgentProbe {
        probe
            .agents
            .iter()
            .find(|a| a.provider_id == id)
            .unwrap_or_else(|| panic!("{id} wasn't probed: {probe:?}"))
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

    /// Whether process `pid` runs: a master killed and not reaped yet is a
    /// zombie, which `kill -0` still finds, and dead all the same.
    fn running(pid: u32) -> bool {
        let stat = fleetify_core::process::command("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        stat.status.success() && !String::from_utf8_lossy(&stat.stdout).contains('Z')
    }

    /// The pids of the fake masters running in `ctl`, by their pidfiles.
    fn live_masters(ctl: &Path) -> Vec<u32> {
        let Ok(dir) = std::fs::read_dir(ctl) else {
            return Vec::new();
        };
        let mut pids: Vec<u32> = dir
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".pid"))
            .filter_map(|e| std::fs::read_to_string(e.path()).ok()?.trim().parse().ok())
            .filter(|&pid| running(pid))
            .collect();
        pids.sort_unstable();
        pids
    }

    /// Waits until `ready` holds, for at most [`WAIT`].
    async fn until(what: &str, ready: impl Fn() -> bool) {
        let started = Instant::now();
        while !ready() {
            assert!(started.elapsed() < WAIT, "{what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Set in the process [`run_alone`] starts.
    const ALONE: &str = "FLEETIFY_REMOTE_TEST_ALONE";

    /// Runs this module's test `name` by itself, in a process of its own:
    /// for a test of something process-wide, which would reach the other
    /// tests' masters.
    fn run_alone(name: &str) {
        let module = module_path!().split_once("::").map_or("", |(_, m)| m);
        let test = format!("{module}::{name}");
        let out = fleetify_core::process::command(std::env::current_exe().unwrap())
            .args([test.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(ALONE, "1")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let report = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{test} failed alone:\n{report}");
        assert!(stdout.contains("1 passed"), "{test} didn't run:\n{report}");
    }

    /// Saved server `id`, at the same address as `conn(host)`.
    fn twin(host: &str, id: &str) -> RemoteConnection {
        RemoteConnection {
            id: id.into(),
            name: format!("{host} ({id})"),
            ..conn(host)
        }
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
        // By now maybe with its first latency.
        let snapshot: Vec<_> = r
            .mgr
            .snapshot()
            .await
            .into_iter()
            .map(|(id, state)| (id, kind(&state)))
            .collect();
        assert_eq!(snapshot, [("c-ok.test".to_owned(), kind(&state))]);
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
                retrying,
            } => {
                assert_eq!(error, ErrorKind::AuthFailed);
                assert!(message.contains("authfail.test"), "{message}");
                assert!(detail.contains("Permission denied"), "{detail}");
                // A connect the user asked for ends here.
                assert!(!retrying);
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn state_changes_are_logged_without_naming_the_server() {
        // Alone: every connecting test reaches these log lines, and tracing
        // caches a line's interest process-wide (see `LogCapture`).
        if std::env::var_os(ALONE).is_none() {
            return run_alone("state_changes_are_logged_without_naming_the_server");
        }
        let logs = crate::test_support::LogCapture::start();
        let r = rig(|_| {});
        let refused = twin("authfail.secret-host.test", "c-1");
        let good = twin("good.secret-host.test", "c-2");
        let _ = r.mgr.connect(&refused, true).await;
        r.mgr.connect(&good, true).await.unwrap();
        r.mgr.disconnect(&good.id).await;

        let text = logs.text();
        for line in [
            "connection=c-1 state=connecting",
            "connection=c-1 state=error error=auth_failed",
            "connection=c-2 state=connecting",
            "connection=c-2 state=connected",
            "connection=c-2 state=disconnected",
        ] {
            let found = text
                .lines()
                .filter(|l| l.contains(" INFO ") && l.ends_with(line));
            assert_eq!(found.count(), 1, "{line} in:\n{text}");
        }
        assert!(!text.contains("secret-host"), "a server named in:\n{text}");
        assert!(!text.contains("ubuntu"), "a user named in:\n{text}");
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
        // A master keeps the sign-in: no notice about asking again.
        assert!(!prompt.direct);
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

    /// Kills `ctl`'s master as a dropped network would end it.
    fn kill_master(ctl: &Path) {
        let pid = master_pid(ctl).expect("a master");
        // SAFETY: `kill` takes plain integers; `pid` is the fake master.
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) }, 0);
    }

    #[tokio::test]
    async fn a_refused_sign_in_after_a_drop_is_tried_once_and_left_alone() {
        let mut r = rig(|_| {});
        let c = conn("flaky.test");
        r.mgr.connect(&c, true).await.unwrap();
        // The server now turns the key down (a reinstall, a lockout).
        r.fake.fail_flaky(Some("auth"));
        kill_master(&r.ctl);
        let state = state_where(&mut r.events, |s| matches!(s, ConnState::Error { .. })).await;
        assert!(
            matches!(
                state,
                ConnState::Error {
                    error: ErrorKind::AuthFailed,
                    ..
                }
            ),
            "{state:?}"
        );
        // Past the 1 s and 2 s backoffs: no more tries, the error stays.
        tokio::time::sleep(Duration::from_millis(4500)).await;
        assert_eq!(masters_started(&r.fake), 2, "{:?}", r.fake.calls());
        assert_eq!(r.mgr.state(&c.id).await, state);
    }

    #[tokio::test]
    async fn a_drop_the_server_doesnt_take_back_yet_is_retried_and_says_so() {
        let mut r = rig(|_| {});
        let c = conn("flaky.test");
        r.mgr.connect(&c, true).await.unwrap();
        r.fake.fail_flaky(Some("down"));
        kill_master(&r.ctl);
        let state = state_where(&mut r.events, |s| matches!(s, ConnState::Error { .. })).await;
        let ConnState::Error {
            error, retrying, ..
        } = state
        else {
            unreachable!()
        };
        assert_eq!((error, retrying), (ErrorKind::Unreachable, true));

        r.fake.fail_flaky(None);
        state_where(&mut r.events, |s| kind(s) == "connected").await;
    }

    /// The round trips `fake` timed: `true` through a master, the check
    /// command without one.
    fn measured(fake: &FakeSsh) -> usize {
        fake.calls()
            .iter()
            .filter(|l| {
                l.ends_with(" -- true")
                    || l.contains("BatchMode=yes") && l.ends_with(" -- echo fleetify-ok")
            })
            .count()
    }

    async fn latency_shows_right_after_connecting(tweak: impl FnOnce(&mut RemoteManagerConfig)) {
        let mut r = rig(|cfg| {
            // Far off: only the round trip right after the connect counts.
            cfg.latency_every = Duration::from_secs(3600);
            cfg.direct_every = Duration::from_secs(3600);
            tweak(cfg);
        });
        r.mgr.connect(&conn("ok.test"), true).await.unwrap();
        let shown = timeout(
            Duration::from_secs(3),
            state_where(&mut r.events, |s| {
                matches!(
                    s,
                    ConnState::Connected {
                        latency_ms: Some(_),
                        ..
                    }
                )
            }),
        );
        assert!(shown.await.is_ok(), "no latency yet: {:?}", r.fake.calls());
        // Then on its cadence: not again within a few heartbeats.
        tokio::time::sleep(r.cfg_heartbeat * 3).await;
        assert_eq!(measured(&r.fake), 1, "{:?}", r.fake.calls());
    }

    #[tokio::test]
    async fn the_latency_shows_right_after_connecting() {
        latency_shows_right_after_connecting(|_| {}).await;
    }

    #[tokio::test]
    async fn without_a_master_the_latency_shows_right_after_connecting_too() {
        latency_shows_right_after_connecting(|cfg| cfg.control_dir = None).await;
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

    /// How long a few of `rig`'s direct heartbeats take, with time to spare.
    const DIRECT_BEATS: Duration = Duration::from_millis(3500);

    #[tokio::test]
    async fn without_masters_the_checks_ask_nothing_and_a_password_stays_signed_in() {
        let mut r = rig(|cfg| cfg.control_dir = None);
        let (prompt, connect) = connect_until_asked(&mut r, "needpass.test").await;
        // The dialog says why it will ask again.
        assert!(prompt.direct, "{prompt:?}");
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        timeout(WAIT, connect).await.unwrap().unwrap().unwrap();

        // The probe after the connect, and a few heartbeats.
        let mut asked = Vec::new();
        let watched = timeout(DIRECT_BEATS, async {
            loop {
                if let RemoteEvent::Prompt { prompt } = next_event(&mut r.events).await {
                    asked.push(prompt);
                }
            }
        });
        let _ = watched.await;
        assert!(asked.is_empty(), "a background check asked: {asked:?}");
        let state = r.mgr.state("c-needpass.test").await;
        assert_eq!(kind(&state), "connected", "{state:?}");
        let calls = r.fake.calls();
        let checks: Vec<_> = calls.iter().skip(1).collect();
        assert!(checks.len() >= 3, "{calls:?}");
        for line in &checks {
            assert!(line.contains(" -o BatchMode=yes "), "{line}");
            assert!(!line.contains("BatchMode=no"), "{line}");
        }
        assert!(checks.iter().any(|l| l.ends_with(" -- sh -s")), "{calls:?}");
        assert!(
            checks.iter().any(|l| l.ends_with(" -- echo fleetify-ok")),
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn without_masters_only_a_lost_server_ends_the_connection() {
        let mut r = rig(|cfg| cfg.control_dir = None);
        let c = conn("flaky.test");
        r.mgr.connect(&c, true).await.unwrap();
        // A sign-in the checks can't make (a password) isn't a drop.
        r.fake.fail_flaky(Some("auth"));
        tokio::time::sleep(DIRECT_BEATS).await;
        let state = r.mgr.state(&c.id).await;
        assert_eq!(kind(&state), "connected", "{state:?}");
        // A server that is gone is.
        r.fake.fail_flaky(Some("down"));
        let state = state_where(&mut r.events, |s| kind(s) == "error").await;
        assert_eq!(
            state.error_kind(),
            Some(ErrorKind::Unreachable),
            "{state:?}"
        );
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
    async fn two_servers_at_one_address_keep_a_master_each() {
        let r = rig(|_| {});
        let (a, b) = (twin("ok.test", "c-a"), twin("ok.test", "c-b"));
        r.mgr.connect(&a, true).await.unwrap();
        r.mgr.connect(&b, true).await.unwrap();
        let both = live_masters(&r.ctl);
        assert_eq!(
            both.len(),
            2,
            "one master for two servers: {:?}",
            r.fake.calls()
        );

        r.mgr.disconnect(&a.id).await;
        // A few heartbeats: b's master is checked, and still there.
        tokio::time::sleep(r.cfg_heartbeat * 3).await;
        let state = r.mgr.state(&b.id).await;
        assert_eq!(kind(&state), "connected", "{state:?}");
        let left = live_masters(&r.ctl);
        assert_eq!(left.len(), 1, "{left:?} of {both:?}");
        assert!(both.contains(&left[0]));
    }

    #[tokio::test]
    async fn a_connection_whose_destination_changed_starts_over() {
        let r = rig(|_| {});
        let c = conn("ok.test");
        r.mgr.connect(&c, true).await.unwrap();
        let first = live_masters(&r.ctl);
        assert_eq!(first.len(), 1);

        // Edited between a route's read of the row and its connect.
        let moved = RemoteConnection {
            host: Some("other.test".into()),
            ..c.clone()
        };
        r.mgr.connect(&moved, true).await.unwrap();
        assert_eq!(masters_started(&r.fake), 2, "{:?}", r.fake.calls());
        until("the old master closed", || {
            let live = live_masters(&r.ctl);
            live.len() == 1 && live != first
        })
        .await;
        let calls = r.fake.calls();
        let last = calls.iter().rfind(|l| l.contains("ControlMaster=yes"));
        assert!(
            last.is_some_and(|l| l.ends_with(" ubuntu@other.test")),
            "{calls:?}"
        );

        // A lease for the old row starts over as well.
        let lease = r.mgr.lease(&c, true).await.unwrap();
        assert_eq!(masters_started(&r.fake), 3, "{:?}", r.fake.calls());
        drop(lease);
    }

    #[tokio::test]
    async fn a_master_is_tracked_while_it_runs() {
        let r = rig(|_| {});
        let c = conn("ok.test");
        r.mgr.connect(&c, true).await.unwrap();
        let pid = master_pid(&r.ctl).unwrap();
        assert!(MASTERS.contains(pid), "quitting wouldn't stop it");
        r.mgr.disconnect(&c.id).await;
        assert!(!MASTERS.contains(pid), "a closed master is still tracked");
    }

    #[tokio::test]
    async fn quitting_stops_every_master() {
        if std::env::var_os(ALONE).is_none() {
            return run_alone("quitting_stops_every_master");
        }
        let r = rig(|_| {});
        r.mgr.connect(&twin("ok.test", "c-a"), true).await.unwrap();
        r.mgr.connect(&twin("ok.test", "c-b"), true).await.unwrap();
        let pids = live_masters(&r.ctl);
        assert_eq!(pids.len(), 2, "{:?}", r.fake.calls());

        crate::services::remote::shutdown_masters();
        until("every master stopped", || {
            pids.iter().all(|&pid| !running(pid))
        })
        .await;
        // SIGTERM, not SIGKILL: each removed its socket on the way out.
        let left: Vec<_> = std::fs::read_dir(&r.ctl)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| crate::services::remote::ssh_cmd::is_control_socket_name(name))
            .collect();
        assert!(left.is_empty(), "sockets left behind: {left:?}");
    }

    #[tokio::test]
    async fn a_new_manager_asks_the_masters_a_last_run_left_to_exit() {
        use crate::services::remote::ssh_cmd::{control_options, control_path};
        use std::os::unix::fs::DirBuilderExt;
        let fake = fake_ssh();
        let ctl = fake.dir().join("ctl");
        std::fs::DirBuilder::new().mode(0o700).create(&ctl).unwrap();
        let home = Path::new("/nonexistent-home");
        let dest = SshDest::from_connection(&conn("ok.test")).args(home);
        // The last run's master, still up.
        let sock = control_path(&ctl, "c-old", &dest);
        let mut args = control_options(&sock, true);
        args.push("-N".into());
        args.extend(dest);
        let mut leftover = fleetify_core::process::tokio_command(&fake.program)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        until("the leftover master is up", || sock.exists()).await;
        // Not Fleetify's sockets: left alone.
        let link = ctl.join("f".repeat(40));
        std::os::unix::fs::symlink(&sock, &link).unwrap();
        std::fs::write(ctl.join("notes"), "").unwrap();

        let mut cfg = RemoteManagerConfig::for_tests();
        cfg.ssh_program = fake.program.clone();
        cfg.control_dir = Some(ctl.clone());
        let _mgr = RemoteManager::new(SqlitePool::connect_lazy("sqlite::memory:").unwrap(), cfg);
        let exited = timeout(WAIT, leftover.wait()).await;
        assert!(
            exited.is_ok(),
            "the leftover master stayed: {:?}",
            fake.calls()
        );
        let calls = fake.calls();
        let exit = format!("-o ControlPath={} -O exit x", sock.display());
        assert!(calls.contains(&exit), "{calls:?}");
        let link = link.display().to_string();
        assert!(
            !calls
                .iter()
                .any(|l| l.contains(&link) || l.contains("notes")),
            "{calls:?}"
        );
        assert!(!sock.exists(), "the socket stayed behind");
    }

    #[tokio::test]
    async fn a_link_stopped_while_it_waits_for_the_last_one_never_dials() {
        // No heartbeats of the old link's own after its first.
        let mut r = rig(|cfg| cfg.heartbeat = Duration::from_secs(3600));
        // `slowexit`: the old master takes a second to go.
        let c = conn("slowexit.test");
        r.mgr.connect(&c, true).await.unwrap();
        settled(&mut r.events).await;
        let (mgr, id) = (Arc::clone(&r.mgr), c.id.clone());
        let forget = tokio::spawn(async move { mgr.forget(&id).await });
        state_where(&mut r.events, |s| *s == ConnState::Disconnected).await;
        let (mgr, again) = (Arc::clone(&r.mgr), c.clone());
        let connect = tokio::spawn(async move { mgr.connect(&again, true).await });
        // The new link waits for the old one to close its master.
        state_where(&mut r.events, |s| kind(s) == "connecting").await;
        let calls_before = r.fake.calls().len();

        r.mgr.disconnect(&c.id).await;
        let err = timeout(WAIT, connect).await.unwrap().unwrap().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cancelled);
        timeout(WAIT, forget).await.unwrap().unwrap();
        // Time for a link that dialled anyway to show it.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let calls = r.fake.calls();
        assert_eq!(masters_started(&r.fake), 1, "{calls:?}");
        let after: Vec<_> = calls[calls_before..]
            .iter()
            .filter(|l| !l.contains(" -O exit "))
            .collect();
        assert!(after.is_empty(), "the stopped link ran ssh: {after:?}");
    }

    #[tokio::test]
    async fn a_background_question_nobody_answers_says_it_timed_out() {
        let mut r = rig(|cfg| {
            cfg.prompt_timeout = Duration::from_millis(1500);
            // No round trip through the master as it dies: that one would
            // sign in by itself, and ask too.
            cfg.latency_every = Duration::from_secs(3600);
        });
        let (prompt, connect) = connect_until_asked(&mut r, "needpass.test").await;
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        timeout(WAIT, connect).await.unwrap().unwrap().unwrap();
        // The probe and the round trip after the connect rode the master
        // (they would ask too).
        settled(&mut r.events).await;

        // It drops; the reconnect asks in the background, and nobody answers.
        kill_master(&r.ctl);
        let asked = next_prompt(&mut r.events).await;
        assert!(!asked.interactive, "{asked:?}");
        let state = state_where(&mut r.events, |s| kind(s) == "error").await;
        let ConnState::Error {
            error,
            message,
            retrying,
            ..
        } = state
        else {
            unreachable!()
        };
        // Still a cancel to the UI's logic, which doesn't try again.
        assert_eq!((error, retrying), (ErrorKind::Cancelled, false));
        assert_eq!(message, "The sign-in prompt timed out.");
    }

    #[tokio::test]
    async fn connecting_probes_once_and_announces_it() {
        let mut r = rig(|_| {});
        let claude = r.fake.install_cli("claude", FAKE_CLAUDE);
        let c = conn("ok.test");
        r.mgr.connect(&c, true).await.unwrap();
        let (id, probe) = next_probe(&mut r.events).await;
        assert_eq!(id, c.id);
        assert_eq!(probe.platform, Platform::Posix);
        assert_eq!(probe.home, r.fake.home().to_str().unwrap());
        let found = agent(&probe, "claude-code");
        assert_eq!(found.path.as_deref(), claude.to_str());
        assert_eq!(found.version.as_deref(), Some("2.1.332 (Claude Code)"));
        assert_eq!(found.signed_in, Some(true));
        assert_eq!(agent(&probe, "codex-cli").path, None);
        assert_eq!(r.mgr.last_probe(&c.id).await, Some(probe));
        // Once: staying connected doesn't probe again.
        tokio::time::sleep(r.cfg_heartbeat * 3).await;
        assert_eq!(probes_run(&r.fake), 1, "{:?}", r.fake.calls());
    }

    #[tokio::test]
    async fn probing_again_replaces_the_last_probe() {
        let mut r = rig(|_| {});
        let c = conn("ok.test");
        let lease = r.mgr.lease(&c, true).await.unwrap();
        let (_, first) = next_probe(&mut r.events).await;
        assert_eq!(agent(&first, "codex-cli").path, None);

        let codex = r.fake.install_cli("codex", FAKE_CODEX);
        let again = r.mgr.probe(&lease).await.unwrap();
        let found = agent(&again, "codex-cli");
        assert_eq!(found.path.as_deref(), codex.to_str());
        assert_eq!(found.version.as_deref(), Some("codex-cli 0.63.0"));
        assert_eq!(found.signed_in, Some(false));
        assert_eq!(
            next_probe(&mut r.events).await,
            (c.id.clone(), again.clone())
        );
        assert_eq!(r.mgr.last_probe(&c.id).await, Some(again));
        assert_eq!(r.mgr.last_probe("c-elsewhere.test").await, None);
    }

    #[tokio::test]
    async fn testing_an_unsaved_server_probes_it_without_saving_state() {
        let r = rig(|_| {});
        let c = conn("ok.test");
        let probe = r.mgr.test_and_probe(&c).await.unwrap();
        assert_eq!(probe.platform, Platform::Posix);
        assert!(r.mgr.snapshot().await.is_empty());
        assert_eq!(r.mgr.last_probe(&c.id).await, None);
        let calls = r.fake.calls();
        assert_eq!(probes_run(&r.fake), 1, "{calls:?}");
        assert_eq!(masters_started(&r.fake), 0, "{calls:?}");
        // Straight to the server, off every master: Fleetify's, and one the
        // user's ssh config would ride or leave behind.
        let probe = calls.iter().find(|l| l.ends_with(" -- sh -s")).unwrap();
        assert!(
            probe.contains("-o ControlMaster=no -o ControlPath=none "),
            "{probe}"
        );
        let ours = format!("ControlPath={}", r.ctl.display());
        assert!(!calls.iter().any(|l| l.contains(&ours)), "{calls:?}");
    }

    #[tokio::test]
    async fn testing_a_connected_server_signs_in_again() {
        let mut r = rig(|_| {});
        let (prompt, connect) = connect_until_asked(&mut r, "needpass.test").await;
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        timeout(WAIT, connect).await.unwrap().unwrap().unwrap();

        // The test proves the sign-in, so it doesn't ride the live master.
        let mgr = Arc::clone(&r.mgr);
        let test = tokio::spawn(async move { mgr.test_and_probe(&conn("needpass.test")).await });
        let prompt = timeout(WAIT, next_prompt(&mut r.events)).await;
        let prompt = prompt.expect("the test asks");
        assert!(prompt.connection_id.starts_with("test:"), "{prompt:?}");
        assert_ne!(prompt.connection_id, "c-needpass.test");
        assert!(prompt.interactive);
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        let probe = timeout(WAIT, test).await.unwrap().unwrap().unwrap();
        assert_eq!(probe.platform, Platform::Posix);
        let ids: Vec<_> = r
            .mgr
            .snapshot()
            .await
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, ["c-needpass.test"]);
    }

    /// Starts the dialog's test of `host` and waits for its question: the
    /// question and the test.
    async fn test_until_asked(
        r: &mut Rig,
        host: &str,
    ) -> (
        PromptRequest,
        tokio::task::JoinHandle<Result<ProbeResult, RemoteError>>,
    ) {
        let (mgr, c) = (Arc::clone(&r.mgr), conn(host));
        let test = tokio::spawn(async move { mgr.test_and_probe(&c).await });
        let prompt = timeout(WAIT, next_prompt(&mut r.events)).await;
        let prompt = prompt.expect("the test asks");
        assert!(prompt.connection_id.starts_with("test:"), "{prompt:?}");
        assert!(prompt.interactive);
        (prompt, test)
    }

    #[tokio::test]
    async fn testing_waits_for_the_user_however_long_they_take() {
        let probe_wait = Duration::from_secs(1);
        let mut r = rig(|cfg| cfg.probe_wait = probe_wait);
        let (prompt, test) = test_until_asked(&mut r, "needpass.test").await;
        // The user takes longer than a probe may: the wait doesn't count.
        tokio::time::sleep(probe_wait * 3 / 2).await;
        assert!(!test.is_finished(), "the test gave up on the user");
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        let probe = timeout(WAIT, test).await.unwrap().unwrap().unwrap();
        assert_eq!(probe.platform, Platform::Posix);
    }

    #[tokio::test]
    async fn turning_down_the_tests_question_cancels_it() {
        let mut r = rig(|_| {});
        let (prompt, test) = test_until_asked(&mut r, "needpass.test").await;
        assert!(r.mgr.broker().answer(&prompt.id, None));
        let err = timeout(WAIT, test).await.unwrap().unwrap().unwrap_err();
        // Not the refused sign-in ssh reports once askpass gives no answer.
        assert_eq!(err.kind(), ErrorKind::Cancelled, "{err:?}");
        let label = SshDest::from_connection(&conn("needpass.test")).label();
        assert_eq!(err.to_string(), user_message(ErrorKind::Cancelled, &label));
    }

    #[tokio::test]
    async fn a_tests_question_left_unanswered_says_it_timed_out() {
        let mut r = rig(|cfg| cfg.prompt_timeout = Duration::from_millis(300));
        let (_, test) = test_until_asked(&mut r, "needpass.test").await;
        let err = timeout(WAIT, test).await.unwrap().unwrap().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cancelled, "{err:?}");
        assert_eq!(err.to_string(), "The sign-in prompt timed out.");
    }

    #[tokio::test]
    async fn a_tests_owner_is_known_while_it_runs() {
        let mut r = rig(|_| {});
        let mut c = conn("needpass.test");
        c.user_id = Some("u1".into());
        let mgr = Arc::clone(&r.mgr);
        let test = tokio::spawn(async move { mgr.test_and_probe(&c).await });
        let prompt = timeout(WAIT, next_prompt(&mut r.events)).await;
        let prompt = prompt.expect("the test asks");
        let id = prompt.connection_id.clone();
        assert_eq!(r.mgr.test_owner(&id), Some(Some("u1".into())));
        assert_eq!(r.mgr.test_owner("c-needpass.test"), None, "not a test");
        assert!(r.mgr.broker().answer(&prompt.id, Some("hunter2".into())));
        timeout(WAIT, test).await.unwrap().unwrap().unwrap();
        assert_eq!(r.mgr.test_owner(&id), None, "kept after the test ended");
    }

    #[tokio::test]
    async fn only_ssh_failing_fails_a_probe() {
        let r = rig(|_| {});
        // Signed in, but the server couldn't run `sh -s`: an answer.
        let probe = r.mgr.test_and_probe(&conn("cmdfails.test")).await.unwrap();
        assert_eq!(probe.platform, Platform::Unknown);
        let err = r
            .mgr
            .test_and_probe(&conn("authfail.test"))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AuthFailed);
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
}
