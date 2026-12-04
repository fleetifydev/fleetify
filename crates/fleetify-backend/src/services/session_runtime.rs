//! The session runtime as the backend hosts it: where its log lives, what
//! happens to a log file that can't be opened, what start-up does with the
//! turns the last run left in flight, and the driver that runs a session's
//! turns through the agent bridges.
//!
//! The runtime (`fleetify_session_runtime`) gives every session one actor
//! that owns its turn, its queue of sends and its prompts, so a turn belongs
//! to the app, not to the connection that started it.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_session_runtime::{
    ControlOp, FailStage, LogStore, PromptBook, PromptSpec, SessionState, Supervisor, TurnContext,
    TurnDriver, TurnEnd, TurnInput,
};
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use crate::bridges::permission::{subject, PermissionHandler, PromptSource, Subject};
use crate::bridges::AnyBridge;
use crate::models::session::Session;
use crate::routers::AppState;
use crate::services::exec_target::ExecTarget;
use crate::services::turn_scope::{self, TurnAsker};
use crate::session_manager::SessionManager;

/// Written into the transcript of a session whose turn was cut off because
/// the app closed while it ran.
pub const INTERRUPTED_NOTICE: &str =
    "Fleetify closed while this turn was running, so the turn stopped. Send a message to continue.";

/// What a window shows when a turn's task panicked.
pub const CRASHED_NOTICE: &str =
    "This turn stopped because of an internal error. Send a message to try again.";

/// The runtime's log file for the sessions database at `db_path`: beside it,
/// its file stem followed by `-runtime` (`fleet.db` → `fleet-runtime.db`).
pub fn runtime_db_path(db_path: &Path) -> PathBuf {
    let mut name = db_path
        .file_stem()
        .unwrap_or_else(|| OsStr::new("fleet"))
        .to_os_string();
    name.push("-runtime");
    if let Some(ext) = db_path.extension() {
        name.push(".");
        name.push(ext);
    }
    db_path.with_file_name(name)
}

/// Opens the runtime's log at `db_path`, or in memory when it is `None`.
///
/// A file that can't be opened or migrated never stops the app: it is
/// renamed to `<file>.corrupt-<unix seconds>`, with its `-wal` and `-shm`
/// files (so SQLite can't replay an old journal into the new file), and a
/// fresh file is opened at the same path. Only when no fresh file can be made
/// does the log live in memory. Either way one error is logged. An error is
/// returned only when not even the in-memory log opens.
pub async fn open_log_store(db_path: Option<&Path>) -> anyhow::Result<LogStore> {
    let Some(path) = db_path else {
        return Ok(LogStore::open_in_memory().await?);
    };
    let error = match LogStore::open(path).await {
        Ok(store) => return Ok(store),
        Err(error) => error,
    };
    let suffix = format!(
        ".corrupt-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let aside = with_suffix(path, &suffix);
    let fresh = match set_aside(path, &suffix).await {
        Ok(()) => LogStore::open(path)
            .await
            .map_err(|e| format!("a fresh log couldn't be created: {e}")),
        Err(e) => Err(format!("it couldn't be set aside: {e}")),
    };
    match fresh {
        Ok(store) => {
            tracing::error!(
                target: "fleet-backend",
                file = %path.display(),
                set_aside = %aside.display(),
                %error,
                "the session log couldn't be opened; it was moved to {} and a fresh one started",
                aside.display()
            );
            Ok(store)
        }
        Err(why) => {
            tracing::error!(
                target: "fleet-backend",
                file = %path.display(),
                %error,
                "the session log couldn't be opened and {why}; it lives in memory until the app restarts"
            );
            Ok(LogStore::open_in_memory().await?)
        }
    }
}

/// `path` with `suffix` appended to its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Renames `path`, and its `-wal` and `-shm` files when they exist, to the
/// same names followed by `suffix`.
async fn set_aside(path: &Path, suffix: &str) -> std::io::Result<()> {
    rename_retrying(path, &with_suffix(path, suffix)).await?;
    for journal in ["-wal", "-shm"] {
        let from = with_suffix(path, journal);
        match rename_retrying(&from, &with_suffix(&from, suffix)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Renames `from` to `to`, trying again for a moment while the file is still
/// held: on Windows a file a closing connection still has open can't be moved.
async fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(e) if tries >= 10 => return Err(e),
            Err(_) => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// The statuses of a session whose turn was in flight.
const BUSY_STATUSES: &str = "('running','compacting','starting','waiting')";

/// At start-up, before the first command and before the driver is installed:
/// tells every session whose turn the last run cut off that it was cut off.
///
/// A row left busy had a turn of ours in flight, unless it mirrors a
/// background agent (`origin = 'claude-bg'`): that row's status follows the
/// agent's own supervisor, so it is only set back to `idle` (the background
/// poller syncs it again) and never told Fleetify closed. Every session the
/// runtime marks interrupted (a busy row, or one whose log shows a turn in
/// flight) gets one notice in its transcript, is set `idle`, and, for a
/// Claude Code turn in a container, has that agent stopped there: it outlives
/// the app, since the container doesn't see the app go. It returns once those
/// agents are stopped (each `docker exec` is bounded), since the stop finds
/// the agent by its session's ID, which the session's next agent has too.
pub async fn reconcile_at_boot(pool: &SqlitePool, rt: &Supervisor) {
    let busy: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM sessions WHERE status IN {BUSY_STATUSES} \
         AND COALESCE(origin, '') <> 'claude-bg'"
    ))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!(target: "fleet-backend", "could not list the sessions left busy: {e}");
        Vec::new()
    });
    // The agents stopped in their containers: awaited below, side by side,
    // so none of them is still being stopped when the first send comes.
    let mut kills = tokio::task::JoinSet::new();
    for id in rt.reconcile(&busy).await {
        let session = match sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_optional(pool)
            .await
        {
            Ok(Some(session)) => session,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(target: "fleet-backend", session = %id, "could not read a cut-off session: {e}");
                continue;
            }
        };
        if let Err(e) = sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES (?,?,'system',?,0.0,?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&id)
        .bind(json!([{"type": "text", "text": INTERRUPTED_NOTICE}]).to_string())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(pool)
        .await
        {
            tracing::warn!(target: "fleet-backend", session = %id, "could not tell a session its turn was cut off: {e}");
        }
        let _ = sqlx::query("UPDATE sessions SET status = 'idle' WHERE id = ?")
            .bind(&id)
            .execute(pool)
            .await;
        if session.tool == "claude-code" {
            if let ExecTarget::Container { id: container, .. } = session.exec_target() {
                kills.spawn(async move {
                    crate::services::container::lifecycle::kill_in_container(&container, &id).await;
                });
            }
        }
    }
    while kills.join_next().await.is_some() {}
    // What is left busy has no turn of this process: background rows, and
    // rows whose log shows their last turn ended.
    let _ = sqlx::query(&format!(
        "UPDATE sessions SET status = 'idle' WHERE status IN {BUSY_STATUSES}"
    ))
    .execute(pool)
    .await;
}

/// Stops session `session_id`: ends its turn, sends or dispatched, and
/// cancels the sends that wait for one, then sets the status `stopped`. The
/// status is written last, so the ended turn can't write `idle` over it.
pub async fn stop_session(st: &AppState, session_id: &str) -> anyhow::Result<()> {
    stop_turn_then_session(&st.session_rt, st.sm, &st.auth.pool, session_id).await
}

/// [`stop_session`] with its parts given one by one.
pub(crate) async fn stop_turn_then_session(
    rt: &Supervisor,
    sm: &SessionManager,
    pool: &SqlitePool,
    session_id: &str,
) -> anyhow::Result<()> {
    // Counted first: a dispatched run that gets the session's turn after
    // this Stop began, and so isn't ended by it, sees the count change.
    *lock(stop_counts())
        .entry(session_id.to_owned())
        .or_default() += 1;
    rt.stop(session_id).await;
    sm.stop_session(pool, session_id).await
}

/// session id → how many Stops it has had in this process.
fn stop_counts() -> &'static std::sync::Mutex<HashMap<String, u64>> {
    static COUNTS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

/// How many Stops session `session_id` has had in this process. A run the
/// Fleet dispatched reads it when it is accepted and again once it holds the
/// session's turn: the runtime cancels only what waits in the session's own
/// queue, and the run waits for an agent slot before it joins that queue, so a
/// Stop that came in between shows only here.
pub(crate) fn stops_of(session_id: &str) -> u64 {
    lock(stop_counts()).get(session_id).copied().unwrap_or(0)
}

/// The permission callback a bridge asks the person through, for one turn:
/// each request becomes a `tool_permission_request` prompt of the session,
/// shown to every window that follows it and answered from any of them. It
/// returns whether the person approved; a prompt cancelled with its turn
/// (Interrupt, Stop, or the turn's end) denies.
///
/// The request is read in the shape of the bridge that sent it (`source`):
/// the card gets the tool, the command or path, and the whole input. "Always
/// allow" covers the request's own always-allow key (the tool plus exactly
/// the command, path or raw input the card showed), and only a request with
/// one offers it. The key is the prompt's `auto_key`, and the frame carries
/// it as `always_key`, for the answer to name: the runtime records an
/// "Always allow" answer only when it names the prompt's own key, so a
/// window can't widen what it covers.
pub fn permission_handler(source: PromptSource, prompts: &PromptBook) -> PermissionHandler {
    let prompts = prompts.clone();
    Arc::new(move |tool_name: String, input: Value| {
        let prompts = prompts.clone();
        Box::pin(async move {
            prompts
                .ask(permission_prompt(source, &tool_name, input))
                .await
                .is_some_and(|answer| answer["approved"] == true)
        })
    })
}

/// The `tool_permission_request` prompt for a bridge's request to run
/// `tool_name` with `input`, read in the shape of the bridge that sent it
/// ([`permission_handler`]). It opens under a new ID.
pub(crate) fn permission_prompt(source: PromptSource, tool_name: &str, input: Value) -> PromptSpec {
    let Subject {
        tool,
        description,
        summary,
        input: shown_input,
        always_key,
    } = subject(source, tool_name, &input);
    let mut fields = Map::new();
    // Today's frame always carries the tool's name, even an empty one.
    fields.insert("tool_name".into(), Value::String(tool.clone()));
    fields.insert(
        "tool_description".into(),
        description.map_or(Value::Null, Value::from),
    );
    fields.insert("command".into(), Value::String(summary));
    fields.insert("input".into(), shown_input);
    // Never for the browser's eval, nor for a request with nothing precise
    // to scope one "Always allow" to: the card offers it only then.
    fields.insert("can_always_allow".into(), Value::Bool(always_key.is_some()));
    if let Some(key) = &always_key {
        fields.insert("always_key".into(), Value::String(key.clone()));
    }
    PromptSpec {
        wire_type: "tool_permission_request".into(),
        id: None,
        tool_name: tool,
        fields,
        subject: input,
        auto_key: always_key,
    }
}

/// The handler for an agent's blocking request to the person (a question, a
/// plan to accept), for one turn: the request becomes a `wire_type` prompt of
/// the session, carrying the request's own fields, and the answer comes back
/// as it was given. A prompt cancelled with its turn answers
/// `{"outcome":{"outcome":"cancelled"}}`.
pub fn request_handler(
    prompts: &PromptBook,
    wire_type: &'static str,
) -> crate::bridges::acp::RequestHandler {
    let prompts = prompts.clone();
    Arc::new(move |request: Value| {
        let prompts = prompts.clone();
        Box::pin(async move {
            let fields = match &request {
                Value::Object(map) => map.clone(),
                _ => Map::new(),
            };
            let spec = PromptSpec {
                wire_type: wire_type.into(),
                id: None,
                tool_name: String::new(),
                fields,
                subject: request,
                auto_key: None,
            };
            Ok(prompts
                .ask(spec)
                .await
                .unwrap_or_else(|| json!({"outcome": {"outcome": "cancelled"}})))
        })
    })
}

/// Every session's live bridge: the one its running turn built.
type Bridges = Arc<tokio::sync::Mutex<HashMap<String, AnyBridge>>>;

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs a session's turns for the session runtime: each one is the exchange
/// a send starts (`routers::chat::run_send_exchange`), through the agent
/// bridge the session's tool names.
///
/// It holds the app's state, and the runtime holds it in turn; the runtime's
/// `shutdown` lets go of it, which ends that cycle.
pub struct ChatTurnDriver {
    st: AppState,
    bridges: Bridges,
    /// The turn that owns each session's entries in `bridges` and in the
    /// permission and question registries, so a turn cut off late can't
    /// remove the ones the next turn put there.
    owners: Arc<std::sync::Mutex<HashMap<String, u64>>>,
    next_turn: AtomicU64,
    /// One lock per session that its controls take, so they apply in order
    /// even when a Stop has stopped waiting for one.
    controls: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The `sessions.status` moves that mirror the runtime's waiting state,
    /// as `(session, expected, new)`, written in order by one task.
    status_moves: tokio::sync::mpsc::UnboundedSender<(String, &'static str, &'static str)>,
}

impl ChatTurnDriver {
    pub fn new(st: AppState) -> Self {
        let (status_moves, mut moves) =
            tokio::sync::mpsc::unbounded_channel::<(String, &'static str, &'static str)>();
        let (pool, sm) = (st.auth.pool.clone(), st.sm);
        // Ends when the driver, and so the sender, is dropped.
        tokio::spawn(async move {
            while let Some((session_id, from, to)) = moves.recv().await {
                if let Err(e) = sm.swap_status(&pool, &session_id, from, to).await {
                    tracing::debug!(
                        target: "chat",
                        session = %session_id,
                        "waiting status: write failed: {e:#}"
                    );
                }
            }
        });
        Self {
            st,
            bridges: Arc::default(),
            owners: Arc::default(),
            next_turn: AtomicU64::new(1),
            controls: std::sync::Mutex::default(),
            status_moves,
        }
    }

    async fn bridge(&self, session_id: &str) -> Option<AnyBridge> {
        self.bridges.lock().await.get(session_id).cloned()
    }
}

/// How a runtime state move shows in `sessions.status`, as `(expected,
/// new)`: the runtime's `waiting_approval` is the row's `waiting`, and
/// leaving it puts back what the turn would show. Every other move is the
/// turn's own to write.
fn status_move(from: SessionState, to: SessionState) -> Option<(&'static str, &'static str)> {
    use SessionState as S;
    match (from, to) {
        (S::WaitingApproval, S::WaitingApproval) => None,
        (_, S::WaitingApproval) => Some(("running", "waiting")),
        (S::WaitingApproval, S::Running) => Some(("waiting", "running")),
        (S::WaitingApproval, S::Idle | S::Interrupted) => Some(("waiting", "idle")),
        (S::WaitingApproval, S::Failed) => Some(("waiting", "error")),
        (S::WaitingApproval, S::Stopped) => Some(("waiting", "stopped")),
        _ => None,
    }
}

/// What a turn leaves behind in the driver and the registries, taken out
/// when the turn ends.
struct TurnEntries {
    session_id: String,
    turn: u64,
    owners: Arc<std::sync::Mutex<HashMap<String, u64>>>,
    bridges: Bridges,
    permission_registry: Arc<tokio::sync::Mutex<HashMap<String, PermissionHandler>>>,
    ask_registry: Arc<tokio::sync::Mutex<HashMap<String, crate::bridges::acp::RequestHandler>>>,
}

impl TurnEntries {
    /// Gives up the session's entries when this turn still owns them.
    fn disown(&self) -> bool {
        let mut owners = lock(&self.owners);
        if owners.get(&self.session_id) != Some(&self.turn) {
            return false; // a newer turn has them
        }
        owners.remove(&self.session_id);
        true
    }

    /// At the turn's own end: no other turn of the session can start before
    /// this returns.
    async fn remove(self) {
        if !self.disown() {
            return;
        }
        self.bridges.lock().await.remove(&self.session_id);
        self.permission_registry
            .lock()
            .await
            .remove(&self.session_id);
        self.ask_registry.lock().await.remove(&self.session_id);
    }

    /// When the runtime cut the turn off: the next turn may already be
    /// starting, so this checks it still owns them, and takes nothing out
    /// that it would have to wait for. What it leaves is overwritten by the
    /// next turn, and is dead meanwhile: the ended turn's prompts are
    /// cancelled at once.
    fn remove_now(self) {
        // Held while removing: no new turn claims the session meanwhile.
        let mut owners = lock(&self.owners);
        if owners.get(&self.session_id) != Some(&self.turn) {
            return;
        }
        owners.remove(&self.session_id);
        if let Ok(mut bridges) = self.bridges.try_lock() {
            bridges.remove(&self.session_id);
        }
        if let Ok(mut registry) = self.permission_registry.try_lock() {
            registry.remove(&self.session_id);
        }
        if let Ok(mut registry) = self.ask_registry.try_lock() {
            registry.remove(&self.session_id);
        }
    }
}

/// Ends what a turn started when the turn's task ends, also when the runtime
/// aborts it after the grace: dropping a `JoinHandle` only detaches its task,
/// so without this a turn cut off would go on running its agent, and could
/// write `idle` over `stopped` once its stream finally ended.
struct TurnGuard {
    inner: tokio::task::AbortHandle,
    entries: Option<TurnEntries>,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.inner.abort();
        if let Some(entries) = self.entries.take() {
            entries.remove_now();
        }
    }
}

#[async_trait::async_trait]
impl TurnDriver for ChatTurnDriver {
    async fn run_turn(&self, ctx: TurnContext, input: TurnInput) -> TurnEnd {
        let sid = ctx.session_id.clone();
        let pool = &self.st.auth.pool;
        let session = match sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&sid)
            .fetch_optional(pool)
            .await
        {
            Ok(Some(session)) => session,
            Ok(None) => {
                return TurnEnd::Failed {
                    stage: FailStage::Preparing,
                    reason: "session not found".into(),
                }
            }
            Err(e) => {
                return TurnEnd::Failed {
                    stage: FailStage::Preparing,
                    reason: format!("the session couldn't be read: {e}"),
                }
            }
        };
        let turn = self.next_turn.fetch_add(1, Ordering::Relaxed);
        lock(&self.owners).insert(sid.clone(), turn);
        self.st.ask_registry.lock().await.insert(
            sid.clone(),
            // Its open question counts as the turn waiting on the user.
            crate::routers::chat::asks_user(
                &sid,
                request_handler(&ctx.prompts, "ask_user_question"),
            ),
        );
        // Code outside the turn's task (a server tool's endpoint, the
        // agentic executor) asks in the turn's prompts and sees Interrupt and
        // Stop through this, until the turn ends or is cut off.
        let _scope = turn_scope::register(&sid, TurnAsker::Window(ctx.prompts.clone()));
        let task = tokio::spawn(crate::routers::chat::run_send_exchange(
            self.st.clone(),
            ctx.clone(),
            Arc::clone(&self.bridges),
            session,
            input.text,
            input.command_id,
        ));
        let mut guard = TurnGuard {
            inner: task.abort_handle(),
            entries: Some(TurnEntries {
                session_id: sid.clone(),
                turn,
                owners: Arc::clone(&self.owners),
                bridges: Arc::clone(&self.bridges),
                permission_registry: Arc::clone(&self.st.permission_registry),
                ask_registry: Arc::clone(&self.st.ask_registry),
            }),
        };
        let end = match task.await {
            Ok(end) => end,
            Err(e) if e.is_panic() => {
                tracing::error!(target: "fleet-backend", session = %sid, "a turn's task panicked");
                let _ = self.st.sm.update_status(pool, &sid, "idle").await;
                ctx.emitter
                    .emit(json!({"type": "error", "error": CRASHED_NOTICE}))
                    .await;
                ctx.emitter
                    .emit(json!({"type": "status", "status": "done"}))
                    .await;
                TurnEnd::Failed {
                    stage: FailStage::Agent,
                    reason: "turn task panicked".into(),
                }
            }
            Err(_) => TurnEnd::Failed {
                stage: FailStage::Agent,
                reason: "turn task cancelled".into(),
            },
        };
        if let Some(entries) = guard.entries.take() {
            entries.remove().await;
        }
        end
    }

    async fn interrupt(&self, session_id: &str) {
        // A server call still waiting or running ends at once.
        turn_scope::halt(session_id);
        // The user stopped the session's turn: the reports of the agents that
        // turn's request gave work to stay on their cards. Its other requests
        // go on (`fleet_mission`).
        crate::services::fleet_mission::mute(session_id);
        // Its live turn meter stops with it (`services::metrics`).
        crate::services::metrics::live::stop(session_id);
        if let Some(bridge) = self.bridge(session_id).await {
            bridge.abort().await;
        }
    }

    async fn stop(&self, session_id: &str) {
        // A desktop session's container stays for its next turn; what stops
        // is the turn's agent, which the bridge's abort ends, in a container
        // too.
        self.interrupt(session_id).await;
    }

    fn state_changed(&self, session_id: &str, from: SessionState, to: SessionState) {
        // Compare-and-set: a move that lands after the turn's own `idle`,
        // `stopped` or `error` write changes nothing.
        if let Some((expected, new)) = status_move(from, to) {
            let _ = self
                .status_moves
                .send((session_id.to_owned(), expected, new));
        }
    }

    async fn control(&self, session_id: &str, op: ControlOp) -> Result<Option<Value>, String> {
        // In order per session, also after a Stop stopped waiting for one,
        // so an older result is never published after a newer one.
        let in_order = Arc::clone(
            lock(&self.controls)
                .entry(session_id.to_owned())
                .or_default(),
        );
        let _in_order = in_order.lock().await;
        if matches!(op, ControlOp::AuthCode(_)) {
            // No bridge takes a pasted sign-in code any more: the Antigravity
            // CLI runs over ACP, which signs in on its own.
            tracing::warn!(
                target: "chat",
                session = %session_id,
                "auth_code: no agent takes a pasted sign-in code — ignored"
            );
            return Ok(None);
        }
        let Some(bridge) = self.bridge(session_id).await else {
            return Ok(None);
        };
        match op {
            ControlOp::SetModel(model) => match bridge.set_model(&model).await {
                Ok(models) => Ok(Some(json!({
                    "type": "available_models_update",
                    "models": models,
                    "current_model": model,
                }))),
                Err(e) => Err(format!("Model switch failed: {e}")),
            },
            ControlOp::SetConfig { id, value } => bridge
                .set_config(&id, &value)
                .await
                .map(|_| None)
                .map_err(|e| format!("Config switch failed: {e}")),
            ControlOp::AuthCode(_) => Ok(None),
        }
    }
}
