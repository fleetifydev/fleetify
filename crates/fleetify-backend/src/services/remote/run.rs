//! The server runs of each session's turn: what a turn that runs on a
//! server ([`RunContext`]) settled before its agent starts, and the agents
//! it started there ([`AgentRun`]).
//!
//! The registry is process-wide, as `turn_scope`'s is: a bridge and a
//! dispatched turn have no `AppState` at hand.
//!
//! - **Register.** A turn on a server registers its context before its
//!   bridge is built ([`register`]); the bridge finds it with [`current`]
//!   and starts its agent through [`spawn_agent`]. A marker in a
//!   session's folder alone runs nothing.
//! - **Stop.** The runs follow the turn's [`TurnScope`]: Stop, Interrupt
//!   and the scope guard's drop at the turn's end all halt it, which stops
//!   them, with no change to the interrupt paths. Dropping the
//!   [`RunTurnGuard`] stops them too, and Disconnect in Settings stops
//!   every run on that server first ([`stop_runs_on`]).
//! - **Pending kills.** A kill that couldn't reach the server (it dropped)
//!   is kept, and finished before the next launch on that server
//!   ([`finish_pending_kills`]) and whenever the connection comes back
//!   ([`finish_kills_on_connect`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

use super::agent_run::{self, AgentLaunch, AgentRun};
use super::exec::{kill_call, Reach, KILL_WAIT};
use super::manager::{Lease, RemoteManager};
use super::model::{Policy, RemoteConnection};
use super::platform::{shell_of, WinLogin};
use super::probe::WinLaunch;
use super::profiles::RemoteProfile;
use super::state::{ConnState, RemoteEvent};
use super::win;
use crate::services::turn_scope::TurnScope;

/// What a bridge says when it finds no context for its server turn.
pub const NOT_READY: &str = "This session's server isn't ready. Send your message again.";
/// Longest [`stop_runs_on`] waits for its kills.
const STOP_WAIT: Duration = Duration::from_secs(10);
/// Most pending kills kept per server; the oldest go first.
const PENDING_MAX: usize = 64;

/// What a turn on a server settled before its agent starts. No `Debug`
/// (`forwarded_env` holds a secret) and no `Clone` (it holds the turn's
/// lease).
pub struct RunContext {
    pub session_id: String,
    pub connection: RemoteConnection,
    /// The folder on the server the agent runs in.
    pub workdir: String,
    /// The server's home and login `PATH`, from the turn's check.
    pub home: String,
    pub path: String,
    /// None for an API agent, which runs here.
    pub profile: Option<&'static RemoteProfile>,
    /// The agent's binary on the server.
    pub binary: Option<String>,
    /// The server side of the reverse forward to the tunnel listener, when
    /// it is open.
    pub tunnel_port: Option<u16>,
    /// The API key the agent gets from this machine (§9.4), when any.
    pub forwarded_env: Vec<(String, String)>,
    pub lease: Lease,
    /// How the agent starts on a Windows server; none on POSIX.
    pub windows: Option<WinRun>,
}

/// How an agent starts on a Windows server, from the turn's check: the
/// shell sshd runs commands through, the agent's program (its `.exe`, or
/// `node.exe` with the npm shim's script; none when it is neither), and
/// Git for Windows' `bash.exe`, which Claude Code needs there.
#[derive(Clone, Debug)]
pub struct WinRun {
    pub login: WinLogin,
    pub launch: Option<WinLaunch>,
    pub git_bash: Option<String>,
}

impl RunContext {
    /// The tunnel's address on the server, `http://127.0.0.1:<port>`, when
    /// the forward is open: what Fleetify's MCP entries for the agent there
    /// point at.
    pub fn tunnel_base(&self) -> Option<String> {
        self.tunnel_port
            .map(|port| format!("http://127.0.0.1:{port}"))
    }
}

struct Entry {
    ctx: Arc<RunContext>,
    runs: Vec<AgentRun>,
    generation: u64,
    /// The turn was stopped: no agent starts any more.
    halted: bool,
    /// What says why it ends ([`Entry::reach`]).
    scope: Option<TurnScope>,
}

impl Entry {
    /// How far stopping its runs goes: to everything they started once the
    /// user stopped the turn. One that just ends leaves what its agent left
    /// running on purpose, as on this machine.
    fn reach(&self) -> Reach {
        match &self.scope {
            Some(scope) if scope.was_stopped() => Reach::Everything,
            _ => Reach::Group,
        }
    }
}

/// session id → its turn on a server.
fn entries() -> MutexGuard<'static, HashMap<String, Entry>> {
    static MAP: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The runs a server's kills didn't reach, and how far each was to go.
type Pending = Vec<(String, Reach)>;

/// connection id → the runs whose kill didn't reach it.
fn pending() -> MutexGuard<'static, HashMap<String, Pending>> {
    static MAP: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Holds a turn's context registered. Dropping it stops the turn's runs
/// and takes the context out, unless a later turn's has taken its place.
pub struct RunTurnGuard {
    session_id: String,
    generation: u64,
    watcher: Option<JoinHandle<()>>,
}

impl Drop for RunTurnGuard {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
        let removed = {
            let mut map = entries();
            if map
                .get(&self.session_id)
                .is_some_and(|e| e.generation == self.generation)
            {
                map.remove(&self.session_id)
            } else {
                None
            }
        };
        if let Some(entry) = removed {
            let reach = entry.reach();
            stop_all(entry.runs, reach);
        }
    }
}

/// Registers `ctx` as its session's turn on a server, in place of (and
/// stopping) any earlier one, until the guard is dropped. With `scope`,
/// the turn's runs stop once it halts.
pub fn register(ctx: RunContext, scope: Option<TurnScope>) -> RunTurnGuard {
    let session_id = ctx.session_id.clone();
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    let old = entries().insert(
        session_id.clone(),
        Entry {
            ctx: Arc::new(ctx),
            runs: Vec::new(),
            generation,
            halted: false,
            scope: scope.clone(),
        },
    );
    if let Some(old) = old {
        let reach = old.reach();
        stop_all(old.runs, reach);
    }
    let watcher = scope.and_then(|scope| {
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let sid = session_id.clone();
        Some(runtime.spawn(async move {
            scope.halted().await;
            halt(&sid, generation);
        }))
    });
    RunTurnGuard {
        session_id,
        generation,
        watcher,
    }
}

/// The context of `session_id`'s turn on a server, if it has one.
pub fn current(session_id: &str) -> Option<Arc<RunContext>> {
    entries().get(session_id).map(|e| Arc::clone(&e.ctx))
}

/// Stages and starts the agent of `session_id`'s turn on its server
/// ([`agent_run::start`]): its ssh, for the bridge to spawn. The run stops
/// with the turn. Fails with [`NOT_READY`] when the session has no turn on
/// a server, or it was stopped. On a Windows server the agent starts as
/// the program the check found ([`windows_launch`]): this is the only
/// place the bridges' program and arguments are rewritten.
pub async fn spawn_agent(session_id: &str, launch: AgentLaunch<'_>) -> anyhow::Result<Command> {
    let not_ready = || anyhow::anyhow!(NOT_READY);
    let (ctx, generation) = {
        let map = entries();
        let entry = map
            .get(session_id)
            .filter(|e| !e.halted)
            .ok_or_else(not_ready)?;
        (Arc::clone(&entry.ctx), entry.generation)
    };
    let (program, args, envs);
    let launch = match &ctx.windows {
        None => launch,
        Some(w) => {
            (program, args, envs) = windows_launch(&ctx, w, &launch)?;
            AgentLaunch {
                program: &program,
                args: &args,
                envs: &envs,
                ..launch
            }
        }
    };
    let mgr = RemoteManager::global().ok_or_else(not_ready)?;
    let lease = ctx.lease.another();
    let (cmd, run) = agent_run::start(&mgr, &lease, launch)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let mut map = entries();
    match map
        .get_mut(session_id)
        .filter(|e| e.generation == generation && !e.halted)
    {
        Some(entry) => {
            entry.runs.push(run);
            Ok(cmd)
        }
        None => {
            // The turn ended or was stopped while the run was staged.
            drop(map);
            drop(run);
            Err(not_ready())
        }
    }
}

/// A Windows launch: the program, its arguments, and the env it gets.
type WinStart = (String, Vec<String>, Vec<(String, String)>);

/// The program, arguments and env `launch` starts with on a Windows
/// server: the check's program, with the npm shim's script first among
/// the arguments when there is one, never cmd; and Git for Windows'
/// `bash.exe` named for an agent that needs it. Refused when the agent
/// isn't a program Fleetify knows how to start there (the preflight
/// normally says so first), or its command line is past Windows' limit.
fn windows_launch(
    ctx: &RunContext,
    w: &WinRun,
    launch: &AgentLaunch<'_>,
) -> anyhow::Result<WinStart> {
    let server = &ctx.connection.name;
    let Some(how) = &w.launch else {
        let agent = ctx.profile.map_or("the agent", |p| p.label);
        anyhow::bail!(
            "Fleetify can't start {agent} on {server}: it isn't installed as a program Fleetify \
             knows how to start. Reinstall it with its Windows installer or with npm."
        );
    };
    let args: Vec<String> = how
        .entry
        .iter()
        .cloned()
        .chain(launch.args.iter().cloned())
        .collect();
    let mut envs = launch.envs.to_vec();
    if let Some(bash) = w
        .git_bash
        .as_ref()
        .filter(|_| ctx.profile.is_some_and(|p| p.needs_git_bash))
    {
        envs.push(("CLAUDE_CODE_GIT_BASH_PATH".to_owned(), bash.clone()));
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if win::cmdline(&how.program, &words).encode_utf16().count() > win::CMDLINE_MAX {
        anyhow::bail!(
            "The agent's instructions are too long to start it on {server}: Windows allows \
             32,767 characters on a command line."
        );
    }
    Ok((how.program.clone(), args, envs))
}

/// Stops the runs of `session_id`'s turn, which was aborted: by the user,
/// or by its time limit. The turn stays registered.
pub fn stop_runs(session_id: &str) {
    let stopped = entries()
        .get_mut(session_id)
        .map(|e| (std::mem::take(&mut e.runs), e.reach()));
    if let Some((runs, reach)) = stopped {
        stop_all(runs, reach);
    }
}

/// Stops every run on connection `connection_id`, and all they started, and
/// waits for their kills, 10 s at most: Disconnect sends them before it closes the master. How
/// many it stopped.
pub async fn stop_runs_on(connection_id: &str) -> usize {
    let runs: Vec<AgentRun> = entries()
        .values_mut()
        .filter(|e| e.ctx.connection.id == connection_id)
        .flat_map(|e| std::mem::take(&mut e.runs))
        .collect();
    let stopped = runs.len();
    let kills: Vec<JoinHandle<()>> = runs
        .into_iter()
        .filter_map(|mut run| run.stop_task(Reach::Everything))
        .collect();
    let _ = tokio::time::timeout(STOP_WAIT, futures_util::future::join_all(kills)).await;
    stopped
}

/// Whether `session_id`'s turn runs under an `ask` server, where "Always
/// allow" is neither offered nor honoured.
pub fn forbids_always(session_id: &str) -> bool {
    policy_of(session_id) == Some(Policy::Ask)
}

/// The policy of the server `session_id`'s turn runs on.
pub fn policy_of(session_id: &str) -> Option<Policy> {
    entries().get(session_id).map(|e| e.ctx.connection.policy)
}

/// Notes run `run_id` on `connection_id` as one whose kill, as far as
/// `reach`, didn't reach the server.
pub(super) fn note_pending_kill(connection_id: &str, run_id: &str, reach: Reach) {
    let mut map = pending();
    let runs = map.entry(connection_id.to_owned()).or_default();
    if !runs.iter().any(|(id, _)| id == run_id) {
        runs.push((run_id.to_owned(), reach));
    }
    let excess = runs.len().saturating_sub(PENDING_MAX);
    runs.drain(..excess);
}

/// Whether a kill on `connection_id` is still to be done.
pub fn has_pending_kills(connection_id: &str) -> bool {
    pending()
        .get(connection_id)
        .is_some_and(|runs| !runs.is_empty())
}

/// Sends the kills still pending on the lease's server, in its shell; one
/// that fails again stays pending, and all of them do when the server
/// can't be asked which shell it speaks.
pub async fn finish_pending_kills(mgr: &Arc<RemoteManager>, lease: &Lease) {
    let runs = pending().remove(lease.connection_id()).unwrap_or_default();
    if runs.is_empty() {
        return;
    }
    let shell = match shell_of(mgr, lease).await {
        Ok(shell) => shell,
        Err(err) => {
            for (run_id, reach) in &runs {
                note_pending_kill(lease.connection_id(), run_id, *reach);
            }
            // The kind alone: the message names the server.
            tracing::debug!(error = ?err.kind(), "remote: pending kills wait for the server's shell");
            return;
        }
    };
    let kills = runs.into_iter().map(|(run_id, reach)| async move {
        let (cmd, script) = kill_call(shell, &run_id, reach);
        let done = mgr.run_quiet(lease, &cmd, Some(script), KILL_WAIT).await;
        if !matches!(&done, Ok(out) if !out.ssh_failed()) {
            note_pending_kill(lease.connection_id(), &run_id, reach);
        }
    });
    futures_util::future::join_all(kills).await;
}

/// Finishes a server's pending kills each time its connection comes up,
/// for as long as `mgr` lives.
pub fn finish_kills_on_connect(mgr: &Arc<RemoteManager>) {
    let mut events = mgr.subscribe();
    let weak = Arc::downgrade(mgr);
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(RemoteEvent::State {
                    id,
                    state: ConnState::Connected { .. },
                }) => {
                    if !has_pending_kills(&id) {
                        continue;
                    }
                    let Some(mgr) = weak.upgrade() else {
                        return;
                    };
                    tokio::spawn(async move {
                        if let Some(lease) = mgr.lease_connected(&id).await {
                            finish_pending_kills(&mgr, &lease).await;
                        }
                    });
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
}

/// The turn `generation` of `session_id` was stopped: its runs stop, and
/// no agent starts any more.
fn halt(session_id: &str, generation: u64) {
    let (runs, reach) = {
        let mut map = entries();
        match map
            .get_mut(session_id)
            .filter(|e| e.generation == generation)
        {
            Some(entry) => {
                entry.halted = true;
                (std::mem::take(&mut entry.runs), entry.reach())
            }
            None => return,
        }
    };
    stop_all(runs, reach);
}

fn stop_all(runs: Vec<AgentRun>, reach: Reach) {
    for mut run in runs {
        run.stop(reach);
    }
}
