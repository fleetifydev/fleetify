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
    dispatch_chains: Mutex<HashMap<String, Vec<String>>>,
    /// Per session, a hash of the attached servers its agent was last told
    /// about in a message ([`Self::servers_announced`]), for the
    /// agents with no system-prompt slot. In memory only: after a restart
    /// the agent is told again, which is harmless.
    servers_announced: Mutex<HashMap<String, u64>>,
    /// Every status change handed to telemetry, as `(session id, status)`,
    /// for a test to read.
    #[cfg(test)]
    reported_status_changes: Mutex<Vec<(String, String)>>,
    /// Every session start handed to telemetry, with what it said, for a
    /// test to read ([`Self::reported_session_starts`]).
    #[cfg(test)]
    reported_session_starts: Mutex<Vec<serde_json::Value>>,
}

/// The `exec_mode` / `container_id` / `container_workdir` triple a new
/// session is created with.
pub(crate) struct ExecColumns {
    pub mode: String,
    pub container_id: Option<String>,
    pub container_workdir: Option<String>,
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
        };
    }
    if let ExecTarget::Container { id, workdir } = parse(&data.project_path) {
        return ExecColumns {
            mode: "docker-attach".to_string(),
            container_id: Some(id),
            container_workdir: Some(workdir),
        };
    }
    ExecColumns {
        mode: "host".to_string(),
        container_id: None,
        container_workdir: None,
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
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self::new()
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

    /// Max depth a single dispatch chain can reach. Counts every hop
    /// from the originating session — agent A → B → C is depth 2 (chain
    /// is `[A, B]` when C is evaluated). Tuned to match the Python
    /// `_MAX_DISPATCH_CHAIN_DEPTH`.
    pub const MAX_DISPATCH_CHAIN_DEPTH: usize = 5;

    /// Set the ancestry chain on `session_id`. Read by the internal
    /// dispatch endpoint to refuse cycles / depth overflow before the
    /// target's bridge spawns.
    pub fn set_dispatch_chain(&self, session_id: &str, chain: Vec<String>) {
        self.dispatch_chains
            .lock()
            .insert(session_id.to_string(), chain);
    }

    pub fn get_dispatch_chain(&self, session_id: &str) -> Vec<String> {
        self.dispatch_chains
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn clear_dispatch_chain(&self, session_id: &str) {
        self.dispatch_chains.lock().remove(session_id);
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

    /// Faithful with `attach_git_setup` (worktree.py): worktree-on →
    /// `fleet/<slug>-<id>` worktree under `<repo>/.fleetify-worktrees/`,
    /// worktree-off → carved (or reused) `fleet/<slug>-<id>` branch in the
    /// main repo. Failures are non-fatal (parity).
    ///
    /// Init policy on a non-git folder:
    ///   • `use_worktree=true`  → eager init. `ensure_worktree` below
    ///     calls `ensure_git_repo` internally (git init -b main + identity
    ///     + .gitignore + initial commit) and then carves
    ///     `.fleetify-worktrees/<id>/` on the carved `fleet/<slug>-<id>`
    ///     branch. The user explicitly opted in to worktree isolation,
    ///     so materialising it at session-create time honours that
    ///     choice and lets multi-session work in the same folder be
    ///     parallel from the first send.
    ///   • `use_worktree=false` → deferred. Skip every git op here;
    ///     the Create-PR dispatcher (`git::create_pr_via_gh` /
    ///     `ensure_repo_for_link`) materialises init + the first carve
    ///     when the user actually opens a PR. Avoids littering the
    ///     folder with a half-empty repo for sessions that never
    ///     produce a PR.
    /// `checkout_branch`: Git-mode branch pick — worktree-on sessions check
    /// out this branch in the carved worktree instead of an auto `fleet/…`
    /// one (create-time only; the PATCH-upgrade path passes `None`).
    ///
    /// A terminal-linked row (`cli_sessions::is_terminal_linked`), such as
    /// one the poller surfaced, gets nothing here, not even the planned name.
    pub(crate) async fn attach_git_setup(
        &self,
        pool: &SqlitePool,
        session: &Session,
        checkout_branch: Option<&str>,
    ) {
        let is_staff = session.title.trim().eq_ignore_ascii_case("staff agent");
        if session.project_path.is_empty() || is_staff {
            return;
        }
        // A session that runs in a terminal works in a folder of the user's
        // own, where Fleetify sets up no git and carves no branch
        // (`cli_sessions::linked_folder_in`). So it plans none either: the
        // name would show in the breadcrumb and the preview card as the
        // branch the session is on.
        if crate::services::cli_sessions::is_terminal_linked(session) {
            tracing::info!(
                session_id = %session.id,
                "session.git_setup.skipped (terminal session)"
            );
            return;
        }
        // Host git can only act on a host checkout.
        //
        // This is NOT simply "skip when containerised". A `docker-run`
        // session bind-mounts a HOST directory into the container, so its
        // project_path is a real host path and host git is exactly right —
        // that is what makes the container orthogonal to Git rather than
        // mutually exclusive with it. Only `docker-attach` (the files live
        // inside a container we did not create) and unexecutable targets are
        // excluded; there, `git -C docker://…` would be the bug, and even the
        // no-carve branch below would record a branch name for a repo the
        // host cannot see.
        if !session.has_host_workspace() {
            tracing::info!(
                session_id = %session.id,
                project = %session.project_path,
                exec_mode = %session.exec_mode,
                "session.git_setup.skipped (no host workspace)"
            );
            return;
        }
        use crate::services::worktree;
        let label = if session.title.trim().is_empty() {
            "session".to_string()
        } else {
            session.title.clone()
        };
        // Worktree OFF: record the planned branch NAME only — never carve a real
        // branch at session-create (spec §5.1 C3). Works in every git state (no
        // .git, git + main, already on a branch, …); the Create-PR dispatcher
        // materialises git + carves `worktree_branch` when the user opens a PR.
        // The name is deterministic from (label, session id), so the displayed
        // name always matches what Create PR will carve.
        if !session.use_worktree {
            let branch = worktree::compute_branch_name(Some(&label), &session.id);
            let _ = sqlx::query("UPDATE sessions SET worktree_branch = ? WHERE id = ?")
                .bind(&branch)
                .bind(&session.id)
                .execute(pool)
                .await;
            tracing::info!(session_id=%session.id, %branch,
                "session.branch.name_recorded (no carve)");
            return;
        }
        // Worktree ON: eager init + carve so multi-session work in the same
        // folder is parallel from the first send. The user explicitly opted in.
        match worktree::ensure_worktree(
            &session.project_path,
            &session.id,
            Some(&label),
            None,
            checkout_branch,
        )
        .await
        {
            Ok((path, branch)) => {
                let _ = sqlx::query(
                    "UPDATE sessions SET worktree_path = ?, worktree_branch = ? \
                     WHERE id = ?",
                )
                .bind(&path)
                .bind(&branch)
                .bind(&session.id)
                .execute(pool)
                .await;
                tracing::info!(session_id=%session.id, %path, %branch,
                    "session.worktree.attached");
            }
            Err(e) => tracing::info!(session_id=%session.id, reason=%e.0,
                "session.git_setup.skipped"),
        }
    }

    /// Tell telemetry that a session started (`session_start`): the row `s`
    /// as it is, under `title`, as of `started_at`. The routers send a new
    /// session's start themselves, where the full row is in scope; this is
    /// for a row that starts being reported later, a terminal's that the
    /// user adopts (`cli_sessions::guard::mark_adopted`).
    ///
    /// Fire-and-forget, as [`Self::report_status_change`] is.
    pub(crate) fn report_session_start(
        &self,
        s: &Session,
        title: Option<&str>,
        started_at: chrono::DateTime<chrono::Utc>,
    ) {
        #[cfg(test)]
        self.reported_session_starts.lock().push(serde_json::json!({
            "session_id": s.id,
            "tool": s.tool,
            "model": s.model_name,
            "status": s.status,
            "title": title,
            "project_path": s.project_path,
            "started_at": started_at.to_rfc3339(),
        }));
        let (sid, tool, model, status, project) = (
            s.id.clone(),
            s.tool.clone(),
            s.model_name.clone(),
            s.status.clone(),
            s.project_path.clone(),
        );
        let title = title.map(str::to_string);
        tokio::spawn(async move {
            let _ = crate::services::telemetry::emit_session_start(
                &sid,
                &tool,
                model.as_deref(),
                &status,
                title.as_deref(),
                Some(&project),
                started_at,
            )
            .await;
        });
    }

    /// Tell telemetry that a session's status changed.
    /// Currently dispatches `status_change` events (session_start +
    /// session_stop live on the routers since they need extra context, and
    /// an adopted terminal session's start goes through
    /// [`Self::report_session_start`]).
    /// Fire-and-forget — the outbox absorbs the write and the WS client
    /// drains it on its own schedule.
    ///
    /// Not for a row telemetry never heard of ([`Self::is_reported`]). This
    /// is the one place a status change is reported from, so no caller has
    /// to ask first: the row's status and the renderer's event are the
    /// caller's, and happen either way.
    async fn report_status_change(&self, pool: &SqlitePool, session_id: &str, status: &str) {
        if !Self::is_reported(pool, session_id).await {
            return;
        }
        #[cfg(test)]
        self.reported_status_changes
            .lock()
            .push((session_id.to_string(), status.to_string()));
        let sid = session_id.to_string();
        let st = status.to_string();
        tokio::spawn(async move {
            let _ =
                crate::services::telemetry::emit_status_change(&sid, &st, chrono::Utc::now()).await;
        });
    }

    /// Whether telemetry is told what happens to a session.
    ///
    /// It isn't for a row the poller surfaced from a terminal, or from
    /// Claude's background supervisor, that the user has not sent to from
    /// Fleetify (`cli_sessions::is_unadopted`). Fleetify shows such a row,
    /// but no session start was ever sent for it: the session is the
    /// user's own, and it stays out of telemetry until they bring it into
    /// Fleetify with a first turn, which sends its session start. A status
    /// change is still possible before that, from Stop, Start, Restart or
    /// Reset on the row.
    ///
    /// A session without a row is reported, as it always was. When the row
    /// can't be read, nothing is: a status change that goes missing costs
    /// less than one that is sent for a session of the user's own.
    async fn is_reported(pool: &SqlitePool, session_id: &str) -> bool {
        let unadopted: Result<Option<i64>, sqlx::Error> = sqlx::query_scalar(&format!(
            "SELECT {} FROM sessions WHERE id = ?",
            crate::services::cli_sessions::UNADOPTED_SQL
        ))
        .bind(session_id)
        .fetch_optional(pool)
        .await;
        match unadopted {
            Ok(unadopted) => unadopted != Some(1),
            Err(e) => {
                tracing::warn!(
                    session_id = %session_id,
                    "could not tell whether telemetry knows this session, \
                     so its status change is not reported: {e}"
                );
                false
            }
        }
    }

    /// Parity with `create_session`: command = `${cmd} ${args…}` from
    /// config.agents, else the raw tool name (custom agent).
    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        pool: &SqlitePool,
        cfg: &AppConfig,
        data: &SessionCreate,
        user_id: Option<&str>,
    ) -> anyhow::Result<Session> {
        let command = match cfg.agents.get(&data.tool) {
            Some(a) => {
                let mut c = a.command.clone();
                if !a.args.is_empty() {
                    c.push(' ');
                    c.push_str(&a.args.join(" "));
                }
                c.trim().to_string()
            }
            None => data.tool.clone(),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let created_at = chrono::Utc::now().to_rfc3339();
        let exec = resolve_exec_columns(data);
        let container_source = data
            .container_source
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "image".to_string());

        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              claude_session_id,model_name,permission_mode,session_mode,\
              agent_template,account_id,origin,user_id,pinned,order_idx,created_at,notes,effort,budget_used,\
              exec_mode,container_id,container_workdir,container_image,container_mount_credentials,\n              container_source,container_file,container_service) \
             VALUES (?,?,?,?,?,?,'stopped',?,?,?,?,?,?,?,?,?,0,0,?,?,?,0.0,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(&data.title)
        .bind(&data.project_path)
        .bind(&data.group_path)
        .bind(&data.tool)
        .bind(&command)
        .bind(data.use_worktree)
        .bind(&data.claude_session_id)
        .bind(&data.model_name)
        .bind(&data.permission_mode)
        .bind(&data.session_mode)
        .bind(&data.agent_template)
        .bind(&data.account_id)
        .bind(&data.origin)
        .bind(user_id)
        .bind(&created_at)
        .bind(&data.notes)
        .bind(&data.effort)
        .bind(&exec.mode)
        .bind(&exec.container_id)
        .bind(&exec.container_workdir)
        .bind(&data.container_image)
        // Compose starts its own services, so no sign-in copy is made there.
        // Forcing the flag off at the source of truth keeps the pre-flight
        // from later reporting "credentials bridged" for a copy that never
        // happened.
        .bind(data.container_mount_credentials.unwrap_or(false) && container_source != "compose")
        .bind(&container_source)
        .bind(&data.container_file)
        .bind(&data.container_service)
        .execute(pool)
        .await?;

        let mut session: Session =
            sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
                .bind(&id)
                .fetch_one(pool)
                .await?;

        self.attach_git_setup(pool, &session, data.base_branch.as_deref())
            .await;
        // Persist any worktree fields attach_git_setup set (none in Phase 1c).
        session = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_one(pool)
            .await?;

        tracing::info!(session_id = %id, tool = %session.tool, "session.created");
        // session_start telemetry fires from routers::sessions::create_session
        // where the full row is in scope (title + project_path + …).
        Ok(session)
    }

    /// Parity with `stop_session`: (Phase 1d aborts the live bridge) →
    /// status=stopped + telemetry.
    pub async fn stop_session(&self, pool: &SqlitePool, session_id: &str) -> anyhow::Result<()> {
        // Phase 1d: proc.terminate()/kill + bridge.abort() here.
        sqlx::query("UPDATE sessions SET status = 'stopped' WHERE id = ?")
            .bind(session_id)
            .execute(pool)
            .await?;
        self.emit_status(session_id, "stopped");
        self.report_status_change(pool, session_id, "stopped").await;
        Ok(())
    }

    /// Parity with `update_status`: status + last_accessed + telemetry +
    /// notify (SSE).
    pub async fn update_status(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        status: &str,
    ) -> anyhow::Result<()> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("UPDATE sessions SET status = ?, last_accessed = ? WHERE id = ?")
            .bind(status)
            .bind(&now)
            .bind(session_id)
            .execute(pool)
            .await?;
        self.emit_status(session_id, status);
        self.report_status_change(pool, session_id, status).await;
        Ok(())
    }

    /// Compare-and-set a session's status: `from` becomes `to` only when
    /// the row still holds `from`. A changed row is pushed to the status
    /// SSE, but never reported as `status_change` telemetry: the
    /// `waiting` moves this carries aren't in the documented set.
    /// Returns whether a row changed.
    pub async fn swap_status(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        from: &str,
        to: &str,
    ) -> anyhow::Result<bool> {
        let now = chrono::Utc::now().to_rfc3339();
        let changed = sqlx::query(
            "UPDATE sessions SET status = ?, last_accessed = ? WHERE id = ? AND status = ?",
        )
        .bind(to)
        .bind(&now)
        .bind(session_id)
        .bind(from)
        .execute(pool)
        .await?
        .rows_affected()
            > 0;
        if changed {
            self.emit_status(session_id, to);
        }
        Ok(changed)
    }
}

/// Process-wide singleton (parity with the module-level `session_manager`).
pub fn session_manager() -> &'static SessionManager {
    static SM: OnceLock<SessionManager> = OnceLock::new();
    SM.get_or_init(SessionManager::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn subscribe_session_delivers_published_payloads_in_order() {
        let sm = SessionManager::new();
        let mut rx = sm.subscribe_session("s1");
        sm.send_to_session_ws("s1", json!({"type": "dispatch_ack", "task": "a"}));
        sm.send_to_session_ws("s1", json!({"type": "dispatch_result", "success": true}));
        let first = rx.recv().await.unwrap();
        let second = rx.recv().await.unwrap();
        assert_eq!(first["type"], "dispatch_ack");
        assert_eq!(first["task"], "a");
        assert_eq!(second["type"], "dispatch_result");
        assert_eq!(second["success"], true);
    }

    #[tokio::test]
    async fn send_to_session_without_subscriber_is_a_silent_noop() {
        let sm = SessionManager::new();
        // No subscriber → send drops the payload without panicking.
        // This is the on-reload-backstop path: persisted messages
        // are still the source of truth when no live WS is mounted.
        sm.send_to_session_ws("nobody", json!({"type": "ignored"}));
    }

    #[tokio::test]
    async fn multiple_subscribers_each_receive_their_own_copy() {
        let sm = SessionManager::new();
        let mut a = sm.subscribe_session("s2");
        let mut b = sm.subscribe_session("s2");
        sm.send_to_session_ws("s2", json!({"event": "x"}));
        let from_a = a.recv().await.unwrap();
        let from_b = b.recv().await.unwrap();
        assert_eq!(from_a, from_b);
        assert_eq!(from_a["event"], "x");
    }

    #[tokio::test]
    async fn sessions_are_isolated_from_each_other() {
        let sm = SessionManager::new();
        let mut rx_one = sm.subscribe_session("one");
        let mut rx_two = sm.subscribe_session("two");
        sm.send_to_session_ws("one", json!({"to": "one"}));
        let m = rx_one.recv().await.unwrap();
        assert_eq!(m["to"], "one");
        // "two" must not see "one"'s payload — use try_recv to avoid hanging.
        assert!(rx_two.try_recv().is_err());
    }

    /// A row with only the NOT NULL columns of `sessions` that have no
    /// default, surfaced from `origin` when it has one.
    async fn insert_row(pool: &SqlitePool, id: &str, origin: Option<&str>, adopted: bool) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,status,created_at,origin,adopted_at) \
             VALUES (?,?,'claude-code','claude-code','running','2026-01-01T00:00:00Z',?,?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .bind(adopted.then_some("2026-01-02T00:00:00Z"))
        .execute(pool)
        .await
        .expect("insert session row");
    }

    async fn status_of(pool: &SqlitePool, id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("the row exists")
    }

    /// A row surfaced from a terminal that the user never sent to from
    /// Fleetify was never reported to telemetry: no session start was sent
    /// for it. Stop, start, restart and reset from the UI still change its
    /// status. The row and the renderer follow; telemetry hears nothing.
    #[tokio::test]
    async fn a_status_change_of_a_surfaced_row_nobody_adopted_is_not_reported() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let sm = SessionManager::for_tests();
        insert_row(&pool, "terminal", Some("cli"), false).await;
        insert_row(&pool, "background", Some("claude-bg"), false).await;
        let mut events = sm.subscribe_status();

        for id in ["terminal", "background"] {
            sm.stop_session(&pool, id).await.unwrap();
            assert_eq!(status_of(&pool, id).await, "stopped", "{id}");
            let event = events.try_recv().expect("the renderer is told");
            assert_eq!(
                (event.session_id.as_str(), event.status.as_str()),
                (id, "stopped")
            );

            sm.update_status(&pool, id, "idle").await.unwrap();
            assert_eq!(status_of(&pool, id).await, "idle", "{id}");
            let event = events.try_recv().expect("the renderer is told");
            assert_eq!(
                (event.session_id.as_str(), event.status.as_str()),
                (id, "idle")
            );
        }

        assert_eq!(*sm.reported_status_changes.lock(), []);
    }

    /// Every other row is reported as before: one of Fleetify's own, a
    /// surfaced row from its first turn on, and a row of Fleetify's own
    /// that a terminal had open (it is linked, not surfaced).
    #[tokio::test]
    async fn a_status_change_of_any_other_row_is_reported() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let sm = SessionManager::for_tests();
        insert_row(&pool, "own", None, false).await;
        insert_row(&pool, "adopted", Some("cli"), true).await;
        insert_row(&pool, "adopted-bg", Some("claude-bg"), true).await;
        insert_row(&pool, "seen", None, false).await;
        sqlx::query(
            "UPDATE sessions SET external_seen_at = '2026-01-03T00:00:00Z' WHERE id = 'seen'",
        )
        .execute(&pool)
        .await
        .unwrap();

        // So is a session that has no row (any more), as it always was.
        for id in ["own", "adopted", "adopted-bg", "seen", "no-such-row"] {
            sm.update_status(&pool, id, "idle").await.unwrap();
            sm.stop_session(&pool, id).await.unwrap();
        }

        let told = |id: &str| {
            [
                (id.to_string(), "idle".to_string()),
                (id.to_string(), "stopped".to_string()),
            ]
        };
        assert_eq!(
            *sm.reported_status_changes.lock(),
            [
                told("own"),
                told("adopted"),
                told("adopted-bg"),
                told("seen"),
                told("no-such-row")
            ]
            .concat()
        );
    }

    /// A row becomes one telemetry hears of when it is adopted, which a
    /// turn does before its first status change.
    #[tokio::test]
    async fn a_surfaced_row_is_reported_from_its_adoption_on() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        let sm = SessionManager::for_tests();
        insert_row(&pool, "terminal", Some("cli"), false).await;

        sm.update_status(&pool, "terminal", "idle").await.unwrap();
        sqlx::query(
            "UPDATE sessions SET adopted_at = '2026-01-02T00:00:00Z' WHERE id = 'terminal'",
        )
        .execute(&pool)
        .await
        .unwrap();
        sm.update_status(&pool, "terminal", "running")
            .await
            .unwrap();

        assert_eq!(
            *sm.reported_status_changes.lock(),
            [("terminal".to_string(), "running".to_string())]
        );
    }

    #[test]
    fn dispatch_chain_set_get_clear_round_trip() {
        let sm = SessionManager::new();
        assert!(sm.get_dispatch_chain("x").is_empty());
        sm.set_dispatch_chain("x", vec!["a".into(), "b".into()]);
        assert_eq!(
            sm.get_dispatch_chain("x"),
            vec!["a".to_string(), "b".to_string()],
        );
        sm.clear_dispatch_chain("x");
        assert!(sm.get_dispatch_chain("x").is_empty());
        // Clearing a chain that was never set is a no-op.
        sm.clear_dispatch_chain("never-set");
    }

    #[test]
    fn dispatch_chain_max_depth_constant_matches_python_default() {
        assert_eq!(SessionManager::MAX_DISPATCH_CHAIN_DEPTH, 5);
    }
}
