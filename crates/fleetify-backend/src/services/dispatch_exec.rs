//! Shared dispatch *execution* core — the resolve + guard + spawn path used by
//! both the loopback `/api/internal/dispatch` endpoint and the Fleet Hub
//! delegation batches (`services::fleet_delegate`).
//!
//! NB: `services::dispatch` (no `_exec`) owns the `[[DISPATCH:…]]` *token
//! grammar*; this module owns the *execution*. Keep them separate.
//!
//! `dispatch_one` is a faithful extraction of the body of
//! `routers::internal::dispatch` (everything after the loopback-secret check):
//! resolve the target by UUID or case-insensitive title (ownership-scoped),
//! run the cycle + depth guards, persist the task as a `user` message on the
//! target, set the dispatch chain, and spawn the target's bridge via
//! `chat::run_dispatched_task_internal`. Behaviour parity with the original is
//! the acceptance bar — the existing `internal::tests` dispatch suite is the
//! regression net.

use serde::Serialize;
use tokio::task::JoinHandle;

use crate::models::session::Session;
use crate::routers::AppState;
use crate::services::fleet_mission;

/// What this task is — a target reference (UUID or title) plus the verbatim task.
pub struct DispatchSpec {
    pub agent_ref: String,
    pub task: String,
}

/// Terminal result of a single dispatched task, read back from the persisted
/// `dispatch_result` message after the run completes. Used by fleet_delegate to
/// record a batch dispatch's outcome without touching the dispatch engine.
#[derive(Debug, Clone, Serialize)]
pub struct DispatchOutcome {
    pub success: bool,
    pub summary: String,
}

/// Why a dispatch could not be started. Maps to `ApiError` at the internal
/// endpoint and to a `Failed` batch dispatch in fleet_delegate.
#[derive(Debug)]
pub enum DispatchError {
    CallerNotFound,
    TargetNotFound(String),
    SelfDispatch,
    Cycle(String),
    DepthExceeded(usize),
    /// The target runs with more permissions than the caller's agent.
    PermissionClamp(String),
}

/// Who asked for a dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requester {
    /// The caller session's agent, through the fleet dispatch tool. The
    /// target may not run with more permissions than the caller
    /// (`services::permission_clamp`).
    Agent,
    /// The user, who approved it in the Fleet Hub. The caller session is only
    /// the anchor for ownership, the chain and the result.
    User,
}

/// Resolve + guard + spawn a single dispatch. Returns the resolved target and
/// the `JoinHandle` of the spawned bridge run (which yields `()` — the outcome
/// is read back from the persisted `dispatch_result` via `read_dispatch_outcome`).
pub async fn dispatch_one(
    st: &AppState,
    caller_session_id: &str,
    spec: &DispatchSpec,
    requester: Requester,
) -> Result<(Session, JoinHandle<()>), DispatchError> {
    dispatch_one_in_team(st, caller_session_id, spec, requester, &[], None).await
}

/// [`dispatch_one`] for one task of several the caller gives out at once
/// for one request (a Fleet Hub batch), `mission`: a task from Fleet names
/// `team`, the agents on the others, in its briefing
/// (`fleet_mission::briefing`). Without a mission, the task belongs to the
/// one of the turn the caller runs now, if any.
pub async fn dispatch_one_in_team(
    st: &AppState,
    caller_session_id: &str,
    spec: &DispatchSpec,
    requester: Requester,
    team: &[fleet_mission::Member],
    mission: Option<u64>,
) -> Result<(Session, JoinHandle<()>), DispatchError> {
    let caller = caller_session_id.trim();
    let agent_ref = spec.agent_ref.trim();
    let task = spec.task.trim();

    // Resolve caller for ownership scoping.
    let caller_row: Option<Session> =
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(caller)
            .fetch_optional(&st.auth.pool)
            .await
            .ok()
            .flatten();
    let Some(caller_row) = caller_row else {
        return Err(DispatchError::CallerNotFound);
    };

    let target = resolve_target(&st.auth.pool, caller_row.user_id.as_deref(), agent_ref).await;
    let Some(target) = target else {
        return Err(DispatchError::TargetNotFound(agent_ref.to_string()));
    };
    if target.id == caller {
        return Err(DispatchError::SelfDispatch);
    }
    if requester == Requester::Agent {
        crate::services::permission_clamp::check_dispatch(&caller_row, &target)
            .map_err(DispatchError::PermissionClamp)?;
    }

    // ── Cycle + depth guard ── (verbatim from internal::dispatch)
    let caller_chain = st.sm.get_dispatch_chain(caller);
    if caller_chain.iter().any(|s| s == &target.id) {
        return Err(DispatchError::Cycle(format!(
            "target {} already in chain ({})",
            target.id,
            caller_chain.join(" → "),
        )));
    }
    if caller_chain.len() >= crate::session_manager::SessionManager::MAX_DISPATCH_CHAIN_DEPTH {
        return Err(DispatchError::DepthExceeded(caller_chain.len()));
    }

    // What the target is given: the task, and whom it works with. A task
    // from Fleet carries the team briefing; one from another agent says its
    // report goes back to that agent (`fleet_mission`).
    let mission = mission.or_else(|| fleet_mission::turn_mission(caller));
    let given = if fleet_mission::is_staff(&caller_row) {
        let team = fleet_mission::team_with(mission, team.to_vec());
        let me = fleet_mission::Member::of(&target, task);
        let request = fleet_mission::request_of(mission);
        let neighbours =
            fleet_mission::neighbours(mission, caller_row.user_id.as_deref(), &target.project_path);
        format!(
            "{task}{}",
            fleet_mission::briefing(request.as_deref(), &me, &team, &neighbours)
        )
    } else {
        format!("{task}{}", fleet_mission::caller_note(&caller_row.title))
    };

    // Persist the task on the target so its own chat reads like the user typed it.
    // Its id goes along with the run, which takes the message back if the
    // target gets no turn.
    let task_message_id = uuid::Uuid::new_v4().to_string();
    let _ = sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
         VALUES (?,?,?,?,0.0,?)",
    )
    .bind(&task_message_id)
    .bind(&target.id)
    .bind("user")
    .bind(serde_json::json!([{"type":"text","text":given}]).to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&st.auth.pool)
    .await;

    // Chain we'll set on the target: caller's chain + caller's own id, so a
    // sub-dispatch the target issues carries the full ancestry.
    let mut target_chain = caller_chain;
    target_chain.push(caller.to_string());

    // Layer-2 routing for the dispatched task (model tier + proxy override).
    let routing_res = crate::services::routing::persist::resolve_routing_for_dispatch(
        &st.auth.pool,
        &st.routing,
        &target.id,
        &target.id,
        &target.tool,
        target.model_name.as_deref(),
        task,
    )
    .await;

    if let Some(m) = mission {
        fleet_mission::expect(caller, &given, m);
    }
    let pool = st.auth.pool.clone();
    let sm = st.sm;
    let rt = st.session_rt.clone();
    let run = crate::routers::chat::DispatchRun {
        caller_sid: caller.to_string(),
        target: target.clone(),
        task: given,
        task_for_card: task.to_string(),
        task_message_id,
        routing: routing_res,
        requester,
    };
    sm.set_dispatch_chain(&target.id, target_chain);
    let join = tokio::spawn(async move {
        crate::routers::chat::run_dispatched_task_internal(pool, sm, rt, run).await;
    });
    Ok((target, join))
}

/// The session a dispatch names by `agent_ref`: the one with that id, else
/// one with that title, in any case. Scoped to `user_id`'s sessions when the
/// caller has an owner, so a hallucinated id can't route work to someone
/// else's fleet. Archived sessions are left out. One indexed query instead of
/// fetching the caller's entire fleet and scanning it in memory.
///
/// An exact id wins over a title. Of the sessions with that title, one Fleet
/// may use comes first (`ROSTER_ELIGIBLE_SQL`), then the newest. A session
/// surfaced from a terminal takes its title from its transcript, so it can
/// share one with an agent: while it isn't part of Fleetify, or is open
/// elsewhere, a dispatch to it would be refused, and the agent was free.
async fn resolve_target(
    pool: &sqlx::SqlitePool,
    user_id: Option<&str>,
    agent_ref: &str,
) -> Option<Session> {
    let lower_ref = agent_ref.to_lowercase();
    let order = format!(
        "ORDER BY (id = ?) DESC, {} DESC, created_at DESC LIMIT 1",
        crate::services::cli_sessions::ROSTER_ELIGIBLE_SQL
    );
    match user_id {
        Some(uid) => sqlx::query_as::<_, Session>(&format!(
            "SELECT * FROM sessions WHERE user_id = ? AND archived_at IS NULL \
             AND (id = ? OR LOWER(title) = ?) {order}"
        ))
        .bind(uid)
        .bind(agent_ref)
        .bind(&lower_ref)
        .bind(agent_ref)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten(),
        None => sqlx::query_as::<_, Session>(&format!(
            "SELECT * FROM sessions WHERE archived_at IS NULL \
             AND (id = ? OR LOWER(title) = ?) {order}"
        ))
        .bind(agent_ref)
        .bind(&lower_ref)
        .bind(agent_ref)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten(),
    }
}

/// Read the outcome of a completed dispatch from the persisted `dispatch_result`
/// system message on the caller (staff) session. Scans the most recent system
/// messages newest-first for a `dispatch_result` block whose `agent_id` matches
/// `target_id`. Returns `None` when no result was persisted (the two
/// provider-misconfig early-returns in `run_dispatched_task` go idle silently);
/// the caller treats `None` as a failure.
pub async fn read_dispatch_outcome(
    pool: &sqlx::SqlitePool,
    caller_sid: &str,
    target_id: &str,
) -> Option<DispatchOutcome> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT content FROM messages WHERE session_id = ? AND role = 'system' \
         ORDER BY timestamp DESC LIMIT 30",
    )
    .bind(caller_sid)
    .fetch_all(pool)
    .await
    .ok()?;
    for (content,) in rows {
        let Ok(blocks) = serde_json::from_str::<serde_json::Value>(&content) else {
            continue;
        };
        let Some(arr) = blocks.as_array() else {
            continue;
        };
        for b in arr {
            if b.get("type").and_then(|v| v.as_str()) == Some("dispatch_result")
                && b.get("agent_id").and_then(|v| v.as_str()) == Some(target_id)
            {
                return Some(DispatchOutcome {
                    success: b.get("success").and_then(|v| v.as_bool()).unwrap_or(false),
                    summary: b
                        .get("summary")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;

    async fn seed_session(pool: &sqlx::SqlitePool, id: &str, title: &str) {
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,\
              use_worktree,permission_mode,session_mode,pinned,order_idx,\
              budget_used,created_at,user_id) \
             VALUES (?,?,?,'','claude-code','','idle',0,'default','new',0,0,0.0,?,?)",
        )
        .bind(id)
        .bind(title)
        .bind(format!("/tmp/{id}"))
        .bind(chrono::Utc::now().to_rfc3339())
        .bind("user-1")
        .execute(pool)
        .await
        .unwrap();
    }

    async fn insert_dispatch_result(
        pool: &sqlx::SqlitePool,
        staff_sid: &str,
        agent_id: &str,
        success: bool,
        summary: &str,
    ) {
        let content = serde_json::json!([{
            "type": "dispatch_result",
            "agent_id": agent_id,
            "task": "do the thing",
            "success": success,
            "summary": summary,
        }])
        .to_string();
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES (?,?,?,?,0.0,?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(staff_sid)
        .bind("system")
        .bind(content)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn read_dispatch_outcome_reads_success_and_summary() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        seed_session(&pool, "staff-1", "Staff Agent").await;
        insert_dispatch_result(&pool, "staff-1", "target-2", true, "shipped it").await;
        let out = read_dispatch_outcome(&pool, "staff-1", "target-2")
            .await
            .unwrap();
        assert!(out.success);
        assert_eq!(out.summary, "shipped it");
    }

    #[tokio::test]
    async fn read_dispatch_outcome_none_when_no_result() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        seed_session(&pool, "staff-1", "Staff Agent").await;
        assert!(read_dispatch_outcome(&pool, "staff-1", "target-2")
            .await
            .is_none());
    }

    /// I-13: a session surfaced from a terminal takes its title from its
    /// transcript, so it can share one with an agent. A dispatch by that
    /// title goes to a session Fleet may use, which the surfaced one isn't
    /// until the user sends to it, and of those to the newest. An id still
    /// names its own session.
    #[tokio::test]
    async fn a_title_names_a_session_fleet_may_use_before_one_from_a_terminal() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        // Made in this order, so that neither the order rows were made in
        // nor age alone picks the agent.
        for (id, title, origin, created_at) in [
            ("surfaced", "Backend", Some("cli"), "2026-11-29T10:00:00Z"),
            ("older-agent", "backend", None, "2026-11-27T10:00:00Z"),
            ("agent", "Backend", None, "2026-11-28T10:00:00Z"),
        ] {
            sqlx::query(
                "INSERT INTO sessions (id,title,tool,command,created_at,user_id,origin) \
                 VALUES (?,?,'claude-code','claude-code',?,'user-1',?)",
            )
            .bind(id)
            .bind(title)
            .bind(created_at)
            .bind(origin)
            .execute(&pool)
            .await
            .unwrap();
        }

        for (case, owner) in [("with an owner", Some("user-1")), ("without", None)] {
            let target = resolve_target(&pool, owner, "BACKEND").await;
            assert_eq!(target.map(|s| s.id).as_deref(), Some("agent"), "{case}");
        }
        let by_id = resolve_target(&pool, Some("user-1"), "surfaced").await;
        assert_eq!(by_id.map(|s| s.id).as_deref(), Some("surfaced"));
    }

    #[tokio::test]
    async fn read_dispatch_outcome_ignores_other_targets() {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        seed_session(&pool, "staff-1", "Staff Agent").await;
        insert_dispatch_result(&pool, "staff-1", "someone-else", true, "nope").await;
        assert!(read_dispatch_outcome(&pool, "staff-1", "target-2")
            .await
            .is_none());
    }
}
