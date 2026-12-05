//! The driver that runs a session's turns through the agent bridges.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fleetify_session_runtime::{
    ControlOp, FailStage, SessionState, TurnContext, TurnDriver, TurnEnd, TurnInput,
};
use serde_json::{json, Value};

use super::prompts::request_handler;
use super::{lock, CRASHED_NOTICE};
use crate::app_state::AppState;
use crate::bridges::permission::PermissionHandler;
use crate::bridges::AnyBridge;
use crate::models::session::Session;
use crate::services::turn_scope::{self, TurnAsker};

/// Every session's live bridge: the one its running turn built.
pub(super) type Bridges = Arc<tokio::sync::Mutex<HashMap<String, AnyBridge>>>;

/// Runs a session's turns for the session runtime: each one is the exchange
/// a send starts (`engine::run_send_exchange`), through the agent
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
pub(super) struct TurnEntries {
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
pub(super) struct TurnGuard {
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
            crate::engine::asks_user(&sid, request_handler(&ctx.prompts, "ask_user_question")),
        );
        // Code outside the turn's task (a server tool's endpoint, the
        // agentic executor) asks in the turn's prompts and sees Interrupt and
        // Stop through this, until the turn ends or is cut off.
        let _scope = turn_scope::register(&sid, TurnAsker::Window(ctx.prompts.clone()));
        let task = tokio::spawn(crate::engine::run_send_exchange(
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
        // go on.
        self.st.intelligence.turn_interrupted(session_id);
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
