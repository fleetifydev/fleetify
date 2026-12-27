//! Cross-bridge permission plumbing: the callback a bridge asks the person
//! through, and what one prompt asks them to approve ([`subject`]): the card's
//! tool, summary and full input, and the always-allow key one "Always allow"
//! covers (a tool plus the command or path the card showed, never a tool or
//! protocol method alone).
//!
//! A turn's prompts live in the session runtime, not in a connection:
//! `services::session_runtime` builds each turn's [`PermissionHandler`] over
//! the turn's prompt book, so a prompt outlives the window that showed it and
//! is answered from whichever window answers it. The prompt's always-allow
//! key is its `auto_key` there, the only key an "Always allow" answer to it
//! can record. A running turn also registers its handler in
//! `AppState::permission_registry`, for the in-process permission MCP server,
//! and removes it when the turn ends.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use fleetify_session_runtime::PromptSpec;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::services::remote::attachments::AttachedServer;
use crate::services::remote::model::Policy;
use crate::services::remote::policy;

/// Bridge-facing async callback. Returns `true` when the user approves
/// the tool, `false` when they deny it OR when the turn ends before they
/// respond. The signature mirrors `bridges::codex_client::ApprovalHandler`
/// and Gemini's `on_permission_request` so each bridge can adapt with a thin
/// closure.
pub type PermissionHandler =
    Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// Which bridge a handler serves, so its prompts are read in that bridge's
/// shape. Never guessed from the input: a tool's input is whatever the model
/// wrote, and can carry any keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSource {
    /// Claude Code: a tool name and that tool's input.
    Claude,
    /// Codex: an approval method and its params.
    Codex,
    /// An ACP agent: its own title and the `session/request_permission`
    /// params.
    Acp,
}

/// Whether a name alone rules out "Always allow": the browser's `eval`
/// however it is spelled ([`label_names_browser_eval`]). A name that is only
/// an ACP kind or a Codex approval method doesn't: an always-allow key never
/// rests on a name alone, but on the precise subject the parser reads from
/// the call ([`subject`]).
pub fn never_always_allowed(tool_name: &str) -> bool {
    label_names_browser_eval(tool_name)
}

/// Whether the user may "Always allow" this call: only when the bridge's
/// parser built a precise key for it, its command and folder, its paths and
/// renames, its whole raw input or its tool input, and never for the
/// browser's `eval`, which runs any script in whatever page the browser is
/// on, so one approval can't stand for the next. The eval is recognised by
/// its name, an ACP call's title and raw input, or a Codex call's `server`
/// and `tool` ([`is_browser_eval_call`]), and wins over any key.
///
/// `tool_permission_request` carries the answer (`can_always_allow`), so the
/// card offers "Always allow" only when it is true.
pub fn can_always_allow(source: PromptSource, tool_name: &str, tool_input: &Value) -> bool {
    subject(source, tool_name, tool_input).always_key.is_some()
}

/// Whether the call is the browser's `eval`, by its name or the call itself.
fn is_browser_eval(tool_name: &str, input: &Value) -> bool {
    never_always_allowed(tool_name) || is_browser_eval_call(tool_name, input)
}

/// The words of a label, lowercase: every run of other characters is a
/// separator, so `mcp__fleet_browser__eval`, `fleet_browser: eval` and
/// `eval (fleet_browser MCP Server)` all give `fleet`, `browser` and `eval`.
fn label_words(label: &str) -> Vec<String> {
    label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Whether the words hold `fleet` followed by `browser`: the server's name,
/// `fleet_browser` or `fleet-browser`.
fn names_fleet_browser(words: &[String]) -> bool {
    words
        .windows(2)
        .any(|w| w[0] == "fleet" && w[1] == "browser")
}

/// Whether a label names the browser server's `eval` tool.
fn label_names_browser_eval(label: &str) -> bool {
    let words = label_words(label);
    names_fleet_browser(&words) && words.iter().any(|w| w == "eval")
}

/// Whether the call is the browser's `eval`, however its bridge reports it:
/// - a name, or an ACP call's title or name, naming it
///   ([`label_names_browser_eval`]);
/// - a raw input (or its `arguments`) with a `script` string, as the
///   browser's `eval` takes, beside a label that mentions `eval` or
///   `fleet_browser` (another server's tool shaped like it is asked about
///   each time too);
/// - a `server` that is the browser's and a `tool` that is `eval`, at the
///   top of the params, in Codex's `item`, or in an ACP call's raw input.
fn is_browser_eval_call(tool_name: &str, input: &Value) -> bool {
    let tool_call = input.get("toolCall");
    let label = |k: &str| {
        tool_call
            .and_then(|tc| tc.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let labels = [tool_name, label("title"), label("name")];
    if labels.iter().any(|l| label_names_browser_eval(l)) {
        return true;
    }
    let raw_input = tool_call.and_then(|tc| tc.get("rawInput"));
    let scripted = raw_input.unwrap_or(input);
    let has_script = [Some(scripted), scripted.get("arguments")]
        .into_iter()
        .flatten()
        .any(|v| v.get("script").is_some_and(Value::is_string));
    let mentions = |l: &str| {
        let words = label_words(l);
        words.iter().any(|w| w == "eval") || names_fleet_browser(&words)
    };
    if has_script && labels.iter().any(|l| mentions(l)) {
        return true;
    }
    [Some(input), input.get("item"), raw_input]
        .into_iter()
        .flatten()
        .any(|v| {
            let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
            names_fleet_browser(&label_words(field("server")))
                && label_words(field("tool")) == ["eval"]
        })
}

/// What one permission prompt asks the user to approve, read from the tool
/// name and input a bridge passes to its [`PermissionHandler`].
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    /// The tool, as the card names it.
    pub tool: String,
    /// The card's verb ("run a command") for a tool the renderer has no
    /// name for; `None` lets the renderer pick its own.
    pub description: Option<&'static str>,
    /// What the user approves: the command, path or raw input, in full.
    pub summary: String,
    /// The input the tool runs with, whole, for the card's full view:
    /// Claude's tool input, Codex's approval params, an ACP tool call's
    /// `rawInput` (null when the agent sent none).
    pub input: Value,
    /// What one "Always allow" covers: the tool plus the command or path
    /// the card shows. `None` when the prompt has nothing that narrow to
    /// scope it to, and the card then offers no "Always allow".
    pub always_key: Option<String>,
}

/// An always-allow key from its parts, as a JSON array: no command, path
/// or agent-chosen title can run one part into the next.
fn key(parts: &[&str]) -> String {
    serde_json::to_string(parts).unwrap_or_default()
}

/// Read the prompt for `tool_name` with `input`, in the shape of the bridge
/// that sent it: Codex passes its approval method and params, ACP agents
/// their own title and the `session/request_permission` params, and Claude
/// its tool name and tool input.
pub fn subject(source: PromptSource, tool_name: &str, input: &Value) -> Subject {
    let mut subject = match source {
        PromptSource::Claude => claude_subject(tool_name, input),
        PromptSource::Codex => {
            codex_subject(tool_name, input).unwrap_or_else(|| unknown_subject(tool_name, input))
        }
        PromptSource::Acp => match input.get("toolCall").filter(|c| c.is_object()) {
            Some(call) => acp_subject(tool_name, call),
            None => unknown_subject(tool_name, input),
        },
    };
    // The key says what one "Always allow" covers, and a call without a
    // precise key has none. The browser's eval never gets one, however the
    // agent reports it, and neither does a call with no name at all.
    if tool_name.trim().is_empty() || is_browser_eval(tool_name, input) {
        subject.always_key = None;
    }
    subject
}

/// A request in a shape its bridge doesn't document: shown whole, and never
/// always-allowed.
fn unknown_subject(tool: &str, input: &Value) -> Subject {
    Subject {
        tool: tool.to_string(),
        description: None,
        summary: pretty(input),
        input: input.clone(),
        always_key: None,
    }
}

fn claude_subject(tool: &str, input: &Value) -> Subject {
    let get = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    let nonempty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let target = match tool.to_ascii_lowercase().as_str() {
        // Each question is its own answer.
        "askuserquestion" => None,
        "bash" | "powershell" => nonempty(get("command").trim()),
        name @ ("write" | "edit" | "multiedit" | "read" | "notebookread" | "notebookedit") => {
            nonempty(get(claude_path_field(name)))
        }
        "glob" | "grep" => nonempty(get("pattern")).map(|p| key(&[&p, get("path")])),
        "webfetch" => nonempty(get("url")),
        "websearch" => nonempty(get("query")),
        // Anything else: exactly this input.
        _ => Some(compact(input)),
    };
    Subject {
        tool: tool.to_string(),
        description: None,
        summary: format_command(tool, input),
        input: input.clone(),
        always_key: target.map(|t| key(&[tool, &t])),
    }
}

/// The one path field a Claude file tool reads (`name` lowercased):
/// `notebook_path` for the notebook tools, `file_path` for the rest.
fn claude_path_field(name: &str) -> &'static str {
    match name {
        "notebookread" | "notebookedit" => "notebook_path",
        _ => "file_path",
    }
}

/// Codex's bookkeeping ids, left off the card.
const CODEX_IDS: &[&str] = &[
    "threadId",
    "turnId",
    "itemId",
    "startedAtMs",
    "approvalId",
    "callId",
    "conversationId",
];

fn codex_subject(method: &str, params: &Value) -> Option<Subject> {
    let (tool, description) = match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            ("Command", "run a command")
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => ("File change", "change files"),
        "item/permissions/requestApproval" => ("Permissions", "use more permissions"),
        _ => return None,
    };
    let (summary, target) = match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let command = match params.get("command") {
                Some(Value::String(c)) => Some(c.trim().to_string()),
                argv @ Some(Value::Array(_)) => Some(shell_join(&strings(argv))),
                _ => None,
            }
            .filter(|c| !c.is_empty());
            match command {
                Some(c) => codex_command(&c, params),
                None => (codex_details(params), None),
            }
        }
        "applyPatchApproval" => {
            // Each path, what the patch does to it (add, update or delete),
            // and where it moves it to.
            let mut changes: Vec<(&str, &str, &str)> = params
                .get("fileChanges")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(path, change)| {
                            let field = |k: &str| change.get(k).and_then(Value::as_str);
                            (
                                path.as_str(),
                                field("type").unwrap_or(""),
                                field("move_path").unwrap_or(""),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            changes.sort_unstable();
            let listed = changes
                .iter()
                .map(|(path, kind, moved)| {
                    let kind = if kind.is_empty() {
                        String::new()
                    } else {
                        format!(" ({kind})")
                    };
                    match *moved {
                        "" => format!("{path}{kind}"),
                        moved => format!("{path} → {moved}{kind}"),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let root = params
                .get("grantRoot")
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty());
            match root {
                // A grant over a whole root is never always-allowed.
                Some(root) => (format!("{listed}\nand writes anywhere under {root}"), None),
                None if changes.is_empty() => (codex_details(params), None),
                None => (
                    listed,
                    Some(serde_json::to_string(&changes).unwrap_or_default()),
                ),
            }
        }
        "item/permissions/requestApproval" => match params.get("permissions") {
            Some(p) if !p.is_null() => {
                let cwd = params.get("cwd").and_then(Value::as_str).unwrap_or("");
                let summary = if cwd.is_empty() {
                    pretty(p)
                } else {
                    format!("{}\nin {cwd}", pretty(p))
                };
                (summary, Some(key(&[&compact(p), cwd])))
            }
            _ => (codex_details(params), None),
        },
        // The V2 file-change approval names no paths.
        _ => (codex_details(params), None),
    };
    Some(Subject {
        tool: tool.to_string(),
        description: Some(description),
        summary,
        input: params.clone(),
        always_key: target.map(|t| key(&[tool, &t])),
    })
}

/// Codex approval params that only describe a request for the card, plus
/// every `proposed*` amendment, which a plain accept doesn't apply.
const CODEX_DISPLAY_ONLY: &[&str] = &["reason", "commandActions", "availableDecisions"];

/// A Codex command approval. The card shows the command, the folder it runs
/// in, and any network access or extra permissions it asks for. The key is
/// every param but the ids and the display-only fields, so a field that
/// widens what runs (such as the experimental `additionalPermissions`, which
/// a plain accept grants) or one Fleetify doesn't know asks again.
fn codex_command(command: &str, params: &Value) -> (String, Option<String>) {
    let mut keyed = params.clone();
    if let Value::Object(m) = &mut keyed {
        m.retain(|k, v| {
            !is_empty_value(v)
                && !CODEX_IDS.contains(&k.as_str())
                && !CODEX_DISPLAY_ONLY.contains(&k.as_str())
                && !k.starts_with("proposed")
        });
    }
    // The card lists every keyed field, so what one "Always allow" covers
    // is what the card showed.
    let mut summary = command.to_string();
    if let Value::Object(m) = &keyed {
        if let Some(cwd) = m.get("cwd").and_then(Value::as_str) {
            summary.push_str(&format!("\nin {cwd}"));
        }
        for (k, v) in m {
            let label = match k.as_str() {
                "command" | "cwd" => continue,
                "networkApprovalContext" => "network",
                "additionalPermissions" => "additional permissions",
                other => other,
            };
            summary.push_str(&format!("\n{label}: {}", compact(v)));
        }
    }
    (summary, Some(compact(&keyed)))
}

/// The server a permission card is about, as the renderer labels it.
#[derive(Clone, Debug, Serialize)]
pub struct ServerLabel {
    pub connection_id: String,
    pub name: String,
    pub policy: Policy,
}

impl From<&AttachedServer> for ServerLabel {
    fn from(s: &AttachedServer) -> Self {
        Self {
            connection_id: s.connection.id.clone(),
            name: s.connection.name.clone(),
            policy: s.connection.policy,
        }
    }
}

/// Most bytes of one string of a server call's input a card shows.
const SHOWN_STRING_CAP: usize = 64 * 1024;

/// The prompt for a server tool's call that must ask: `tool_name` is the
/// tool as the agent knows it (`mcp__server_<slug>__<tool>`), on the server
/// `label` names.
///
/// The card shows the input with every string longer than 64 KiB cut, so a
/// large `write_file` stays out of the session's log. "Always allow" is
/// neither offered nor recorded, and the subject carries a fresh nonce, so
/// no earlier answer, a decision remembered from before a crash included,
/// ever answers it: under `ask`, every call asks.
pub fn server_prompt(label: &ServerLabel, tool_name: &str, input: &Value) -> PromptSpec {
    let shown = shown_input(input);
    let mut fields = Map::new();
    fields.insert("tool_name".into(), Value::String(tool_name.to_owned()));
    fields.insert("tool_description".into(), Value::Null);
    fields.insert(
        "command".into(),
        Value::String(format_command(tool_name, &shown)),
    );
    fields.insert("input".into(), shown);
    fields.insert(
        "server".into(),
        serde_json::to_value(label).unwrap_or(Value::Null),
    );
    fields.insert("can_always_allow".into(), Value::Bool(false));
    PromptSpec {
        wire_type: "tool_permission_request".into(),
        id: None,
        tool_name: tool_name.to_owned(),
        fields,
        subject: serde_json::json!({
            "connection_id": label.connection_id,
            "input": input,
            "nonce": uuid::Uuid::new_v4().to_string(),
        }),
        auto_key: None,
    }
}

/// `input` with every string longer than [`SHOWN_STRING_CAP`] cut, at a char
/// boundary, to its first [`SHOWN_STRING_CAP`] bytes and a note of the rest.
fn shown_input(input: &Value) -> Value {
    match input {
        Value::String(s) if s.len() > SHOWN_STRING_CAP => {
            let mut end = SHOWN_STRING_CAP;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            Value::String(format!(
                "{}\n… ({} more bytes not shown)",
                &s[..end],
                s.len() - end
            ))
        }
        Value::Array(items) => Value::Array(items.iter().map(shown_input).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), shown_input(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Wrap a CLI bridge's permission `handler` with the one-asker rule (R48)
/// for the session's attached `servers`: a request about one of their tools
/// is approved unasked (the server endpoint asks instead), turned down (the
/// tool may not run), or put to the user as any other, per
/// [`policy::bridge_ask`]. Every other request goes to `handler`.
pub fn apply_server_rule(
    handler: PermissionHandler,
    servers: Arc<Vec<AttachedServer>>,
    plan: bool,
) -> PermissionHandler {
    if servers.is_empty() {
        return handler;
    }
    Arc::new(move |tool_name: String, tool_input: Value| {
        let rule = policy::server_of_request(&servers, &tool_name, &tool_input)
            .map(|(server, class)| policy::bridge_ask(server.connection.policy, plan, class));
        match rule {
            Some(policy::BridgeAsk::AutoApprove) => {
                tracing::debug!(
                    target: "perm",
                    tool = %tool_name,
                    "server tool: the endpoint asks"
                );
                Box::pin(async { true })
            }
            Some(policy::BridgeAsk::Deny) => {
                tracing::debug!(target: "perm", tool = %tool_name, "server tool: read-only");
                Box::pin(async { false })
            }
            Some(policy::BridgeAsk::PassThrough) | None => handler(tool_name, tool_input),
        }
    })
}

/// A Codex approval's params without its bookkeeping ids, for the card.
fn codex_details(params: &Value) -> String {
    let mut shown = params.clone();
    if let Value::Object(m) = &mut shown {
        for id in CODEX_IDS {
            m.remove(*id);
        }
        m.retain(|_, v| !v.is_null());
        if m.is_empty() {
            return "(no details)".into();
        }
    }
    pretty(&shown)
}

/// `rawInput` fields that describe a call without changing what it does.
const COSMETIC_FIELDS: &[&str] = &["description", "timeout", "timeout_ms", "timeoutMs"];

/// An ACP `toolCall`. The always-allow key is its tool name, kind and title
/// plus its whole `rawInput`, less the [`COSMETIC_FIELDS`] when the call is
/// a command (kind `execute`, or a `command` or `cmd` field). The card shows
/// the command or path when that is all the `rawInput` says, else the whole
/// `rawInput`. A call on paths (read, edit, delete, move, search) with no
/// `rawInput` is keyed on its locations; any other call with nothing but a
/// kind, a title or locations has nothing to scope it to, so it can't be
/// always-allowed.
fn acp_subject(tool: &str, call: &Value) -> Subject {
    let title = call.get("title").and_then(Value::as_str).unwrap_or("");
    let kind = call.get("kind").and_then(Value::as_str).unwrap_or("");
    let raw = call.get("rawInput").filter(|r| !r.is_null());
    // A description only describes a command. For an MCP tool it is often
    // the content itself, so it stays in the key there.
    let is_command = kind == "execute"
        || raw.is_some_and(|r| r.get("command").is_some() || r.get("cmd").is_some());
    let significant = raw.map(|r| match r {
        Value::Object(m) if is_command => Value::Object(
            m.iter()
                .filter(|(k, _)| !COSMETIC_FIELDS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    });
    let locations: Vec<&str> = call
        .get("locations")
        .and_then(Value::as_array)
        .map(|ls| {
            ls.iter()
                .filter_map(|l| l.get("path").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let (summary, target) = match (raw, significant.filter(|v| !is_empty_value(v))) {
        (Some(raw), Some(sig)) => {
            let target = raw_target(&sig);
            let only_target = sig.as_object().is_some_and(|m| m.len() == 1);
            let summary = match target {
                Some(t) if only_target => t,
                _ => raw_diff(raw).unwrap_or_else(|| pretty(raw)),
            };
            (summary, Some(compact(&sig)))
        }
        // Nothing but descriptions.
        (Some(raw), None) => (pretty(raw), None),
        // Locations alone scope only a call on those paths.
        (None, _) if !locations.is_empty() => {
            let on_paths = matches!(kind, "read" | "edit" | "delete" | "move" | "search");
            (locations.join("\n"), on_paths.then(|| key(&locations)))
        }
        (None, _) => {
            let name = if title.is_empty() { tool } else { title };
            (name.to_string(), None)
        }
    };
    Subject {
        tool: tool.to_string(),
        // The agent's own title can be anything, such as a bare path.
        description: (tool == title).then(|| acp_verb(kind)).flatten(),
        summary,
        input: call.get("rawInput").cloned().unwrap_or(Value::Null),
        always_key: target.map(|t| key(&[tool, kind, title, &t])),
    }
}

/// The card's verb for an ACP call of `kind`; none when the kind says
/// nothing.
fn acp_verb(kind: &str) -> Option<&'static str> {
    match kind {
        "read" => Some("read files"),
        "edit" => Some("change files"),
        "delete" => Some("delete files"),
        "move" => Some("move files"),
        "search" => Some("search files"),
        "execute" => Some("run a command"),
        "fetch" => Some("fetch a URL"),
        _ => None,
    }
}

/// An edit's path and diff, when they are all `raw` says (OpenCode's), as
/// text rather than as JSON that escapes every line break.
fn raw_diff(raw: &Value) -> Option<String> {
    let fields = raw.as_object().filter(|m| m.len() == 2)?;
    let diff = fields.get("diff")?.as_str().filter(|d| !d.is_empty())?;
    let path = ["filepath", "filePath", "file_path", "path"]
        .iter()
        .find_map(|k| fields.get(*k)?.as_str())?;
    Some(format!("{path}\n\n{}", diff.trim_end()))
}

/// The command or path an ACP agent's `rawInput` names, if any.
fn raw_target(raw: &Value) -> Option<String> {
    for k in ["command", "cmd"] {
        match raw.get(k) {
            Some(Value::String(c)) if !c.trim().is_empty() => return Some(c.trim().to_string()),
            Some(argv @ Value::Array(_)) => {
                let argv = strings(Some(argv));
                if !argv.is_empty() {
                    return Some(shell_join(&argv));
                }
            }
            _ => {}
        }
    }
    [
        "file_path",
        "filePath",
        "path",
        "notebook_path",
        "abs_path",
        "url",
        "query",
        "pattern",
    ]
    .iter()
    .find_map(|k| {
        raw.get(*k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// An argv as a shell would read it back: bare words where they are safe,
/// single quotes elsewhere. Distinct argvs always read differently.
fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            let bare = !a.is_empty()
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
            if bare {
                a.clone()
            } else {
                format!("'{}'", a.replace('\'', r#"'"'"'"#))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `v` as JSON with no whitespace and its keys sorted, so that the same input
/// has the same always-allow key in every build: a dependency can turn on
/// serde_json's `preserve_order` for the whole binary, as GPUI does.
fn compact(v: &Value) -> String {
    let mut v = v.clone();
    v.sort_all_objects();
    serde_json::to_string(&v).unwrap_or_default()
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Human-readable description of what a Claude-style tool will do, in
/// full: the card shows it in a box the user can expand. Surfaces in the
/// renderer's permission dialog above the chat input so the user knows
/// what they're approving without digging into the raw JSON payload.
///
/// Port of `_format_permission_command` from
/// `backend/app/routers/chat.py`. Same tool-name → field mapping; unknown
/// tools show their whole input as JSON.
pub fn format_command(tool_name: &str, tool_input: &Value) -> String {
    let name = tool_name.to_ascii_lowercase();
    let get = |k: &str| {
        tool_input
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    match name.as_str() {
        "bash" | "powershell" => {
            let cmd = get("command");
            let trimmed = cmd.trim();
            if trimmed.is_empty() {
                "(no command)".into()
            } else {
                trimmed.to_string()
            }
        }
        "write" => {
            let path = get(claude_path_field("write"));
            let content = get("content");
            let lines = if content.is_empty() {
                0
            } else {
                content.matches('\n').count() + 1
            };
            let unit = if lines == 1 { "line" } else { "lines" };
            format!("{path}  ·  +{lines} {unit}")
        }
        "edit" | "multiedit" | "read" | "notebookread" | "notebookedit" => {
            get(claude_path_field(&name))
        }
        "glob" | "grep" => {
            let (pattern, path) = (get("pattern"), get("path"));
            if path.is_empty() {
                pattern
            } else {
                format!("{pattern}  ·  in {path}")
            }
        }
        "webfetch" | "websearch" => first_nonempty(&[get("url"), get("query")]),
        "askuserquestion" => first_nonempty(&[get("question"), get("prompt"), get("text")])
            .trim()
            .to_string(),
        "exitplanmode" => {
            first_nonempty(&[get("plan"), get("message"), get("summary"), get("content")])
                .trim()
                .to_string()
        }
        "enterplanmode" => String::new(),
        // Anything else: the whole input.
        _ => pretty(tool_input),
    }
}

fn first_nonempty(candidates: &[String]) -> String {
    for c in candidates {
        if !c.is_empty() {
            return c.clone();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests;
