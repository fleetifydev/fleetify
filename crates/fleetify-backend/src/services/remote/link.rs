//! A connection's link: the task that owns its ssh processes. It connects
//! (sharing the outcome with every caller), probes the server after each
//! connect, watches the live connection, reconnects it with backoff while it
//! is wanted, and closes it when it is stopped or idle. See the
//! [manager](super::manager) for the states.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::process::Child;
use tokio::sync::oneshot::error::TryRecvError;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout, Instant};

use super::errors::{classify, stderr_tail, user_message, ErrorKind, RemoteError};
use super::manager::{Done, Entry, Outcome, RemoteManager};
use super::masters::{TrackedMaster, MASTERS};
use super::prompts::TokenGuard;
use super::ssh_cmd::{common_options, control_options, SshDest};
use super::ssh_proc::{
    cancelled, ensure_private_dir, spawn_error, ssh_error, Collector, Ssh, CHECK_TIMEOUT,
    SSH_FAILED,
};
use super::state::ConnState;

/// How often a connect looks at ssh: its questions, its exit, the socket.
const POLL: Duration = Duration::from_millis(200);
/// How long a master told to exit gets before it is killed.
const STOP_WAIT: Duration = Duration::from_secs(3);
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// How often a backoff looks whether the connection is still wanted.
const WANTED_POLL: Duration = Duration::from_secs(1);
/// What a connection without a master runs to connect, and to stay checked.
const DIRECT_CHECK: &str = "echo fleetify-ok";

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
    /// The master's pid, for [`super::masters::shutdown_masters`] while it
    /// runs.
    tracked: Option<TrackedMaster>,
    stderr: Collector,
    _token: TokenGuard,
}

/// The probe after a link's last connect: the next connect's replaces it,
/// and it ends with the link.
#[derive(Default)]
struct ProbeTask(Option<JoinHandle<()>>);

impl ProbeTask {
    fn start(&mut self, task: JoinHandle<()>) {
        if let Some(previous) = self.0.replace(task) {
            previous.abort();
        }
    }
}

impl Drop for ProbeTask {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

/// The task that owns one connection's ssh processes, from a connect until
/// it is stopped, gives up, or goes idle.
pub(super) struct Link {
    pub(super) mgr: Weak<RemoteManager>,
    pub(super) ssh: Arc<Ssh>,
    pub(super) id: String,
    pub(super) gen: u64,
    pub(super) dest: SshDest,
    pub(super) label: String,
    /// The connection's control socket ([`Ssh::socket`]): none without
    /// masters.
    pub(super) sock: Option<PathBuf>,
    /// Resolves when the link is to stop; never polled again after that.
    pub(super) stop: oneshot::Receiver<()>,
}

impl Link {
    pub(super) async fn run(
        mut self,
        mut interactive: bool,
        first: watch::Sender<Outcome>,
        previous: Option<Done>,
    ) {
        // The last link closes its master before this one opens another on
        // the same socket. One stopped meanwhile never dials: it tells its
        // callers at once, but ends after the last one, as the next link
        // waits for it alone.
        if let Some(previous) = previous {
            tokio::select! {
                () = previous.clone() => {}
                _ = &mut self.stop => {
                    drop(first);
                    previous.await;
                    return;
                }
            }
        }
        let (mut first, mut reconnecting, mut backoff) = (Some(first), false, BACKOFF_START);
        let mut probe = ProbeTask::default();
        loop {
            let outcome = match first.take() {
                Some(outcome) => outcome,
                None => {
                    if !self.back_off(backoff).await {
                        return;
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
                    // A connect someone asked for ends here. A reconnect
                    // tries again while wanted, after a failure that may
                    // pass ([`ErrorKind::retries`]).
                    let retry = reconnecting && err.kind().retries();
                    let retrying = self.with_entry(|e, m| {
                        let retrying = retry && e.wanted();
                        e.attempt = None;
                        e.set(&m.events, error_state(&err, retrying));
                        retrying
                    });
                    let retrying = retrying.await.unwrap_or(false);
                    let _ = outcome.send(Some(Err(err)));
                    if !retrying {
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
                    // A new master holds no forward yet.
                    e.forward = None;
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
            // What the server has, once per connect, beside the connection:
            // a slow probe holds nothing up.
            probe.start(tokio::spawn(RemoteManager::probe_after_connect(
                self.mgr.clone(),
                Arc::clone(&self.ssh),
                self.id.clone(),
                self.gen,
                self.dest.clone(),
            )));
            (interactive, reconnecting, backoff) = (false, true, BACKOFF_START);
            if !self.supervise(*master).await {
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

    /// Waits `backoff` before a reconnect. False: the link ends, as it was
    /// told to stop, or the connection stopped being wanted meanwhile (no
    /// lease holds it, nobody pinned it). That retires the link and leaves
    /// the connection disconnected, so "will try again" doesn't linger on a
    /// retry that never comes.
    async fn back_off(&mut self, backoff: Duration) -> bool {
        let until = Instant::now() + backoff;
        loop {
            if !self.still_wanted().await {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            tokio::select! {
                _ = &mut self.stop => return false,
                () = sleep(left.min(WANTED_POLL)) => {}
            }
        }
    }

    /// Whether this link is current and its connection still wanted. One no
    /// longer wanted is retired and marked disconnected.
    async fn still_wanted(&self) -> bool {
        let wanted = self.with_entry(|e, m| {
            let wanted = e.wanted();
            if !wanted {
                // Its own task: nothing awaits what this returns.
                let _ = e.stop_link(m.next_gen(), &m.events);
            }
            wanted
        });
        wanted.await.unwrap_or(false)
    }

    /// Announces a reconnect, if the connection is still wanted: the sender
    /// of its outcome, which callers meanwhile share. One no longer wanted
    /// is retired and marked disconnected, as in [`back_off`](Self::back_off).
    async fn begin_reconnect(&self) -> Option<watch::Sender<Outcome>> {
        let (outcome, attempt) = watch::channel(None);
        let wanted = self.with_entry(|e, m| {
            let wanted = e.wanted();
            if wanted {
                e.attempt = Some(attempt);
                e.set(&m.events, ConnState::Connecting);
            } else {
                let _ = e.stop_link(m.next_gen(), &m.events);
            }
            wanted
        });
        wanted.await.unwrap_or(false).then_some(outcome)
    }

    /// Whether the link was told to stop. Once it says so, `stop` has
    /// resolved and must not be waited on again: the caller returns.
    fn stopped(&mut self) -> bool {
        !matches!(self.stop.try_recv(), Err(TryRecvError::Empty))
    }

    /// Starts ssh and waits until it is connected: the master's socket
    /// answers, or (without masters) the check command ran. A link stopped
    /// before it starts ssh never does.
    async fn establish(&mut self, interactive: bool) -> Attempt {
        let ssh = Arc::clone(&self.ssh);
        let sock = self.sock.clone();
        let sock = sock.as_deref();
        if self.stopped() {
            return Attempt::Stopped;
        }
        if let (Some(dir), Some(sock)) = (ssh.cfg.control_dir.as_deref(), sock) {
            if let Err(err) = ensure_private_dir(dir) {
                return Attempt::Failed(err);
            }
            ssh.clear_stale_socket(&self.id, sock, &self.dest).await;
            if self.stopped() {
                return Attempt::Stopped;
            }
        }
        let token = ssh.token(&self.id, interactive);
        let mut cmd = ssh.command(&token);
        if let Some(sock) = sock {
            cmd.args(control_options(sock, true));
        }
        cmd.args(common_options());
        if sock.is_some() {
            // `ControlMaster=yes` makes it the master; adding `-M` would turn
            // on ask mode, where every command must be allowed via askpass.
            cmd.arg("-N");
        }
        cmd.args(self.dest.args(&ssh.cfg.home));
        if sock.is_none() {
            cmd.args(["--", DIRECT_CHECK]);
        }
        let mut child = match cmd.stderr(Stdio::piped()).spawn() {
            Ok(child) => child,
            Err(e) => return Attempt::Failed(spawn_error(&e, &self.label)),
        };
        // Quitting stops it from the moment it runs.
        let tracked = sock.and(child.id()).map(|pid| MASTERS.track(pid));
        let mut stderr = Collector::start(child.stderr.take());
        let cancelled = |token: &_| cancelled(token, &self.label);
        let mut deadline = Instant::now() + ssh.cfg.connect_wait;
        let mut asking: Option<String> = None;
        loop {
            // ssh asks a turned-down password again: stop it at once.
            if token.cancelled() {
                let _ = child.kill().await;
                return Attempt::Failed(cancelled(&token));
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
                Ok(Some(_)) if token.cancelled() => return Attempt::Failed(cancelled(&token)),
                // Without a master: any status but ssh's own failure is the
                // check command's, so ssh got in.
                Ok(Some(status))
                    if sock.is_none() && status.code().is_some_and(|c| c != SSH_FAILED) =>
                {
                    return Attempt::Up(Box::new(Master {
                        child: None,
                        tracked: None,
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
            if let (Some(sock), None) = (sock, &asking) {
                if ssh.master_up(&self.id, sock, &self.dest).await {
                    return Attempt::Up(Box::new(Master {
                        child: Some(child),
                        tracked,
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
                    // A master killed as it came up may have left its
                    // socket: the server may be gone for good (deleted),
                    // with no next connect to clear it.
                    if let Some(sock) = sock {
                        let _ = std::fs::remove_file(sock);
                    }
                    return Attempt::Stopped;
                }
            }
        }
    }

    /// Watches a live connection until it is stopped or idle, or drops; a
    /// drop leaves its state set. Whether to reconnect: it dropped, it is
    /// still wanted, and what ended it may pass.
    async fn supervise(&mut self, mut master: Master) -> bool {
        let ssh = Arc::clone(&self.ssh);
        // The first beat comes at once and times a round trip, so the
        // latency shows with the connection; then each on its cadence.
        let mut last_measured = None;
        let mut wait = Duration::ZERO;
        loop {
            let exited = tokio::select! {
                // A stop wins over a beat that is due.
                biased;
                _ = &mut self.stop => {
                    self.close(&mut master).await;
                    return false;
                }
                () = exited(&mut master.child) => true,
                () = sleep(wait) => false,
            };
            wait = ssh.cfg.heartbeat;
            let gone = if exited {
                // Reaped: its pid may soon be another process's.
                master.tracked = None;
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
            let retry = gone.error_kind().is_none_or(ErrorKind::retries);
            let reconnect = self.with_entry(|e, m| {
                // The forward went with the master.
                e.forward = None;
                let reconnect = retry && e.wanted();
                let mut gone = gone;
                if let ConnState::Error { retrying, .. } = &mut gone {
                    *retrying = reconnect;
                }
                e.set(&m.events, gone);
                reconnect
            });
            return reconnect.await.unwrap_or(false);
        }
    }

    /// One heartbeat. With a master: `-O check`, and every `latency_every`
    /// a timed `true`. Without one: a timed check command every
    /// `direct_every` while wanted. The first (`last_measured` none) times
    /// one at once. Err: the connection is gone, and the state that
    /// leaves.
    async fn beat(
        &self,
        master: &mut Master,
        last_measured: &mut Option<Instant>,
        wanted: bool,
    ) -> Result<(), ConnState> {
        let cfg = &self.ssh.cfg;
        let first = last_measured.is_none();
        let due = |every| last_measured.is_none_or(|at| at.elapsed() >= every);
        match (self.sock.as_deref(), master.child.as_mut()) {
            (Some(sock), Some(child)) => {
                if !self.ssh.master_up(&self.id, sock, &self.dest).await {
                    let _ = child.kill().await;
                    return Err(death_state(&master.stderr.finish().await, &self.label));
                }
                if due(cfg.latency_every) {
                    *last_measured = Some(Instant::now());
                    // The check passed: a failed measurement isn't a drop.
                    // It asks nothing: should the master drop in between,
                    // ssh would sign in by itself, and a question here
                    // would wait for nobody.
                    let _ = self.measure(&self.ssh.batch(), "true").await;
                }
                Ok(())
            }
            // The one right after the connect runs however it is used.
            _ if first || (wanted && due(cfg.direct_every)) => {
                *last_measured = Some(Instant::now());
                // It asks nothing: a question here would wait for nobody.
                // A sign-in it can't make that way (a password) isn't a
                // drop: the server is there.
                match self.measure(&self.ssh.batch(), DIRECT_CHECK).await {
                    Err(gone) if gone.error_kind() == Some(ErrorKind::AuthFailed) => Ok(()),
                    beat => beat,
                }
            }
            _ => Ok(()),
        }
    }

    /// Times `remote_cmd`, run through `ssh`, and shows the round trip.
    /// Err: it failed, and the state that leaves.
    async fn measure(&self, ssh: &Ssh, remote_cmd: &str) -> Result<(), ConnState> {
        let started = Instant::now();
        let out = ssh
            .exec(&self.id, &self.dest, remote_cmd, None, CHECK_TIMEOUT, false)
            .await
            .map_err(|e| error_state(&e, false))?;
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
        if let Some(sock) = &self.sock {
            let _ = self.ssh.control(&self.id, sock, &self.dest, "exit").await;
        }
        if timeout(STOP_WAIT, child.wait()).await.is_err() {
            let _ = child.kill().await;
            // Killed, it leaves its socket. The link still owns it: the
            // next link for this id waits for this one to end.
            if let Some(sock) = &self.sock {
                let _ = std::fs::remove_file(sock);
            }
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

/// Where a connection that dropped ends: Error when ssh's stderr names a
/// failure, else Disconnected.
fn death_state(stderr: &str, label: &str) -> ConnState {
    match classify(stderr) {
        ErrorKind::Other => ConnState::Disconnected,
        kind => ConnState::Error {
            error: kind,
            message: user_message(kind, label),
            detail: stderr_tail(stderr),
            retrying: false,
        },
    }
}

/// The Error state `err` leaves; `retrying`: a reconnect is coming.
fn error_state(err: &RemoteError, retrying: bool) -> ConnState {
    match err {
        RemoteError::Ssh {
            kind,
            message,
            detail,
        } => ConnState::Error {
            error: *kind,
            message: message.clone(),
            detail: detail.clone(),
            retrying,
        },
        other => ConnState::Error {
            error: other.kind(),
            message: other.to_string(),
            detail: String::new(),
            retrying,
        },
    }
}
