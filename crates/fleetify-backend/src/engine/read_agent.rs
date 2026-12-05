//! The follow-up rounds of a send exchange, and what the engine knows of
//! the texts of its own turns.

use super::*;

/// How many follow-up turns one message gets ([`FollowUp`]). The last one is
/// told that no further one follows.
pub const MAX_HISTORY_ROUNDS: u32 = 3;

/// The user's message as a follow-up with agent histories repeats it: the
/// fleet status block the renderer puts after a message to Fleet left out.
/// Bridges that keep no conversation across turns (the HTTP providers) get
/// the question this way too.
pub(super) fn question_of(text: &str) -> &str {
    let text = text
        .strip_prefix(RESUME_MARKER)
        .map_or(text, |t| t.trim_start_matches('\n'));
    text.split("\n---\n[FLEET STATUS]")
        .next()
        .unwrap_or(text)
        .trim()
}

/// `handler`, counting the time its prompt is open as the session's turn waiting on the user
/// (`services::metrics`): a turn that waits an hour for an answer is not a slow one.
pub(super) fn waits_on_user(
    session_id: &str,
    handler: crate::bridges::permission::PermissionHandler,
) -> crate::bridges::permission::PermissionHandler {
    let sid = session_id.to_string();
    Arc::new(move |tool_name, tool_input| {
        let (handler, sid) = (Arc::clone(&handler), sid.clone());
        Box::pin(async move {
            let _waiting = metrics::live::waiting(&sid);
            handler(tool_name, tool_input).await
        })
    })
}

/// [`waits_on_user`] for a question or a plan put to the user.
pub(crate) fn asks_user(
    session_id: &str,
    handler: crate::bridges::acp::RequestHandler,
) -> crate::bridges::acp::RequestHandler {
    let sid = session_id.to_string();
    Arc::new(move |params| {
        let (handler, sid) = (Arc::clone(&handler), sid.clone());
        Box::pin(async move {
            let _waiting = metrics::live::waiting(&sid);
            handler(params).await
        })
    })
}

/// Whether a send is a message of the user's, which starts a request,
/// rather than one of the app's own turns.
pub(super) fn starts_a_request(text: &str) -> bool {
    let text = text
        .strip_prefix(RESUME_MARKER)
        .map_or(text, |t| t.trim_start_matches('\n'));
    ![
        AGENT_HISTORY_MARKER,
        AGENT_RESULTS_MARKER,
        AGENT_MESSAGE_MARKER,
        COMPACTION_MARKER,
        AUTO_INTRO_MARKER,
        ENHANCE_MARKER,
    ]
    .iter()
    .any(|marker| text.starts_with(marker))
}

/// The text of a turn's content: its text blocks, joined.
pub fn staff_text(content: &[Value]) -> String {
    content
        .iter()
        .filter_map(|b| {
            if b.get("type").and_then(|x| x.as_str()) == Some("text") {
                b.get("text").and_then(|x| x.as_str())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("")
}
