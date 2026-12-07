//! MCP elicitation through the gateway: a remote server's questions to the
//! user (`elicitation/create`, form mode) shown as Fleet's question card.
//!
//! The relay (`routers::internal::mcp_gateway`) declares the `elicitation`
//! capability on the agent's behalf, holds back the server's request from
//! the SSE stream, asks the user with the card and posts the answer back.
//! So every agent gets the server's questions, whether or not it supports
//! elicitation itself. This module is the part with no I/O: the capability,
//! splitting an SSE stream into events, and mapping a form to the card and
//! the card's answer back to the form.

use serde_json::{json, Map, Value};

/// The longest card header, in characters.
const HEADER_MAX: usize = 24;
/// The option a free-text field offers when it has no default: the card's
/// own-answer field takes the value.
const EMPTY_LABEL: &str = "(empty)";
const ACCEPT_LABEL: &str = "Accept";
const DECLINE_LABEL: &str = "Decline";

/// The agent's `initialize` request with `elicitation` added to its client
/// capabilities. `None` for any other body, or when the agent already
/// declares it: then the original body goes upstream.
pub fn with_elicitation_capability(body: &[u8]) -> Option<Vec<u8>> {
    let mut msg: Value = serde_json::from_slice(body).ok()?;
    if msg.get("method").and_then(Value::as_str) != Some("initialize") {
        return None;
    }
    let params = msg.get_mut("params")?.as_object_mut()?;
    let caps = params
        .entry("capabilities")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()?;
    if caps.contains_key("elicitation") {
        return None;
    }
    caps.insert("elicitation".into(), json!({}));
    serde_json::to_vec(&msg).ok()
}

/// Splits an SSE byte stream into whole events as chunks arrive. An event
/// ends at a blank line (`\n\n`, `\r\n\r\n` or `\r\r`); each block it returns
/// keeps that ending, so passing the blocks on unchanged rebuilds the stream
/// byte for byte.
#[derive(Default)]
pub struct SseSplitter {
    buf: Vec<u8>,
}

impl SseSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every event `chunk` completes, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(end) = event_end(&self.buf) {
            out.push(self.buf.drain(..end).collect());
        }
        out
    }

    /// What is left when the stream ends, passed on as it is.
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// Where the first complete event in `buf` ends (just past its blank line).
fn event_end(buf: &[u8]) -> Option<usize> {
    [b"\r\n\r\n".as_slice(), b"\n\n", b"\r\r"]
        .iter()
        .filter_map(|sep| {
            buf.windows(sep.len())
                .position(|w| w == *sep)
                .map(|at| at + sep.len())
        })
        .min()
}

/// A server's `elicitation/create` request, taken from an SSE event.
pub struct ElicitRequest {
    pub id: Value,
    pub params: Value,
    /// The event's `id:`, which the agent still has to see so its resume
    /// position stays right.
    pub event_id: Option<String>,
}

/// The elicitation request `block` carries, if it carries one.
pub fn elicitation_request(block: &[u8]) -> Option<ElicitRequest> {
    let text = std::str::from_utf8(block).ok()?;
    let mut data = Vec::new();
    let mut event_id = None;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest));
        } else if let Some(rest) = line.strip_prefix("id:") {
            event_id = Some(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }
    if data.is_empty() {
        return None;
    }
    let msg: Value = serde_json::from_str(&data.join("\n")).ok()?;
    if msg.get("method").and_then(Value::as_str) != Some("elicitation/create") {
        return None;
    }
    Some(ElicitRequest {
        id: msg.get("id")?.clone(),
        params: msg.get("params").cloned().unwrap_or_else(|| json!({})),
        event_id,
    })
}

/// The event that stands in for one the relay held back: its `id:` alone,
/// which moves the agent's last event id without dispatching anything.
pub fn id_only_event(event_id: &str) -> Vec<u8> {
    format!("id: {event_id}\n\n").into_bytes()
}

enum Kind {
    Bool,
    /// Option label → the value it stands for.
    Choice(Vec<(String, Value)>),
    Text {
        integer: bool,
        number: bool,
    },
}

struct Field {
    key: String,
    required: bool,
    kind: Kind,
}

/// How to read the card's answers back into the form: one field per
/// question after the first, in the questions' order.
pub struct FormPlan {
    fields: Vec<Field>,
}

fn cut(s: &str) -> String {
    s.chars().take(HEADER_MAX).collect()
}

fn option(label: impl Into<String>, description: impl Into<String>) -> Value {
    json!({ "label": label.into(), "description": description.into() })
}

/// The question card for a form request, and how to read its answers.
/// `Err` names why a request can't be shown: only form mode (no `mode`, or
/// `"form"`) can.
pub fn plan_questions(server: &str, params: &Value) -> Result<(Value, FormPlan), &'static str> {
    match params.get("mode").and_then(Value::as_str) {
        None | Some("form") => {}
        Some("url") => return Err("url mode"),
        Some(_) => return Err("unknown mode"),
    }
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("The server asks for your confirmation.");
    let mut questions = vec![json!({
        "header": cut(server),
        "question": message,
        "multiSelect": false,
        "options": [
            option(ACCEPT_LABEL, format!("Send your answers to {server}")),
            option(DECLINE_LABEL, format!("{server} gets no answer")),
        ],
    })];
    let schema = params.get("requestedSchema");
    let required: Vec<&str> = schema
        .and_then(|s| s.get("required"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut fields = Vec::new();
    if let Some(props) = schema
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
    {
        for (key, prop) in props {
            let (kind, options) = field_kind(prop);
            let title = prop.get("title").and_then(Value::as_str).unwrap_or(key);
            let question = match prop.get("description").and_then(Value::as_str) {
                Some(d) if !d.is_empty() => format!("{title} — {d}"),
                _ => title.to_string(),
            };
            questions.push(json!({
                "header": cut(key),
                "question": question,
                "multiSelect": false,
                "options": options,
            }));
            fields.push(Field {
                key: key.clone(),
                required: required.contains(&key.as_str()),
                kind,
            });
        }
    }
    Ok((Value::Array(questions), FormPlan { fields }))
}

/// A schema property's kind and the options its question offers.
fn field_kind(prop: &Value) -> (Kind, Vec<Value>) {
    if let Some(values) = prop.get("enum").and_then(Value::as_array) {
        let names = prop.get("enumNames").and_then(Value::as_array);
        let choices: Vec<(String, Value)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let label = names
                    .and_then(|n| n.get(i))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| scalar_text(v));
                (label, v.clone())
            })
            .collect();
        let options = choices.iter().map(|(l, _)| option(l.clone(), "")).collect();
        return (Kind::Choice(choices), options);
    }
    if let Some(one_of) = prop.get("oneOf").and_then(Value::as_array) {
        let choices: Vec<(String, Value)> = one_of
            .iter()
            .filter_map(|o| {
                let value = o.get("const")?.clone();
                let label = o
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| scalar_text(&value));
                Some((label, value))
            })
            .collect();
        let options = choices.iter().map(|(l, _)| option(l.clone(), "")).collect();
        return (Kind::Choice(choices), options);
    }
    match prop.get("type").and_then(Value::as_str) {
        Some("boolean") => (Kind::Bool, vec![option("Yes", ""), option("No", "")]),
        ty => {
            let integer = ty == Some("integer");
            let number = ty == Some("number");
            let first = match prop.get("default") {
                Some(d) if !d.is_null() => option(scalar_text(d), "Default"),
                _ => option(EMPTY_LABEL, "Type your answer instead, or leave it empty"),
            };
            (Kind::Text { integer, number }, vec![first])
        }
    }
}

/// A JSON scalar as the text a card shows: strings without quotes.
fn scalar_text(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}

/// The first label the user picked (or typed) for the `i`-th question.
fn selection(outcome: &Value, i: usize) -> Option<String> {
    outcome
        .get("answers")?
        .as_array()?
        .get(i)?
        .get("selected")?
        .as_array()?
        .iter()
        .find_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The elicitation result for the card's `outcome`: `cancel` when the card
/// went unanswered, `decline` when the user declined or left a required
/// field empty, else `accept` with the fields' values.
pub fn result_for(plan: &FormPlan, outcome: &Value) -> Value {
    if outcome.get("answered").and_then(Value::as_bool) != Some(true) {
        return json!({ "action": "cancel" });
    }
    if selection(outcome, 0).as_deref() != Some(ACCEPT_LABEL) {
        return json!({ "action": "decline" });
    }
    let mut content = Map::new();
    for (i, field) in plan.fields.iter().enumerate() {
        let picked = selection(outcome, i + 1);
        let value = picked.and_then(|p| match &field.kind {
            Kind::Bool => match p.as_str() {
                "Yes" => Some(Value::Bool(true)),
                "No" => Some(Value::Bool(false)),
                _ => None,
            },
            Kind::Choice(choices) => choices
                .iter()
                .find(|(label, _)| *label == p)
                .map(|(_, v)| v.clone()),
            Kind::Text { .. } if p == EMPTY_LABEL => None,
            Kind::Text { integer: true, .. } => p.parse::<i64>().ok().map(Value::from),
            Kind::Text { number: true, .. } => p
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number),
            Kind::Text { .. } => Some(Value::String(p)),
        });
        match value {
            Some(v) => {
                content.insert(field.key.clone(), v);
            }
            None if field.required => return json!({ "action": "decline" }),
            None => {}
        }
    }
    json!({ "action": "accept", "content": content })
}
