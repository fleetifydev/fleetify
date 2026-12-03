//! Permission prompts of the turns the Fleet dispatches.
//!
//! A turn the Fleet sends runs in the background, bound to no window, so
//! until now its bridge had nobody to ask and refused every approval. Its
//! prompts now go to every window subscribed to the target session: the
//! session's own view shows the dialog and the Fleet map shows the card,
//! and an answer from either resolves the prompt here (`routers::chat`'s
//! `permission_response` arm falls back to [`resolve`]). A prompt nobody
//! answers within [`PROMPT_TIMEOUT`] is refused, so a turn doesn't wait
//! forever on a window that closed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::bridges::permission::{PermissionHandler, PermissionSession, PromptSource};
use crate::session_manager::SessionManager;

/// How long a dispatched turn's prompt waits for an answer.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// session id → the prompts its dispatched turns wait on. One per session,
/// so an "Always allow" given in one session doesn't carry to another.
fn sessions() -> &'static Mutex<HashMap<String, Arc<PermissionSession>>> {
    static MAP: OnceLock<Mutex<HashMap<String, Arc<PermissionSession>>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// session id → the handler of its dispatched Claude turn. Claude asks
/// through the backend's permission endpoint, which finds the handler by
/// session id ([`claude_handler`]).
fn claude_handlers() -> &'static Mutex<HashMap<String, PermissionHandler>> {
    static MAP: OnceLock<Mutex<HashMap<String, PermissionHandler>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// The handler a dispatched turn's bridge asks through: each prompt goes to
/// the windows subscribed to `session_id` and waits for an answer, refused
/// after [`PROMPT_TIMEOUT`].
pub fn handler(
    sm: &'static SessionManager,
    session_id: &str,
    source: PromptSource,
) -> PermissionHandler {
    let ps = sessions()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(session_id.to_string())
        .or_insert_with(|| Arc::new(PermissionSession::new()))
        .clone();
    let sid = session_id.to_string();
    let inner = ps.make_handler(source, move |mut payload| {
        if let Value::Object(ref mut m) = payload {
            m.insert("session_id".into(), Value::String(sid.clone()));
        }
        sm.send_to_session_ws(&sid, payload);
        Box::pin(async {})
    });
    let session = session_id.to_string();
    let h: PermissionHandler = Arc::new(move |tool: String, input: Value| {
        let inner = inner.clone();
        let session = session.clone();
        Box::pin(async move {
            match tokio::time::timeout(PROMPT_TIMEOUT, inner(tool, input)).await {
                Ok(approved) => approved,
                Err(_) => {
                    tracing::warn!(target: "perm", session = %session, "dispatched turn's prompt went unanswered; refused");
                    false
                }
            }
        })
    });
    if source == PromptSource::Claude {
        claude_handlers()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(session_id.to_string(), h.clone());
    }
    h
}

/// The handler of `session_id`'s dispatched Claude turn, for the permission
/// endpoint when no window registered one.
pub fn claude_handler(session_id: &str) -> Option<PermissionHandler> {
    claude_handlers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(session_id)
        .cloned()
}

/// Answer a dispatched turn's prompt. `false` when none of `session_id`'s
/// dispatched turns waits on `req_id`.
pub async fn resolve(session_id: &str, req_id: &str, approved: bool, always: bool) -> bool {
    let ps = sessions()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(session_id)
        .cloned();
    match ps {
        Some(ps) => ps.resolve(req_id, approved, always).await,
        None => false,
    }
}
