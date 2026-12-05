//! Questions an agent puts to the user, in the shape of the app's question
//! card (`ask_user_question`): choices to pick, and a field for the user's
//! own answer. Each bridge maps its agent's own questions to these:
//!
//! - Claude Code asks through Fleetify's `ask_user` tool, already in this
//!   shape (`routers::internal`).
//! - Codex asks with `item/tool/requestUserInput` ([`codex_user_input`]).
//! - A Pi extension asks with a dialog: `select`, `confirm`, `input` or
//!   `editor` ([`pi_question`], [`pi_reply`]).
//!
//! The card itself is the session's (`session_runtime::question_asker`, or
//! `dispatch_prompts::question_asker` for a task Fleet gave out): an
//! [`Asker`] puts the questions to the user and waits for the answers.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// One question of a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub question: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub header: String,
    #[serde(default, rename = "multiSelect", skip_serializing_if = "is_false")]
    pub multi_select: bool,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// Whether the user may answer in their own words. A question with no
    /// options takes only them.
    #[serde(default = "yes", rename = "allowOther")]
    pub allow_other: bool,
    /// What the own-answer field shows while empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// What the own-answer field starts with, for the user to edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefill: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One question's answer: the labels the user picked, or their own words.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Answer {
    #[serde(default)]
    pub selected: Vec<String>,
}

/// Puts questions to the user on the app's card and waits for the answers,
/// one per question, in order. `None`: the user skipped them, or no window
/// could show them.
pub type Asker = Arc<
    dyn Fn(Vec<Question>) -> Pin<Box<dyn Future<Output = Option<Vec<Answer>>> + Send>>
        + Send
        + Sync,
>;

fn yes() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

// ── Codex ──

/// The handler for Codex's `item/tool/requestUserInput`: its questions on the
/// app's card. A question Codex marks `isOther` also takes the user's own
/// words, and a question with no options takes only them. A skipped card
/// answers nothing. A secret (`isSecret`: a key, a password) isn't put on the
/// card, since every answer the card gives is kept in the session's log:
/// Codex gets no answer to it and can ask for it in its reply instead.
pub fn codex_user_input(ask: Asker) -> super::codex_client::RequestHandler {
    Arc::new(move |params: Value| {
        let ask = Arc::clone(&ask);
        Box::pin(async move {
            let asked = codex_questions(&params);
            let answers = if asked.is_empty() {
                None
            } else {
                ask(asked.iter().map(|(_, q)| q.clone()).collect()).await
            };
            Ok(codex_answers(&asked, answers.as_deref()))
        })
    })
}

/// Codex's questions, each with its id.
fn codex_questions(params: &Value) -> Vec<(String, Question)> {
    params
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|q| q.get("isSecret").and_then(Value::as_bool) != Some(true))
        .filter_map(|q| {
            let id = q.get("id").and_then(Value::as_str)?.to_string();
            let options: Vec<QuestionOption> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| {
                    Some(QuestionOption {
                        label: o.get("label").and_then(Value::as_str)?.to_string(),
                        description: Some(str_of(o, "description"))
                            .filter(|d| !d.is_empty())
                            .map(str::to_string),
                    })
                })
                .collect();
            let allow_other =
                options.is_empty() || q.get("isOther").and_then(Value::as_bool).unwrap_or(false);
            Some((
                id,
                Question {
                    question: str_of(q, "question").to_string(),
                    header: str_of(q, "header").to_string(),
                    multi_select: false,
                    options,
                    allow_other,
                    placeholder: None,
                    prefill: None,
                },
            ))
        })
        .collect()
}

/// Codex's `ToolRequestUserInputResponse`: each question's answers by its id.
fn codex_answers(asked: &[(String, Question)], answers: Option<&[Answer]>) -> Value {
    let mut out = serde_json::Map::new();
    for ((id, _), a) in asked.iter().zip(answers.unwrap_or_default()) {
        out.insert(id.clone(), json!({ "answers": a.selected }));
    }
    json!({ "answers": out })
}

// ── Pi ──

/// The answers a Pi `confirm` dialog is given on the card.
const CONFIRM_YES: &str = "Yes";
const CONFIRM_NO: &str = "No";

/// Which Pi dialog a question came from, which says how its answer goes back.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PiDialog {
    Select,
    Confirm,
    Text,
}

/// A Pi extension's dialog, as a question of the card.
#[derive(Debug, Clone, PartialEq)]
pub struct PiQuestion {
    dialog: PiDialog,
    pub question: Question,
}

/// The question an `extension_ui_request` asks, when the user can answer it
/// on the card: a `select`, an `input`, an `editor`, or a `confirm` that
/// isn't the permission gate's (`gate_title`, which Fleetify answers by the
/// session's permission mode). `None` for anything else.
pub fn pi_question(record: &Value, gate_title: &str) -> Option<PiQuestion> {
    let title = str_of(record, "title").to_string();
    let text = |placeholder: Option<String>, prefill: Option<String>| Question {
        question: title.clone(),
        header: String::new(),
        multi_select: false,
        options: Vec::new(),
        allow_other: true,
        placeholder,
        prefill,
    };
    let (dialog, question) = match str_of(record, "method") {
        "select" => {
            let options: Vec<QuestionOption> = record
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str())
                .map(|label| QuestionOption {
                    label: label.to_string(),
                    description: None,
                })
                .collect();
            if options.is_empty() {
                return None;
            }
            (
                PiDialog::Select,
                Question {
                    options,
                    allow_other: false,
                    ..text(None, None)
                },
            )
        }
        "confirm" if title != gate_title => {
            let message = str_of(record, "message");
            let options = [CONFIRM_YES, CONFIRM_NO]
                .into_iter()
                .map(|label| QuestionOption {
                    label: label.to_string(),
                    description: None,
                })
                .collect();
            (
                PiDialog::Confirm,
                Question {
                    question: if message.is_empty() {
                        title.clone()
                    } else {
                        format!("{title}\n\n{message}")
                    },
                    options,
                    allow_other: false,
                    ..text(None, None)
                },
            )
        }
        "input" => (
            PiDialog::Text,
            text(
                Some(str_of(record, "placeholder"))
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
                None,
            ),
        ),
        "editor" => (
            PiDialog::Text,
            text(
                None,
                Some(str_of(record, "prefill"))
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            ),
        ),
        _ => return None,
    };
    Some(PiQuestion { dialog, question })
}

/// Pi's `extension_ui_response` to dialog `id`, for the user's `answers`
/// (`None`: skipped, which cancels the dialog).
pub fn pi_reply(id: &str, asked: &PiQuestion, answers: Option<&[Answer]>) -> Value {
    let picked = answers
        .and_then(|a| a.first())
        .and_then(|a| a.selected.first())
        .cloned();
    match (picked, asked.dialog) {
        (None, _) => json!({ "type": "extension_ui_response", "id": id, "cancelled": true }),
        (Some(v), PiDialog::Confirm) => {
            json!({ "type": "extension_ui_response", "id": id, "confirmed": v == CONFIRM_YES })
        }
        (Some(v), PiDialog::Select | PiDialog::Text) => {
            json!({ "type": "extension_ui_response", "id": id, "value": v })
        }
    }
}
