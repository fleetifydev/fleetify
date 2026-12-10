//! Faithful port of `app/services/session_manager.py`. In-memory runtime
//! state + session lifecycle. `attach_git_setup` (worktree/branch) is
//! Phase 2 and telemetry is Phase 4 — both are explicit typed no-ops here
//! (tracing breadcrumb), so the persisted `sessions` row shape stays
//! faithful while those subsystems land later.

use std::collections::HashMap;
use std::sync::OnceLock;

// parking_lot::Mutex is non-poisoning. With panic=unwind (workspace
// Cargo.toml), a panic while holding one of these short guards would, under a
// std::sync::Mutex, POISON it — then every other agent's .lock().unwrap()
// panics in turn, a fleet-wide cascade from one bad task. parking_lot hands
// the next caller the guard instead, containing the failure to that one task.
use parking_lot::Mutex;

use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::config::AppConfig;
use crate::models::session::{Session, SessionCreate};

mod dispatch_chain;
mod git_setup;
mod lifecycle;
mod telemetry;

/// (session_id, status) status-change fan-out powering SSE `/events/status`
/// (parity with `_status_callbacks` + `notify_status`).
#[derive(Clone, Debug)]
pub struct StatusEvent {
    pub session_id: String,
    pub status: String,
}

pub struct SessionManager {
    status_tx: broadcast::Sender<StatusEvent>,
    /// Per-session JSON notices from code that runs outside any turn and
    /// holds no session runtime, such as the terminal-transcript importer:
    /// a connection that follows the session forwards them as they come.
    /// They aren't logged, so a window that connects later doesn't get
    /// them; a turn's frames and the dispatch frames go through the session
    /// runtime instead. Lazily created on first publish/subscribe so
    /// sessions that never need it don't pay for the channel.
    session_tx: Mutex<HashMap<String, broadcast::Sender<serde_json::Value>>>,
    /// Dispatch chain ancestry per session id. When agent A dispatches
    /// to B, B's chain becomes A's chain + [A]. The internal dispatch
    /// endpoint reads this to refuse cycles (target appears in chain)
    /// and cap depth (chain.len() >= MAX_DISPATCH_CHAIN_DEPTH).
    /// Cleared by run_dispatched_task on completion so reused sessions
    /// don't carry stale ancestry forward.
    pub(super) dispatch_chains: Mutex<HashMap<String, Vec<String>>>,
    /// Per session, a hash of the attached servers its agent was last told
    /// about in a message ([`Self::servers_announced`]), for the
    /// agents with no system-prompt slot. In memory only: after a restart
    /// the agent is told again, which is harmless.
    servers_announced: Mutex<HashMap<String, u64>>,
    /// Every status change handed to telemetry, as `(session id, status)`,
    /// for a test to read.
    #[cfg(test)]
    pub(super) reported_status_changes: Mutex<Vec<(String, String)>>,
    /// Every session start handed to telemetry, with what it said, for a
    /// test to read ([`Self::reported_session_starts`]).
    #[cfg(test)]
    pub(super) reported_session_starts: Mutex<Vec<serde_json::Value>>,
}

/// The execution-target columns a new session is created with: its
/// `exec_mode`, and the container or the server it names.
pub(crate) struct ExecColumns {
    pub mode: String,
    pub container_id: Option<String>,
    pub container_workdir: Option<String>,
    pub remote_connection_id: Option<String>,
    pub remote_workdir: Option<String>,
}

/// Resolve the execution-target columns for a create.
///
/// Two inputs can specify a container, and they are not equivalent:
///
///  * the explicit `exec_mode` + `container_id` fields (the orthogonal
///    toggle — this is how a Git/worktree session gets a container), and
///  * a `docker://<id>/<path>` marker in `project_path` (what the pre-0014
///    composer emitted, and what every existing row carries).
///
/// The explicit fields win. The marker is still honoured so the older
/// composer flow and any client that has not been updated keep working
/// instead of silently creating a host session.
pub(crate) fn resolve_exec_columns(data: &SessionCreate) -> ExecColumns {
    use crate::services::exec_target::{parse, ExecTarget};

    // A server session: the create route checked the server and the folder.
    if data.exec_mode.as_deref() == Some("ssh") {
        return ExecColumns {
            mode: "ssh".to_string(),
            container_id: None,
            container_workdir: None,
            remote_connection_id: data.remote_connection_id.clone(),
            remote_workdir: data.remote_workdir.clone(),
        };
    }
    if let Some(mode) = data
        .exec_mode
        .as_deref()
        .filter(|m| m.starts_with("docker"))
    {
        return ExecColumns {
            mode: mode.to_string(),
            container_id: data.container_id.clone(),
            // `docker-run` has no container yet — lifecycle provisioning fills
            // this in. `docker-attach` should carry it from the picker.
            container_workdir: data.container_workdir.clone(),
            remote_connection_id: None,
            remote_workdir: None,
        };
    }
    if let ExecTarget::Container { id, workdir } = parse(&data.project_path) {
        return ExecColumns {
            mode: "docker-attach".to_string(),
            container_id: Some(id),
            container_workdir: Some(workdir),
            remote_connection_id: None,
            remote_workdir: None,
        };
    }
    ExecColumns {
        mode: "host".to_string(),
        container_id: None,
        container_workdir: None,
        remote_connection_id: None,
        remote_workdir: None,
    }
}

impl SessionManager {
    fn new() -> Self {
        let (status_tx, _) = broadcast::channel(256);
        Self {
            status_tx,
            session_tx: Mutex::new(HashMap::new()),
            dispatch_chains: Mutex::new(HashMap::new()),
            servers_announced: Mutex::new(HashMap::new()),
            #[cfg(test)]
            reported_status_changes: Mutex::new(Vec::new()),
            #[cfg(test)]
            reported_session_starts: Mutex::new(Vec::new()),
        }
    }

    /// The session starts handed to telemetry so far, oldest first.
    #[cfg(test)]
    pub(crate) fn reported_session_starts(&self) -> Vec<serde_json::Value> {
        self.reported_session_starts.lock().clone()
    }

    /// Test-only constructor that creates a fresh SessionManager
    /// (separate from the process-wide singleton). Lets each
    /// integration test get its own dispatch_chain map so state
    /// from a sibling test doesn't bleed in. Gated to cfg(test)
    /// only so production code can't accidentally bypass the
    /// singleton.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests() -> Self {
        Self::new()
    }

    /// The hash of the attached servers `session_id`'s agent was last told
    /// about; none when it hasn't been told this run.
    pub fn servers_announced(&self, session_id: &str) -> Option<u64> {
        self.servers_announced.lock().get(session_id).copied()
    }

    /// Record that `session_id`'s agent has been told about the attached
    /// servers hashing to `marker`.
    pub fn set_servers_announced(&self, session_id: &str, marker: u64) {
        self.servers_announced
            .lock()
            .insert(session_id.to_string(), marker);
    }

    pub fn subscribe_status(&self) -> broadcast::Receiver<StatusEvent> {
        self.status_tx.subscribe()
    }

    fn emit_status(&self, session_id: &str, status: &str) {
        let _ = self.status_tx.send(StatusEvent {
            session_id: session_id.to_string(),
            status: status.to_string(),
        });
    }

    /// Subscribe a connection to a session's notices. The returned
    /// receiver yields every `Value` published via `send_to_session_ws`
    /// for the same id. Idempotent + safe to call many times — each
    /// subscriber gets its own receiver.
    pub fn subscribe_session(&self, session_id: &str) -> broadcast::Receiver<serde_json::Value> {
        let mut map = self.session_tx.lock();
        let tx = map.entry(session_id.to_string()).or_insert_with(|| {
            // 256 buffered messages — comfortably above the burst a
            // dispatch_ack + target stream + dispatch_result triplet
            // can produce, and small enough that a runaway publisher
            // can't OOM the process.
            broadcast::channel(256).0
        });
        tx.subscribe()
    }

    /// Publish a notice to every connection that follows `session_id`
    /// right now, such as the importer's `transcript_imported`. Frames of
    /// a turn or of a dispatch go through the session runtime instead
    /// (`Supervisor::publish`), which logs them for a window that
    /// reconnects.
    ///
    /// No-op (best-effort) when no subscribers exist — falls through to
    /// the persisted-message backstop that the renderer reads on next
    /// reload, so dropped notices never lose state.
    pub fn send_to_session_ws(&self, session_id: &str, payload: serde_json::Value) {
        let tx_opt = {
            let map = self.session_tx.lock();
            map.get(session_id).cloned()
        };
        if let Some(tx) = tx_opt {
            let _ = tx.send(payload);
        }
    }
}

/// Process-wide singleton (parity with the module-level `session_manager`).
pub fn session_manager() -> &'static SessionManager {
    static SM: OnceLock<SessionManager> = OnceLock::new();
    SM.get_or_init(SessionManager::new)
}

#[cfg(test)]
mod tests;
