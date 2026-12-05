//! Writing a dispatched task's result back to the staff chat.

use super::*;

/// End a dispatch that can't run: the target goes back to idle, and the
/// caller's pending card resolves with `summary` instead of spinning on.
///
/// Every caller comes after the guard admitted the run ([`admit_dispatch`]),
/// so the target goes back to idle the way any turn's end puts it there
/// (`guard::end_turn`).
pub(super) async fn fail_dispatch(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    rt: &Supervisor,
    staff_sid: &str,
    target: &Session,
    task_for_card: &str,
    summary: &str,
) {
    guard::end_turn(pool, sm, &target.id, "idle").await;
    persist_dispatch_result(
        pool,
        staff_sid,
        &target.id,
        Some(&target.title),
        task_for_card,
        false,
        summary,
    )
    .await;
    sm.clear_dispatch_chain(&target.id);
    rt.publish(
        staff_sid,
        json!({
            "type": "dispatch_result",
            "session_id": staff_sid,
            "target_id": target.id,
            "target_name": target.title,
            "project_path": target.project_path,
            "task": task_for_card,
            "success": false,
            "summary": summary,
        }),
    )
    .await;
}

pub(super) async fn persist_dispatch_result(
    pool: &sqlx::SqlitePool,
    staff_sid: &str,
    target_id: &str,
    target_name: Option<&str>,
    task: &str,
    success: bool,
    summary: &str,
) {
    persist_dispatch_result_with_path(
        pool,
        staff_sid,
        target_id,
        target_name,
        task,
        success,
        summary,
        None,
    )
    .await
}

/// Persist a `system`-role `dispatch_result` message on the staff
/// session's transcript. The renderer's dispatch-card widget reads
/// this block back on next reload, so the pending card resolves
/// regardless of whether the staff WS was open when the dispatched
/// task finished. Faithful with the chat.py "persist as fallback"
/// branch when the live WS push fails.
///
/// `target_name` and `project_path` are persisted alongside the
/// block so the DispatchResultCard can render the agent's title and
/// full project folder even after a full reload, when the live
/// `target_id → session.title` lookup might miss (archived agents,
/// fresh app launches before the sessions list has hydrated).
#[allow(clippy::too_many_arguments)]
pub(super) async fn persist_dispatch_result_with_path(
    pool: &sqlx::SqlitePool,
    staff_sid: &str,
    target_id: &str,
    target_name: Option<&str>,
    task: &str,
    success: bool,
    summary: &str,
    project_path: Option<&str>,
) {
    let mut block_entry = json!({
        "type": "dispatch_result",
        "agent_id": target_id,
        "task": task,
        "success": success,
        "summary": summary,
    });
    if let Value::Object(ref mut m) = block_entry {
        if let Some(n) = target_name {
            m.insert("agent_name".into(), Value::String(n.to_string()));
        }
        if let Some(p) = project_path {
            m.insert("project_path".into(), Value::String(p.to_string()));
        }
    }
    let block = json!([block_entry]);
    persist_block_into(pool, staff_sid, &block).await;
    // Every way a dispatched run ends comes through here: the request the
    // task served learns it, and may hand the caller its reports.
    crate::intelligence::installed().task_finished(staff_sid, target_id, success, summary);
}

pub(super) async fn persist_block_into(pool: &sqlx::SqlitePool, staff_sid: &str, block: &Value) {
    let _ = sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
         VALUES (?,?,?,?,0.0,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(staff_sid)
    .bind("system")
    .bind(block.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await;
}
