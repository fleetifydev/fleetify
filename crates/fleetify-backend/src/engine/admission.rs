//! Whether a send may start a turn now.

use super::*;

/// Whether a send gets a turn ([`admit_send`]).
#[derive(Debug, PartialEq)]
pub(super) enum Admission {
    /// The turn starts.
    Turn,
    /// It gets none, and the event tells the sender why.
    Refused(Value),
    /// It gets none, and nothing is said.
    Dropped,
}

/// Whether a send of `text` to `session` gets a turn, asked before anything
/// of the turn happens. A send that gets none changes nothing: no message
/// is stored, and the status stays as it is.
///
/// - Enhance's rewrite and the auto-intro get none on a terminal-linked row
///   (R52). They are prompts of Fleetify's own, and the row's conversation
///   is the user's: the CLI would write them into it, and the terminal would
///   show them from then on, in the context of every later turn too.
///   Enhance is told why ([`enhance_refusal`]). The auto-intro is dropped
///   without a word: the renderer sends none for such a row, and nobody
///   asked for it. This comes before the guard, which treats a turn that may
///   start as the user's send: it adopts the row and brings its mirror up
///   to date.
/// - A `/compact` gets none on a terminal-linked row either (R66), before
///   the guard too. Fleetify's compaction takes a row off its CLI
///   conversation, and Claude Code compacts that conversation itself. The
///   composer gets the failed compaction it ends its wait on, with the
///   reason (`cli_sessions::COMPACTION_REFUSAL`).
/// - A session that is open elsewhere, or that can't be checked, gets none
///   (`guard::begin_turn`). The composer takes the message back.
///
/// A prompt whose turn stopped at a sign-in card comes again behind
/// [`RESUME_MARKER`] once the sign-in is done, and is judged as the prompt
/// it was.
pub(super) async fn admit_send(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
    session: &Session,
    text: &str,
) -> Admission {
    if cli_sessions::is_terminal_linked(session) {
        let text = text
            .strip_prefix(RESUME_MARKER)
            .map_or(text, |prompt| prompt.trim_start_matches('\n'));
        if text.starts_with(ENHANCE_MARKER) {
            tracing::info!(
                target: "fleet-backend",
                session_id = %session.id,
                "Enhance refused: the session mirrors a CLI conversation of the user's"
            );
            return Admission::Refused(enhance_refusal(session));
        }
        if text.starts_with(AUTO_INTRO_MARKER) {
            tracing::info!(
                target: "fleet-backend",
                session_id = %session.id,
                "auto-intro dropped: the session mirrors a CLI conversation of the user's"
            );
            return Admission::Dropped;
        }
        if text.starts_with(COMPACTION_MARKER) {
            tracing::info!(
                target: "fleet-backend",
                session_id = %session.id,
                "compaction refused: the session mirrors a CLI conversation of the user's"
            );
            return Admission::Refused(crate::services::compactor::compaction_failed_event(
                &session.id,
                &session.tool,
                cli_sessions::COMPACTION_REFUSAL,
            ));
        }
    }
    if let GuardOutcome::Refuse(info) = guard::begin_turn(pool, sm, session).await {
        tracing::info!(
            target: "fleet-backend",
            session_id = %session.id,
            open = ?info.open,
            "send refused: the session is open outside Fleetify, or that could not be checked"
        );
        return Admission::Refused(guard::refusal_event(&session.id, &info));
    }
    Admission::Turn
}

/// What Enhance gets on a terminal-linked row ([`admit_send`]): the refusal
/// of a send, which ends the composer's wait for the rewrite, with a reason
/// the renderer shows instead of its own words. Whether the session is open
/// elsewhere isn't asked, so what the refusal carries of that is what the
/// row last showed, as for a refusal that couldn't check.
pub(super) fn enhance_refusal(session: &Session) -> Value {
    let mut event = guard::refusal_event(
        &session.id,
        &guard::ExternalInfo {
            open: None,
            where_: session.external_where.clone(),
            state: session.external_state.clone(),
            release: "none".to_string(),
            can_copy: false,
        },
    );
    if let Some(fields) = event.as_object_mut() {
        fields.insert(
            "reason".to_string(),
            Value::from(cli_sessions::ENHANCE_REFUSAL),
        );
    }
    event
}
