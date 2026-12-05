//! Codex's approval requests, answered through the prompt seam.
//!
//! The app-server asks before a command, a file change or wider permissions
//! with one of five methods. Each goes to the host's
//! [`Prompter`](crate::prompt::Prompter) as a [`PromptRequest`] whose tool
//! name is the method and whose input is its params, and the answer goes
//! back in that method's own values ([`approval_response`]). The driver
//! never answers with a session-wide decision or an amendment the agent
//! proposed: those, and requests for wider permissions, are reported as
//! [`ModeChange`]s for the host to decide on.

use std::sync::Arc;

use serde_json::{json, Value};

use super::client::CodexClient;
use crate::prompt::{ModeChange, PromptAnswer, PromptProtocol, PromptRequest, Prompter};

/// The reply to one of the app-server's approval requests. Each method has
/// its own vocabulary (codex app-server protocol schema): the V2 command and
/// file-change approvals take `accept`/`decline` and reject anything else
/// ("unknown variant `approved`"), so the approved command never ran; the
/// permissions approval grants a profile; only the legacy
/// `execCommandApproval`/`applyPatchApproval` take `approved`/`denied`.
pub fn approval_response(method: &str, params: &Value, approved: bool) -> Value {
    match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({ "decision": if approved { "accept" } else { "decline" } })
        }
        // Grant exactly what was asked for, for this turn; deny = grant nothing.
        "item/permissions/requestApproval" => {
            if approved {
                let requested = params.get("permissions").cloned().unwrap_or(json!({}));
                json!({ "permissions": requested, "scope": "turn" })
            } else {
                json!({ "permissions": {} })
            }
        }
        _ => json!({ "decision": if approved { "approved" } else { "denied" } }),
    }
}

/// The agent's own id for an approval, when it gives one. `approvalId`
/// comes first: several approvals for one command's subcommands share its
/// `itemId`, and only their `approvalId`s tell them apart.
fn agent_request_id(params: &Value) -> Option<String> {
    ["approvalId", "itemId", "callId"]
        .iter()
        .find_map(|k| params.get(*k).and_then(Value::as_str))
        .map(str::to_string)
}

/// The extra sandbox access one command asks for (`additionalPermissions`).
/// A profile whose every field is null asks for nothing more.
fn extra_permissions(params: &Value) -> Option<&Value> {
    params.get("additionalPermissions").filter(|p| match p {
        Value::Null => false,
        Value::Object(fields) => fields.values().any(|v| !v.is_null()),
        _ => true,
    })
}

/// What the person is shown for an approval: the command, its folder and
/// any extra permissions it asks for, the permissions asked for, or the
/// params when nothing narrower says.
fn summary_of(method: &str, params: &Value) -> String {
    let pretty = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default();
    match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let command = match params.get("command") {
                Some(Value::String(c)) => c.trim().to_string(),
                Some(Value::Array(argv)) => argv
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => String::new(),
            };
            if command.is_empty() {
                return pretty(params);
            }
            let mut summary = match params.get("cwd").and_then(Value::as_str) {
                Some(cwd) if !cwd.is_empty() => format!("{command}\nin {cwd}"),
                _ => command,
            };
            if let Some(extra) = extra_permissions(params) {
                // Only the fields that ask for something.
                let asked = match extra {
                    Value::Object(fields) => Value::Object(
                        fields
                            .iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    ),
                    other => other.clone(),
                };
                summary.push_str("\nwith extra permissions: ");
                summary.push_str(&serde_json::to_string(&asked).unwrap_or_default());
            }
            summary
        }
        "item/permissions/requestApproval" => match params.get("permissions") {
            Some(p) if !p.is_null() => pretty(p),
            _ => pretty(params),
        },
        _ => pretty(params),
    }
}

/// The prompt an approval request puts to the host: the method as the tool
/// name, its params as the input.
pub fn prompt_request(method: &str, params: &Value) -> PromptRequest {
    PromptRequest {
        protocol: PromptProtocol::Codex,
        agent_request_id: agent_request_id(params),
        tool_name: method.to_string(),
        input: params.clone(),
        summary: summary_of(method, params),
    }
}

/// Every attempt an approval request makes to widen what the agent may do
/// beyond the request itself: asking for more permissions, extra sandbox
/// access for one command (`additionalPermissions`), a write grant over a
/// whole folder, and any amendment it proposes (`proposed*`, such as a rule
/// that would let like commands run without asking). The request is still
/// put to the host; an answer applies none of these on its own.
pub fn mode_changes(method: &str, params: &Value) -> Vec<ModeChange> {
    let change = |requested: Option<String>, via: &str, detail: Value| ModeChange {
        protocol: PromptProtocol::Codex,
        requested,
        via: via.to_string(),
        detail,
    };
    let mut out = Vec::new();
    if method == "item/permissions/requestApproval" {
        out.push(change(
            None,
            method,
            params.get("permissions").cloned().unwrap_or(Value::Null),
        ));
    }
    if let Some(extra) = extra_permissions(params) {
        out.push(change(None, "additionalPermissions", extra.clone()));
    }
    if let Some(root) = params
        .get("grantRoot")
        .and_then(Value::as_str)
        .filter(|r| !r.is_empty())
    {
        out.push(change(Some(root.to_string()), "grantRoot", json!(root)));
    }
    if let Value::Object(fields) = params {
        for (key, value) in fields {
            if key.starts_with("proposed") && !value.is_null() {
                out.push(change(None, key, value.clone()));
            }
        }
    }
    out
}

/// The reply to `method` for the host's `answer`. Codex can't run a changed
/// request, so an allow that changes the input declines instead of running
/// what the person didn't see; a deny's message has nowhere to go.
pub fn reply(method: &str, params: &Value, answer: &PromptAnswer) -> Value {
    let approved = match answer {
        PromptAnswer::Allow {
            updated_input: None,
        } => true,
        PromptAnswer::Allow {
            updated_input: Some(updated),
        } if updated == params => true,
        PromptAnswer::Allow { .. } => {
            tracing::warn!(
                target: "codex.approval",
                "an allow changed the request, which Codex can't run: declined {method}"
            );
            false
        }
        PromptAnswer::Deny { .. } => false,
    };
    approval_response(method, params, approved)
}

/// Answers every approval request `client` receives through `prompter`:
/// the agent's attempts to widen its permissions are reported, the request
/// is asked, and the answer goes back in the method's own values. A request
/// nobody answers, or one carrying a change the host failed to hear, is
/// declined.
pub async fn answer_approvals(client: &CodexClient, prompter: Prompter) {
    client
        .on_approval_request(Arc::new(move |method: String, params: Value| {
            let prompter = prompter.clone();
            Box::pin(async move {
                let mut heard = true;
                for change in mode_changes(&method, &params) {
                    heard &= prompter.report(change);
                }
                let answer = if heard {
                    prompter.ask(prompt_request(&method, &params)).await
                } else {
                    PromptAnswer::Deny { message: None }
                };
                Ok(reply(&method, &params, &answer))
            })
        }))
        .await;
}
