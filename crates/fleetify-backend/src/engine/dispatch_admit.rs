//! Whether a dispatched task may start, and what the staff chat is told if not.

use super::*;

/// Whether a dispatched turn may start on `target`, whichever sender this
/// is. When it may not, the caller has been told why, as for any run that
/// failed, and nothing of the dispatch is left on the target.
///
/// - A session that was only surfaced from a terminal gets none
///   (`cli_sessions::is_unadopted`): it is not part of Fleetify until the
///   user sends to it themselves. This comes first, because the guard's
///   check counts a turn that may start as that send.
/// - A target that is open elsewhere, or that can't be checked, gets none
///   (`guard::begin_turn`).
///
/// The user's own send, from the composer or the palette, does not come
/// through here (`run_send_flow`): that is what brings such a row in.
pub(super) async fn admit_dispatch(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    rt: &Supervisor,
    dispatched: DispatchedTask<'_>,
) -> bool {
    let target = dispatched.target;
    if cli_sessions::is_unadopted(target) {
        tracing::warn!(
            target: "dispatch",
            session_id = %target.id,
            staff = %dispatched.caller_sid,
            "dispatch refused: the target was surfaced from a terminal and the user has not sent to it",
        );
        let reason = cli_sessions::unadopted_reason(&target.title);
        report_dispatch_without_a_turn(pool, sm, rt, dispatched, &reason).await;
        return false;
    }
    if let GuardOutcome::Refuse(info) = guard::begin_turn(pool, sm, target).await {
        report_dispatch_refused(pool, sm, rt, dispatched, &info).await;
        return false;
    }
    true
}

/// What a dispatch's caller is told when `target` has used up its budget
/// cap, or `None` while it has budget left (or no cap).
pub(super) fn budget_exhausted(target: &Session) -> Option<String> {
    let limit = target.budget_limit?;
    (target.budget_used >= limit).then(|| {
        format!(
            "Budget exhausted: ${:.2} of ${:.2} used. Raise the cap on the target agent to retry.",
            target.budget_used, limit
        )
    })
}

/// Whether a dispatched turn that [`admit_dispatch`] admitted still gets it
/// once it has a slot (`admission::acquire_agent_permit`) and holds the
/// session's turn, and its target as it is then when it does.
///
/// The wait for a slot takes minutes while other agents hold every one, and
/// the guard's answer is from before it. The user can open the target's
/// conversation in a terminal meanwhile, and the turn would then make a
/// second writer of it. So the row is read again and the guard asked again,
/// over `listings`, as after a compaction ([`compact_if_full`]). A run that
/// didn't wait gets the answer it was just given, the listing being shared
/// (`guard::shared_listing`). A run an agent asked for is clamped again
/// (`permission_clamp::check_dispatch`), with the target and the caller as
/// they are now. A refusal is reported as [`admit_dispatch`] reports one: the
/// task leaves the target.
pub(super) async fn admit_after_the_wait<L>(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    rt: &Supervisor,
    dispatched: DispatchedTask<'_>,
    listings: L,
) -> Option<Session>
where
    L: std::future::Future<Output = Vec<cli_sessions::AccountListing>>,
{
    let target = match sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&dispatched.target.id)
        .fetch_one(pool)
        .await
    {
        Ok(row) => row,
        Err(e) => {
            tracing::warn!(
                target: "dispatch",
                session_id = %dispatched.target.id,
                "could not read the target again after its wait for a slot, \
                 so it is judged as it was before: {e}"
            );
            dispatched.target.clone()
        }
    };
    // A turn of the target may have used up its budget during the wait.
    if let Some(summary) = budget_exhausted(&target) {
        tracing::warn!(
            target: "dispatch",
            session_id = %target.id,
            caller = %dispatched.caller_sid,
            "dispatch refused after its wait: budget exhausted"
        );
        let dispatched = DispatchedTask {
            target: &target,
            ..dispatched
        };
        report_dispatch_without_a_turn(pool, sm, rt, dispatched, &summary).await;
        return None;
    }
    // An agent's run is clamped again: the target, or the agent that asked,
    // may have changed during the wait.
    if dispatched.requester == crate::services::dispatch_exec::Requester::Agent {
        let caller = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(dispatched.caller_sid)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
        let clamp = match &caller {
            Some(caller) => crate::services::permission_clamp::check_dispatch(caller, &target),
            None => Err("permission clamp: the session that asked could not be read".to_string()),
        };
        if let Err(why) = clamp {
            tracing::warn!(
                target: "dispatch",
                session_id = %target.id,
                caller = %dispatched.caller_sid,
                "dispatch refused after its wait: {why}"
            );
            let dispatched = DispatchedTask {
                target: &target,
                ..dispatched
            };
            report_dispatch_without_a_turn(pool, sm, rt, dispatched, &why).await;
            return None;
        }
    }
    if let GuardOutcome::Refuse(info) = guard::begin_turn_over(pool, sm, &target, listings).await {
        let dispatched = DispatchedTask {
            target: &target,
            ..dispatched
        };
        report_dispatch_refused(pool, sm, rt, dispatched, &info).await;
        return None;
    }
    Some(target)
}

/// Tell a dispatch's caller that the target got no turn: its session is
/// open outside Fleetify, or that couldn't be checked. `info` is the guard's
/// refusal, and the reason given says which it is
/// (`guard::refusal_reason`).
pub(super) async fn report_dispatch_refused(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    rt: &Supervisor,
    dispatched: DispatchedTask<'_>,
    info: &guard::ExternalInfo,
) {
    let summary = guard::refusal_reason(&dispatched.target.title, info);
    tracing::warn!(
        target: "dispatch",
        session_id = %dispatched.target.id,
        staff = %dispatched.caller_sid,
        open = ?info.open,
        held_by = ?info.where_,
        "dispatch refused: the target is open outside Fleetify, or that could not be checked",
    );
    report_dispatch_without_a_turn(pool, sm, rt, dispatched, &summary).await;
}

/// Tell a dispatch's caller that the target got no turn, and why
/// (`summary`). It is the report a run that timed out or failed ends with:
/// the result card on the caller's transcript, which the dispatch tool and
/// the batches read the outcome from, and the live `dispatch_result`.
///
/// Nothing of the dispatch stays on the target. Every dispatch path stores
/// the task as a message of the target before the run, and
/// `task_message_id` names it: it is deleted, so the target's chat doesn't
/// show a prompt nobody answered. A row surfaced from a terminal would
/// otherwise also count as one the user sent to, at the next start.
/// Whoever has the target's chat open is told the task failed, which ends
/// their wait for a reply.
pub(super) async fn report_dispatch_without_a_turn(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    rt: &Supervisor,
    dispatched: DispatchedTask<'_>,
    summary: &str,
) {
    let DispatchedTask {
        caller_sid: staff_sid,
        target,
        task_for_card,
        task_message_id,
        ..
    } = dispatched;
    if let Err(e) = sqlx::query("DELETE FROM messages WHERE id = ? AND session_id = ?")
        .bind(task_message_id)
        .bind(&target.id)
        .execute(pool)
        .await
    {
        tracing::warn!(
            target: "dispatch",
            session_id = %target.id,
            "could not take back the task of a refused dispatch: {e}"
        );
    }
    rt.publish(
        &target.id,
        json!({
            "type": "error",
            "session_id": target.id,
            "error": summary,
        }),
    )
    .await;
    persist_dispatch_result_with_path(
        pool,
        staff_sid,
        &target.id,
        Some(&target.title),
        task_for_card,
        false,
        summary,
        Some(&target.project_path),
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
            "task": task_for_card,
            "success": false,
            "summary": summary,
            "project_path": target.project_path,
        }),
    )
    .await;
}

/// Persist a `system`-role `dispatch_result` message on the staff
/// session's transcript. Used in early-exit paths where the target's
/// project_path isn't readily available — see
/// [`persist_dispatch_result_with_path`] for the regular path.
/// Whether a turn in `session` has the provider's sign-in copied into its
/// container. The copy is made only in a container Fleetify provisions
/// (`docker-run`): an attached container is the user's own, and compose
/// starts its own services, so none is made there. Claiming one was would
/// skip the pre-flight's refusal for credentials that never crossed.
pub(super) fn mounts_credentials(session: &Session) -> bool {
    session.container_mount_credentials
        && session.exec_mode == "docker-run"
        && session.container_source != "compose"
}
