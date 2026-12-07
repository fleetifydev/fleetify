//! One send exchange: the turn plus the follow-up rounds it asks for.

use super::*;

/// Store the upstream id a turn on `session_id` reported
/// (`cli_sessions::store_turn_upstream`), for the turn's end in the chat and
/// in a dispatch alike.
///
/// A write that fails leaves the row with the id it had: its next turn
/// resumes that conversation, or continues the newest one in its folder
/// when that one is gone. So the failure is logged.
pub(super) async fn store_reported_upstream(
    pool: &sqlx::SqlitePool,
    session_id: &str,
    reported: &str,
) {
    if let Err(e) = cli_sessions::store_turn_upstream(pool, session_id, reported).await {
        tracing::warn!(
            session = %session_id,
            error = %e,
            "could not store the upstream id a turn reported, so the row keeps the one it had"
        );
    }
}

/// The exchange a send starts, run by the session runtime
/// (`ChatTurnDriver`) as one of its turns: the send's own turn
/// ([`run_send_flow`]) and, when a staff turn asks for a follow-up
/// ([`FollowUp`]), the follow-up turns that give it what it asked for, at
/// most [`MAX_HISTORY_ROUNDS`] for the message.
///
/// The follow-ups run inside the runtime's turn, so no queued send starts
/// between them, and Interrupt or Stop ends them as it ends any turn: none
/// starts once either has reached the turn.
pub(crate) async fn run_send_exchange(
    st: AppState,
    ctx: TurnContext,
    bridges: Arc<Mutex<HashMap<String, AnyBridge>>>,
    mut session: Session,
    mut text: String,
    mut command_id: String,
) -> TurnEnd {
    let sid = session.id.clone();
    // The user's message the exchange answers, and the follow-ups it has left.
    let mut question = question_of(&text).to_string();
    let mut history_rounds = MAX_HISTORY_ROUNDS;
    // The rows the exchange's earlier turns stored, which the runtime's turn
    // replays to a window that attaches mid-exchange.
    let mut replayed: Vec<String> = Vec::new();
    // Each message of the user's is a request of its own, which the tasks
    // its turns give out belong to. The send that hands a session the
    // reports of those tasks, which the backend made, is that request's
    // turn. It shows in the chat as one line, so its stored message is
    // replayed as that frame, as a follow-up's is.
    if let Some(results) = st.intelligence.exchange_begins(
        &session,
        &text,
        &command_id,
        &question,
        starts_a_request(&text),
    ) {
        question = results.request.clone().unwrap_or_default();
        replayed.push(command_id.clone());
        ctx.emitter
            .emit(json!({
                "type": "agent_results_injected",
                "session_id": sid,
                "count": results.count,
                "request": results.request,
            }))
            .await;
    }
    // A message from another agent shows in the chat once its turn is let
    // in (`run_send_flow`).
    let end = loop {
        let (end, history) = run_send_flow(
            st.clone(),
            ctx.clone(),
            Arc::clone(&bridges),
            session,
            text,
            command_id,
            history_rounds,
            &mut replayed,
        )
        .await;
        let Some(read) = history else {
            break end;
        };
        let next = if ctx.is_interrupted() {
            None
        } else {
            sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
                .bind(&sid)
                .fetch_optional(&st.auth.pool)
                .await
                .ok()
                .flatten()
        };
        let Some(next) = next else {
            // The renderer was told the exchange goes on: it ends here.
            ctx.emitter
                .emit(json!({"type": "status", "status": "done", "session_id": sid}))
                .await;
            break end;
        };
        history_rounds = history_rounds.saturating_sub(1);
        tracing::info!(
            target: "fleet-backend",
            session_id = %sid,
            agents = read.session_ids.len(),
            rounds_left = history_rounds,
            "follow-up turn with agent histories"
        );
        ctx.emitter
            .emit(json!({
                "type": "agent_context_injected",
                "session_id": sid,
                "session_ids": read.session_ids,
                "continues": true,
            }))
            .await;
        session = next;
        text = st
            .intelligence
            .follow_up_text(&question, &read, history_rounds == 0);
        // The follow-up's message is stored under an ID of its own: the
        // send's ID already names the user's message.
        command_id = uuid::Uuid::new_v4().to_string();
        replayed.push(command_id.clone());
    };
    st.intelligence.exchange_ends(&sid);
    end
}

/// A turn that failed before the agent answered: `error` goes to the
/// session, the session goes back to idle, and the turn ends with `reason`.
pub(super) async fn fail_turn(
    st: &AppState,
    ctx: &TurnContext,
    sid: &str,
    stage: FailStage,
    error: String,
    reason: String,
) -> (TurnEnd, Option<FollowUp>) {
    ctx.emitter
        .emit(json!({"type":"error","session_id":sid,"error":error}))
        .await;
    guard::end_turn(&st.auth.pool, st.sm, sid, "idle").await;
    (TurnEnd::Failed { stage, reason }, None)
}

/// A turn on a server refused before its agent started ([`prepare`]): the
/// refusal's card goes to the session, with no `error` frame besides it,
/// the session goes back to idle, and the turn ends with the refusal's
/// words.
pub(super) async fn fail_turn_refused(
    st: &AppState,
    ctx: &TurnContext,
    sid: &str,
    r: &RemoteRefusal,
) -> (TurnEnd, Option<FollowUp>) {
    ctx.emitter.emit(refusal_frame(sid, r)).await;
    guard::end_turn(&st.auth.pool, st.sm, sid, "idle").await;
    (
        TurnEnd::Failed {
            stage: FailStage::Preparing,
            reason: r.message.clone(),
        },
        None,
    )
}
