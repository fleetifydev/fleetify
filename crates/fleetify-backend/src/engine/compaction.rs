//! Compacting a session's history and reseeding the next turn with the summary.

use super::*;

/// Run an app-owned compaction end-to-end, streaming compaction_status →
/// compaction_progress* → compaction_done through the turn's emitter. Shared by the
/// manual /compact path and the auto-compaction gate (trigger = "manual" or
/// "auto"). Does NOT touch session status or return — the caller decides what
/// happens next (manual short-circuits the turn; auto continues it).
///
/// A terminal-linked session is not compacted: the compactor drops the
/// upstream id, and such a session stays on its CLI conversation. It gets
/// the failure envelope with the reason, and nothing of it is touched.
pub(super) async fn run_compaction(
    st: &AppState,
    emitter: &Emitter,
    session: &Session,
    command: &str,
    trigger: &str,
) {
    use crate::services::compactor;
    let (sid, provider) = (session.id.as_str(), session.tool.as_str());
    let model = session.model_name.as_deref();
    if let Some(reason) = cli_sessions::compaction_refusal(session) {
        emitter
            .emit(compactor::compaction_failed_event(sid, provider, reason))
            .await;
        return;
    }
    emitter
        .emit(compactor::compaction_status_event(sid, provider, command))
        .await;
    // Pump progress events from the (sync) summariser callback onto the async
    // turn's emitter via an unbounded channel. The closure owns `tx`, so when
    // compaction returns the channel closes and the pump task drains.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let emitter_pump = emitter.clone();
    let pump = tokio::spawn(async move {
        while let Some(v) = rx.recv().await {
            emitter_pump.emit(v).await;
        }
    });
    let sid_cb = sid.to_string();
    let result = compactor::compact_session_streaming(&st.auth.pool, sid, move |pct, phase| {
        let _ = tx.send(compactor::compaction_progress_event(&sid_cb, pct, phase));
    })
    .await;
    let _ = pump.await;
    match result {
        Ok(r) => {
            emitter
                .emit(compactor::compaction_done_event(
                    sid, provider, model, trigger, &r,
                ))
                .await;
        }
        Err(e) => {
            emitter
                .emit(compactor::compaction_failed_event(
                    sid,
                    provider,
                    &e.to_string(),
                ))
                .await;
        }
    }
}

/// The auto-compaction gate of a send to `session` that got its turn
/// ([`admit_send`]), and whether it still gets it.
///
/// When the model's context is near full from earlier turns, the row is
/// compacted before this turn, as Claude Code does, and the turn goes on in
/// the room that frees. `compact` runs the compaction on a copy of the row.
/// The compactor sets `compact_reseed_pending` and clears the upstream id,
/// so `session` is read again: the turn starts a new provider session,
/// seeded with the summary.
///
/// `should_auto_compact` is the rule. What it is given is asked from cheap
/// to dear, each part only while the answer can still be yes. First what
/// the row says: a terminal-linked session stays on its CLI conversation,
/// and a reseed that is already pending waits for its turn. Then how full
/// the context is, one query. Last whether the conversation is long enough
/// to compact, which reads every message. Without that last part a
/// near-full but very short conversation (one huge pasted blob, say) would
/// trigger a compaction that fails `MIN_MESSAGE_COUNT` at once, with a "too
/// short to compact" error the user never asked for.
///
/// The guard's answer is from before the compaction, a model call of up to
/// two minutes. The user can open the conversation in a terminal meanwhile,
/// and the poller then links the row: the compactor leaves such a row on
/// its conversation (`compactor::compact_session_streaming`), and a turn
/// would make a second writer of it. So once a compaction ran, whatever
/// came of it, the turn is asked about again (`guard::begin_turn_over`), on
/// the row as it is then, over `listings`. A turn it refuses gets none, as
/// in [`admit_send`]. Without a compaction the listings are never asked for.
pub(super) async fn compact_if_full<C, CF, L>(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    session: &mut Session,
    compact: C,
    listings: L,
) -> Admission
where
    C: FnOnce(Session) -> CF,
    CF: std::future::Future<Output = ()>,
    L: std::future::Future<Output = Vec<cli_sessions::AccountListing>>,
{
    use crate::services::compactor;
    let terminal_linked = cli_sessions::is_terminal_linked(session);
    let reseed_pending = session.compact_reseed_pending;
    if terminal_linked || reseed_pending {
        return Admission::Turn;
    }
    let fill = compactor::context_fill(pool, &session.id, session.model_name.as_deref())
        .await
        .map(f64::from);
    let compactable =
        cli_sessions::context_is_full(fill) && compactor::is_compactable(pool, &session.id).await;
    if !should_auto_compact(fill, compactable, reseed_pending, terminal_linked) {
        return Admission::Turn;
    }
    compact(session.clone()).await;
    if let Ok(reloaded) = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&session.id)
        .fetch_one(pool)
        .await
    {
        *session = reloaded;
    }
    if let GuardOutcome::Refuse(info) = guard::begin_turn_over(pool, sm, session, listings).await {
        tracing::info!(
            target: "fleet-backend",
            session_id = %session.id,
            open = ?info.open,
            "send refused after its compaction: the session is open outside Fleetify, \
             or that could not be checked"
        );
        return Admission::Refused(guard::refusal_event(&session.id, &info));
    }
    Admission::Turn
}

/// The text of the turn after a compaction, whoever sends it: the composer
/// ([`run_send_flow`]) or a dispatch ([`run_dispatched_task`]).
///
/// The compactor cleared the row's upstream id, so that CLI providers start
/// a fresh provider session and the model's context is really freed, and
/// set `compact_reseed_pending`. That turn starts a conversation of its own,
/// also on a row made to continue or resume one ([`turn_mode`]), and the
/// summary goes in front of `text`, so the agent keeps what came before.
/// Provider-agnostic: the summary rides on the text every bridge sends. The
/// guard judges such a row the same way (`cli_sessions::guard`).
///
/// Nothing is written here. The one-shot flag is consumed once the turn's
/// bridge has taken it ([`consume_reseed`]). A turn that gets no bridge, or
/// whose bridge refuses it (`send_message` returns an error), leaves the row
/// as it was, and the next turn reseeds. Any other row's text is left as it
/// is.
pub(super) fn reseed_after_compaction(session: &Session, text: String) -> String {
    if !session.compact_reseed_pending {
        return text;
    }
    match session
        .compact_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sum) => format!(
            "[Continuing after a /compact. The earlier conversation was replaced by this summary — use it as the context for everything that came before:]\n\n{sum}\n\n---\n\n{text}"
        ),
        None => text,
    }
}

/// The mode the Claude bridge starts a turn on `session` in: `new` while a
/// reseed waits ([`reseed_after_compaction`]), whatever mode the row was made
/// in, else the row's own. Read from the flag the guard reads, so the two
/// agree, whatever the order of the steps before the bridge is built.
pub(super) fn turn_mode(session: &Session) -> String {
    if session.compact_reseed_pending {
        "new".to_string()
    } else {
        session.session_mode.clone()
    }
}

/// Consume the reseed of a turn on `session` that its bridge has taken:
/// `send_message` returned `Ok` ([`reseed_after_compaction`]).
///
/// That isn't always a CLI that runs. The Claude bridge starts its CLI before
/// it answers, except for a terminal-linked row whose conversation it can't
/// find, which fails without one. Codex, Kimi, OpenCode and the HTTP bridges
/// answer first and start in a task of their own, so a start that fails
/// comes as an error event, after the flag is gone.
///
/// A turn that ends before the provider has established a session leaves
/// the row with neither the flag nor an upstream id. The next turn then runs
/// the row's own mode: `--continue` on a row made to continue or resume a
/// conversation, which the guard judges as such, and a new conversation
/// without the summary on any other row.
pub(super) async fn consume_reseed(pool: &sqlx::SqlitePool, session: &Session) {
    if !session.compact_reseed_pending {
        return;
    }
    if let Err(e) = sqlx::query("UPDATE sessions SET compact_reseed_pending = 0 WHERE id = ?")
        .bind(&session.id)
        .execute(pool)
        .await
    {
        tracing::warn!(
            session = %session.id,
            error = %e,
            "could not consume the reseed of a turn after a compaction: the next turn reseeds too"
        );
    }
}
