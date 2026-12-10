//! The prompts a bridge's permission requests, blocking requests and
//! questions become.

use std::sync::Arc;

use fleetify_session_runtime::{PromptBook, PromptSpec};
use serde_json::{json, Map, Value};

use crate::bridges::permission::{subject, PermissionHandler, PromptSource, Subject};
use crate::bridges::questions::{Answer, Asker, Question};

/// The permission callback a bridge asks the person through, for one turn:
/// each request becomes a `tool_permission_request` prompt of the session,
/// shown to every window that follows it and answered from any of them. It
/// returns whether the person approved; a prompt cancelled with its turn
/// (Interrupt, Stop, or the turn's end) denies.
///
/// The request is read in the shape of the bridge that sent it (`source`):
/// the card gets the tool, the command or path, and the whole input. "Always
/// allow" covers the request's own always-allow key (the tool plus exactly
/// the command, path or raw input the card showed), and only a request with
/// one offers it. The key is the prompt's `auto_key`, and the frame carries
/// it as `always_key`, for the answer to name: the runtime records an
/// "Always allow" answer only when it names the prompt's own key, so a
/// window can't widen what it covers.
///
/// A turn of `session_id` on an `ask` server neither offers nor honours
/// "Always allow" ([`without_always`]).
pub fn permission_handler(
    session_id: &str,
    source: PromptSource,
    prompts: &PromptBook,
) -> PermissionHandler {
    let sid = session_id.to_owned();
    let prompts = prompts.clone();
    Arc::new(move |tool_name: String, input: Value| {
        let (sid, prompts) = (sid.clone(), prompts.clone());
        Box::pin(async move {
            let mut spec = permission_prompt(source, &tool_name, input);
            if crate::services::remote::run::forbids_always(&sid) {
                spec = without_always(spec);
            }
            prompts
                .ask(spec)
                .await
                .is_some_and(|answer| answer["approved"] == true)
        })
    })
}

/// `spec` with no "Always allow": the card doesn't offer it, and no
/// remembered one answers it. A turn on an `ask` server asks every time
/// (spec §9.3): one click would otherwise turn `ask` into `full`.
pub(crate) fn without_always(mut spec: PromptSpec) -> PromptSpec {
    spec.fields
        .insert("can_always_allow".into(), Value::Bool(false));
    spec.fields.remove("always_key");
    spec.auto_key = None;
    spec
}

/// The `tool_permission_request` prompt for a bridge's request to run
/// `tool_name` with `input`, read in the shape of the bridge that sent it
/// ([`permission_handler`]). It opens under a new ID.
pub(crate) fn permission_prompt(source: PromptSource, tool_name: &str, input: Value) -> PromptSpec {
    let Subject {
        tool,
        description,
        summary,
        input: shown_input,
        always_key,
    } = subject(source, tool_name, &input);
    let mut fields = Map::new();
    // Today's frame always carries the tool's name, even an empty one.
    fields.insert("tool_name".into(), Value::String(tool.clone()));
    fields.insert(
        "tool_description".into(),
        description.map_or(Value::Null, Value::from),
    );
    fields.insert("command".into(), Value::String(summary));
    fields.insert("input".into(), shown_input);
    // Never for the browser's eval, nor for a request with nothing precise
    // to scope one "Always allow" to: the card offers it only then.
    fields.insert("can_always_allow".into(), Value::Bool(always_key.is_some()));
    if let Some(key) = &always_key {
        fields.insert("always_key".into(), Value::String(key.clone()));
    }
    PromptSpec {
        wire_type: "tool_permission_request".into(),
        id: None,
        tool_name: tool,
        fields,
        subject: input,
        auto_key: always_key,
    }
}

/// The handler for an agent's blocking request to the person (a question, a
/// plan to accept), for one turn: the request becomes a `wire_type` prompt of
/// the session, carrying the request's own fields, and the answer comes back
/// as it was given. A prompt cancelled with its turn answers
/// `{"outcome":{"outcome":"cancelled"}}`.
pub fn request_handler(
    prompts: &PromptBook,
    wire_type: &'static str,
) -> crate::bridges::acp::RequestHandler {
    let prompts = prompts.clone();
    Arc::new(move |request: Value| {
        let prompts = prompts.clone();
        Box::pin(async move {
            let fields = match &request {
                Value::Object(map) => map.clone(),
                _ => Map::new(),
            };
            let spec = PromptSpec {
                wire_type: wire_type.into(),
                id: None,
                tool_name: String::new(),
                fields,
                subject: request,
                auto_key: None,
            };
            Ok(prompts
                .ask(spec)
                .await
                .unwrap_or_else(|| json!({"outcome": {"outcome": "cancelled"}})))
        })
    })
}

/// The session's question card, for a bridge's own questions
/// (`bridges::questions`): an `ask_user_question` prompt, which the card
/// answers as it answers Claude's `ask_user`. Its open card counts as the
/// turn waiting on the user.
pub fn question_asker(session_id: &str, prompts: &PromptBook) -> Asker {
    let (sid, prompts) = (session_id.to_string(), prompts.clone());
    Arc::new(move |questions: Vec<Question>| {
        let (sid, prompts) = (sid.clone(), prompts.clone());
        Box::pin(async move {
            let _waiting = crate::services::metrics::live::waiting(&sid);
            answers_of(prompts.ask(question_prompt(&questions)).await)
        })
    })
}

/// The `ask_user_question` prompt that puts `questions` on the card.
pub(crate) fn question_prompt(questions: &[Question]) -> PromptSpec {
    let questions = serde_json::to_value(questions).unwrap_or_else(|_| json!([]));
    let mut fields = Map::new();
    fields.insert("questions".into(), questions.clone());
    PromptSpec {
        wire_type: "ask_user_question".into(),
        id: None,
        tool_name: String::new(),
        fields,
        subject: json!({ "questions": questions }),
        auto_key: None,
    }
}

/// The answers of an answered card; `None` when it was skipped, closed or
/// never answered.
pub(crate) fn answers_of(outcome: Option<Value>) -> Option<Vec<Answer>> {
    let outcome = outcome?;
    if outcome.get("answered").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    serde_json::from_value(outcome.get("answers")?.clone()).ok()
}
