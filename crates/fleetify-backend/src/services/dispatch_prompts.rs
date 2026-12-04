//! Permission prompts of the turns the Fleet dispatches.
//!
//! A turn the Fleet sends runs in the background, bound to no window, but it
//! holds the target session's turn in the session runtime
//! (`Supervisor::begin_external_turn`), so its prompts are the session's own,
//! as a window turn's are (`session_runtime::permission_handler`): each one
//! goes to every window subscribed to the target session (the session's own
//! view shows the dialog and the Fleet map the card), is shown again to a
//! window that reopens or resumes, and is answered by its ID and digest from
//! any of them; the first answer closes it. A prompt nobody answers within
//! [`PROMPT_TIMEOUT`] is refused through the same answer path, so its card
//! closes everywhere and the turn goes on without the step.
//!
//! Claude asks through the backend's permission endpoint, which finds a
//! window turn's handler in `AppState::permission_registry`. A dispatched
//! Claude turn's handler is found here instead ([`claude_handler`]), for as
//! long as its [`ClaudeRegistration`] lives.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use fleetify_session_runtime::{request_digest, Command, Op, PromptBook, Supervisor};
use serde_json::{json, Value};

use crate::bridges::permission::{PermissionHandler, PromptSource};
use crate::bridges::questions::{Asker, Question};
use crate::services::session_runtime::{answers_of, permission_prompt, question_prompt};

/// How long a dispatched turn's prompt waits for an answer.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// How long the refusal of an unanswered prompt may wait to be applied, and
/// how long the turn then waits to hear it.
const REFUSAL_WAIT: Duration = Duration::from_secs(60);

/// The prompts of a dispatched turn, known once the turn holds its session,
/// which is before its bridge is built. Its handler reads them from here; a
/// request made while they aren't set is refused.
pub type TurnPrompts = Arc<OnceLock<PromptBook>>;

/// session id → the handler of its dispatched Claude turn.
fn claude_handlers() -> &'static Mutex<HashMap<String, PermissionHandler>> {
    static MAP: OnceLock<Mutex<HashMap<String, PermissionHandler>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// The handler a dispatched turn's bridge asks through: each request becomes
/// a `tool_permission_request` prompt of `session_id`, read in the shape of
/// the bridge that sent it (`source`), and waits for an answer, refused after
/// [`PROMPT_TIMEOUT`]. A prompt cancelled with the turn (Stop, the turn's
/// end) denies.
pub fn handler(
    rt: Arc<Supervisor>,
    session_id: &str,
    prompts: &TurnPrompts,
    source: PromptSource,
) -> PermissionHandler {
    let sid = session_id.to_owned();
    let prompts = Arc::clone(prompts);
    Arc::new(move |tool_name: String, input: Value| {
        let (rt, sid, prompts) = (Arc::clone(&rt), sid.clone(), Arc::clone(&prompts));
        Box::pin(async move {
            let Some(book) = prompts.get().cloned() else {
                tracing::warn!(target: "perm", session = %sid, "a dispatched turn asked before it held its session; refused");
                return false;
            };
            let mut spec = permission_prompt(source, &tool_name, input);
            // Its own ID, so the refusal below can name it.
            let id = uuid::Uuid::new_v4().to_string();
            spec.id = Some(id.clone());
            let digest = request_digest(&spec.wire_type, &spec.tool_name, &spec.subject);
            let asked = book.ask(spec);
            tokio::pin!(asked);
            let answer = match tokio::time::timeout(PROMPT_TIMEOUT, &mut asked).await {
                Ok(answer) => answer,
                Err(_) => {
                    tracing::warn!(target: "perm", session = %sid, prompt = %id, "a dispatched turn's prompt went unanswered; refused");
                    close(
                        &rt,
                        &sid,
                        &id,
                        &digest,
                        json!({ "approved": false, "expired": true }),
                    )
                    .await;
                    // The refusal, or an answer that came just before it.
                    tokio::time::timeout(REFUSAL_WAIT, asked)
                        .await
                        .ok()
                        .flatten()
                }
            };
            answer.is_some_and(|a| a["approved"] == true)
        })
    })
}

/// The question card of a dispatched turn's session, for its bridge's own
/// questions (`bridges::questions`). Unanswered after [`PROMPT_TIMEOUT`], it
/// is closed as skipped, as an unanswered permission prompt is refused.
pub fn question_asker(rt: Arc<Supervisor>, session_id: &str, prompts: &TurnPrompts) -> Asker {
    let sid = session_id.to_owned();
    let prompts = Arc::clone(prompts);
    Arc::new(move |questions: Vec<Question>| {
        let (rt, sid, prompts) = (Arc::clone(&rt), sid.clone(), Arc::clone(&prompts));
        Box::pin(async move {
            let Some(book) = prompts.get().cloned() else {
                tracing::warn!(target: "perm", session = %sid, "a dispatched turn asked before it held its session; skipped");
                return None;
            };
            let _waiting = crate::services::metrics::live::waiting(&sid);
            let mut spec = question_prompt(&questions);
            let id = uuid::Uuid::new_v4().to_string();
            spec.id = Some(id.clone());
            let digest = request_digest(&spec.wire_type, &spec.tool_name, &spec.subject);
            let asked = book.ask(spec);
            tokio::pin!(asked);
            let answer = match tokio::time::timeout(PROMPT_TIMEOUT, &mut asked).await {
                Ok(answer) => answer,
                Err(_) => {
                    tracing::warn!(target: "perm", session = %sid, prompt = %id, "a dispatched turn's question went unanswered; closed");
                    close(
                        &rt,
                        &sid,
                        &id,
                        &digest,
                        json!({ "answered": false, "expired": true }),
                    )
                    .await;
                    tokio::time::timeout(REFUSAL_WAIT, asked)
                        .await
                        .ok()
                        .flatten()
                }
            };
            answers_of(answer)
        })
    })
}

/// Answers the open prompt `prompt_id` of `session_id` with `answer`, as a
/// window would (a denial, a skipped question): the answer is logged and
/// every window's card closes.
async fn close(rt: &Supervisor, session_id: &str, prompt_id: &str, digest: &str, answer: Value) {
    let expires_at_ms = chrono::Utc::now().timestamp_millis() + REFUSAL_WAIT.as_millis() as i64;
    let cmd = Command {
        id: uuid::Uuid::new_v4().to_string(),
        owner_epoch: None,
        expires_at_ms,
        op: Op::Answer {
            prompt_id: prompt_id.to_owned(),
            digest: digest.to_owned(),
            answer,
            always_tool: None,
        },
    };
    let outcome = rt.command(session_id, cmd).await;
    tracing::debug!(target: "perm", session = %session_id, prompt = %prompt_id, ?outcome, "unanswered prompt closed");
}

/// Makes `handler` the one the permission endpoint finds for `session_id`'s
/// dispatched Claude turn, until the returned registration is dropped. Only a
/// turn that holds the session registers, so it never takes the place of the
/// handler of a turn still running.
pub fn register_claude(session_id: &str, handler: &PermissionHandler) -> ClaudeRegistration {
    claude_handlers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(session_id.to_owned(), Arc::clone(handler));
    ClaudeRegistration {
        session_id: session_id.to_owned(),
        handler: Arc::clone(handler),
    }
}

/// A dispatched Claude turn's handler, registered while it lives.
pub struct ClaudeRegistration {
    session_id: String,
    handler: PermissionHandler,
}

impl Drop for ClaudeRegistration {
    fn drop(&mut self) {
        let mut map = claude_handlers().lock().unwrap_or_else(|p| p.into_inner());
        // Only its own: a later dispatched turn may have registered since.
        if map
            .get(&self.session_id)
            .is_some_and(|h| Arc::ptr_eq(h, &self.handler))
        {
            map.remove(&self.session_id);
        }
    }
}

/// The handler of `session_id`'s dispatched Claude turn, for the permission
/// endpoint when no window turn registered one.
pub fn claude_handler(session_id: &str) -> Option<PermissionHandler> {
    claude_handlers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(session_id)
        .cloned()
}
