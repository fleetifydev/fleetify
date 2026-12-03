//! Cross-bridge permission plumbing.
//!
//! Faithful port of the `permission_handler` flow from the reference
//! Python build (`backend/app/routers/chat.py::_run_send_flow`). Each
//! WS handler creates a per-session [`PermissionSession`] that owns:
//!
//!   • a request → `oneshot::Sender<bool>` map keyed by request_id;
//!   • a session-scoped `always_allow` set for tools the user has
//!     pre-approved via the "Always allow" checkbox in the dialog.
//!
//! The closure handed to bridges (`make_handler`) returns a
//! [`PermissionHandler`] that:
//!   1. fast-paths approval when the tool name is in `always_allow`,
//!   2. otherwise generates a UUID, parks a oneshot sender in the map,
//!      ships a `tool_permission_request` payload via the WS sink, and
//!   3. awaits the receiver. The WS `permission_response` arm in
//!      `routers::chat` resolves the sender with the user's decision.
//!
//! On disconnect / error the WS handler MUST call
//! [`PermissionSession::fail_all_pending`] so bridge tasks waiting on
//! the receivers unblock instead of leaking forever. The Python build
//! does this in its `finally:` block — same pattern here.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;

use crate::services::remote::attachments::AttachedServer;
use crate::services::remote::model::Policy;
use crate::services::remote::policy;

/// Bridge-facing async callback. Returns `true` when the user approves
/// the tool, `false` when they deny it OR when the session shuts down
/// before they respond. The signature mirrors
/// `bridges::codex_client::ApprovalHandler` and Gemini's
/// `on_permission_request` so each bridge can adapt with a thin
/// closure.
pub type PermissionHandler =
    Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// Ships one outbound frame to the renderer (the WS sink, wrapped).
pub type SendPayload = Arc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// A prompt parked awaiting the user. `once` marks a prompt from
/// [`PermissionSession::request_once`], whose answer never feeds
/// always-allow.
struct Pending {
    tx: oneshot::Sender<bool>,
    once: bool,
}

type PendingMap = HashMap<String, Pending>;

/// Per-WS-session state for the in-flight permission flow.
#[derive(Default)]
pub struct PermissionSession {
    /// `req_id → sender` for every prompt currently parked awaiting
    /// the user's response. Sealed when the user replies or the
    /// session ends.
    pending: Mutex<PendingMap>,
    /// Tool names the user pre-approved via "Always allow". A
    /// HashSet so subsequent prompts for the same tool skip the
    /// round-trip entirely.
    always_allow: Mutex<HashSet<String>>,
}

impl PermissionSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build the handler closure that bridges plug into their approval
    /// hook. Captures the session + a sink-sender that ships the
    /// outbound `tool_permission_request` payload. We don't hand a
    /// `tauri::WebSocket` directly because the chat router's sink type
    /// is wrapped in arcs / mutexes; a generic `Fn(Value) → Future`
    /// keeps this module unaware of those wrappers.
    pub fn make_handler<F>(self: &Arc<Self>, send_payload: F) -> PermissionHandler
    where
        F: Fn(Value) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static,
    {
        let me = Arc::clone(self);
        let sender = Arc::new(send_payload);
        Arc::new(move |tool_name: String, tool_input: Value| {
            let me = Arc::clone(&me);
            let sender = Arc::clone(&sender);
            Box::pin(async move { me.request(tool_name, tool_input, sender).await })
        })
    }

    /// Internal: actually run a single permission round-trip.
    async fn request<F>(&self, tool_name: String, tool_input: Value, send_payload: Arc<F>) -> bool
    where
        F: Fn(Value) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static,
    {
        // Whether this call may be always-allowed, decided from the call
        // itself (can_always_allow). The card offers "Always allow" only when
        // it may, and the set is consulted only then.
        let always_ok = can_always_allow(&tool_name, &tool_input);
        // Fast-path: always-allow set hit.
        if always_ok && self.always_allow.lock().await.contains(&tool_name) {
            tracing::debug!(target: "perm", tool = %tool_name, "auto-allow (always_allow)");
            return true;
        }
        let payload = json!({
            "type": "tool_permission_request",
            "tool_name": tool_name,
            "tool_description": Value::Null,
            "command": format_command(&tool_name, &tool_input),
            "can_always_allow": always_ok,
        });
        self.round_trip(payload, &tool_name, false, |p| send_payload(p))
            .await
    }

    /// One round-trip that never consults or adds to always-allow: the
    /// answer to `payload` (a `tool_permission_request` without its `id`,
    /// which this adds) decides this call alone. For server tools under the
    /// `ask` policy, which ask on every call.
    pub async fn request_once(&self, payload: Value, send: &SendPayload) -> bool {
        let tool_name = payload
            .get("tool_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.round_trip(payload, &tool_name, true, |p| send(p))
            .await
    }

    /// Park a receiver under a new request id, send `payload` stamped with
    /// it, and await the user's answer (`false` when the session ends first).
    async fn round_trip<S, Fut>(
        &self,
        mut payload: Value,
        tool_name: &str,
        once: bool,
        send: S,
    ) -> bool
    where
        S: FnOnce(Value) -> Fut,
        Fut: Future<Output = ()>,
    {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel::<bool>();
        self.pending
            .lock()
            .await
            .insert(req_id.clone(), Pending { tx, once });
        if let Value::Object(ref mut m) = payload {
            m.insert("id".into(), Value::String(req_id.clone()));
        }
        send(payload).await;

        tracing::info!(target: "perm", tool = %tool_name, req_id = %req_id, "request.sent");
        let decision = rx.await.unwrap_or_else(|_| {
            tracing::warn!(
                target: "perm",
                req_id = %req_id,
                "sender dropped (session disconnect?) — denying"
            );
            false
        });
        self.pending.lock().await.remove(&req_id);
        tracing::info!(target: "perm", tool = %tool_name, req_id = %req_id, approved = decision, "request.resolved");
        decision
    }

    /// Resolve the matching pending request with the user's decision.
    /// Returns `true` when a sender was actually waiting (so chat.rs
    /// can log "stale response" otherwise).
    pub async fn resolve(&self, req_id: &str, approved: bool) -> bool {
        let Some(p) = self.pending.lock().await.remove(req_id) else {
            return false;
        };
        let _ = p.tx.send(approved);
        true
    }

    /// Whether the pending request `req_id` came from
    /// [`Self::request_once`], so an "Always allow" sent with its answer
    /// must not be recorded.
    pub async fn is_once(&self, req_id: &str) -> bool {
        self.pending
            .lock()
            .await
            .get(req_id)
            .is_some_and(|p| p.once)
    }

    /// Record an always-allow entry. Empty `tool_name` is a no-op
    /// (defensive — the renderer sends `""` when it didn't get the
    /// name from the bridge in time), and so is a name that rules it out
    /// ([`never_always_allowed`]). The request itself is checked again
    /// each time ([`can_always_allow`]), so a recorded name never lets
    /// the browser's `eval` or an untitled call through.
    pub async fn allow_always(&self, tool_name: &str) {
        if tool_name.is_empty() || never_always_allowed(tool_name) {
            return;
        }
        self.always_allow.lock().await.insert(tool_name.to_string());
    }

    /// Resolve every currently-pending request with `false`. Used in
    /// the WS handler's `finally`/drop path so bridge callbacks awaiting
    /// these futures don't leak when the user closes the chat
    /// mid-prompt.
    pub async fn fail_all_pending(&self) {
        let mut map = self.pending.lock().await;
        for (_, p) in map.drain() {
            let _ = p.tx.send(false);
        }
    }
}

/// Whether a name alone rules out "Always allow": the browser's `eval`
/// however it is spelled ([`label_names_browser_eval`]), an ACP tool kind
/// (the bridges' stand-in for a missing title), or one of Codex's generic
/// approval methods. Such a name is never recorded as always-allowed.
pub fn never_always_allowed(tool_name: &str) -> bool {
    label_names_browser_eval(tool_name) || is_acp_kind(tool_name) || is_codex_method(tool_name)
}

/// Whether the user may "Always allow" this call. Decided from the call
/// itself, since only Claude names its tools precisely: the ACP bridges pass
/// the free-form `toolCall.title`, or its kind when there is none, and Codex
/// passes the JSON-RPC method. So it is false:
///
/// - for the browser's `eval`, which runs any script in whatever page the
///   browser is on, so one approval can't stand for the next. It is
///   recognised by its name, an ACP call's title and raw input, or a Codex
///   call's `server` and `tool` ([`is_browser_eval_call`]);
/// - for a name that says nothing about the tool: an empty one, an ACP call
///   without a title, an ACP kind, or a Codex approval method.
///
/// `tool_permission_request` carries the answer (`can_always_allow`), so the
/// card offers "Always allow" only when it is true.
pub fn can_always_allow(tool_name: &str, tool_input: &Value) -> bool {
    !(tool_name.trim().is_empty()
        || never_always_allowed(tool_name)
        || is_browser_eval_call(tool_name, tool_input)
        || is_acp_call_without_title(tool_input))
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
/// - a name or ACP title naming it ([`label_names_browser_eval`]);
/// - a name or ACP title with the word `eval` and a raw input that carries
///   a `script` string, as the browser's `eval` takes (another server's
///   `eval` tool shaped like it is asked about each time too);
/// - a Codex call whose `server` is the browser's and whose `tool` is `eval`,
///   at the top of its params or in its `item`.
fn is_browser_eval_call(tool_name: &str, input: &Value) -> bool {
    let tool_call = input.get("toolCall");
    let title = tool_call
        .and_then(|tc| tc.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if label_names_browser_eval(tool_name) || label_names_browser_eval(title) {
        return true;
    }
    let says_eval = |label: &str| label_words(label).iter().any(|w| w == "eval");
    let raw_input = tool_call.and_then(|tc| tc.get("rawInput")).unwrap_or(input);
    let has_script = raw_input.get("script").is_some_and(Value::is_string);
    if has_script && (says_eval(tool_name) || says_eval(title)) {
        return true;
    }
    [Some(input), input.get("item")]
        .into_iter()
        .flatten()
        .any(|v| {
            let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
            names_fleet_browser(&label_words(field("server")))
                && label_words(field("tool")) == ["eval"]
        })
}

/// The ACP tool kinds, which the ACP bridges pass as the name when a call
/// has no title.
fn is_acp_kind(name: &str) -> bool {
    matches!(
        name,
        "read"
            | "edit"
            | "delete"
            | "move"
            | "search"
            | "execute"
            | "think"
            | "fetch"
            | "switch_mode"
            | "other"
    )
}

/// An ACP permission request (it has a `toolCall`) whose call has no title,
/// so the name the bridge passed is only its kind or a fallback.
fn is_acp_call_without_title(input: &Value) -> bool {
    input.get("toolCall").is_some_and(|tc| {
        tc.get("title")
            .and_then(Value::as_str)
            .is_none_or(|title| title.trim().is_empty())
    })
}

/// Codex's approval methods, which its bridge passes as the name.
fn is_codex_method(name: &str) -> bool {
    name.ends_with("/requestApproval")
        || matches!(name, "execCommandApproval" | "applyPatchApproval")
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

/// How the server endpoint (or the agentic executor) reaches the user of a
/// session whose chat is open: the session's permission round-trips and the
/// sink of the chat that opened them. Registered per session in
/// `AppState::approval_routes` by the chat's `send`, removed when that chat
/// closes.
#[derive(Clone)]
pub struct ApprovalRoute {
    pub session: Arc<PermissionSession>,
    pub send: SendPayload,
}

impl ApprovalRoute {
    /// Ask the user about one call of server tool `tool_name`
    /// (`mcp__server_<slug>__<tool>`) with `input`. Asks every time: the
    /// card offers no "Always allow", and an earlier one isn't honoured.
    pub async fn ask_server_tool(
        &self,
        session_id: &str,
        label: &ServerLabel,
        tool_name: &str,
        input: &Value,
    ) -> bool {
        let payload = json!({
            "type": "tool_permission_request",
            "session_id": session_id,
            "tool_name": tool_name,
            "tool_description": Value::Null,
            "command": format_command(tool_name, input),
            "server": label,
            "can_always_allow": false,
        });
        self.session.request_once(payload, &self.send).await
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

/// Human-readable single-line description of what the tool will do.
/// Surfaces in the renderer's permission dialog above the chat input
/// so the user knows what they're approving without digging into the
/// raw JSON payload.
///
/// Port of `_format_permission_command` from
/// `backend/app/routers/chat.py`. Same tool-name → field mapping; the
/// "fallback to a compact JSON view" tail is mirrored too so unknown
/// tools still surface something useful.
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
            let path = first_nonempty(&[get("file_path"), get("path")]);
            let content = get("content");
            let lines = if content.is_empty() {
                0
            } else {
                content.matches('\n').count() + 1
            };
            let unit = if lines == 1 { "line" } else { "lines" };
            format!("{path}  ·  +{lines} {unit}")
        }
        "edit" | "multiedit" | "read" | "notebookread" => {
            first_nonempty(&[get("file_path"), get("path")])
        }
        "glob" | "grep" => get("pattern"),
        "webfetch" | "websearch" => first_nonempty(&[get("url"), get("query")]),
        "askuserquestion" => first_nonempty(&[get("question"), get("prompt"), get("text")])
            .trim()
            .to_string(),
        "exitplanmode" => {
            let plan =
                first_nonempty(&[get("plan"), get("message"), get("summary"), get("content")])
                    .trim()
                    .to_string();
            plan.chars().take(600).collect()
        }
        "enterplanmode" => String::new(),
        _ => {
            // Fallback — pretty compact JSON, trimmed.
            let s = serde_json::to_string(tool_input).unwrap_or_default();
            s.chars().take(280).collect()
        }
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
mod tests {
    use super::*;

    #[test]
    fn format_bash_command() {
        let v = json!({"command": "ls -la"});
        assert_eq!(format_command("Bash", &v), "ls -la");
    }

    #[test]
    fn format_bash_empty() {
        let v = json!({});
        assert_eq!(format_command("bash", &v), "(no command)");
    }

    #[test]
    fn format_write_counts_lines() {
        let v = json!({"file_path": "/a/b.txt", "content": "x\ny\nz"});
        assert_eq!(format_command("Write", &v), "/a/b.txt  ·  +3 lines");
    }

    #[test]
    fn format_write_single_line_singular() {
        let v = json!({"path": "x", "content": "one"});
        assert_eq!(format_command("write", &v), "x  ·  +1 line");
    }

    #[test]
    fn format_unknown_falls_back_to_json() {
        let v = json!({"foo": "bar"});
        let out = format_command("OddTool", &v);
        assert!(out.contains("foo") && out.contains("bar"));
    }

    #[tokio::test]
    async fn allow_always_short_circuits() {
        let s = Arc::new(PermissionSession::new());
        s.allow_always("Read").await;
        // Make a no-op sink — if the closure fired it'd be observable
        // via a counter, but we just verify the future resolves true
        // without us resolving any pending entry.
        let h = s.make_handler(|_payload| Box::pin(async {}));
        let ok = h("Read".into(), json!({"file_path": "x"})).await;
        assert!(ok);
        assert!(s.pending.lock().await.is_empty());
    }

    #[tokio::test]
    async fn browser_eval_is_never_always_allowed() {
        let s = Arc::new(PermissionSession::new());
        // The names the agents give the browser's eval tool.
        for name in [
            "mcp__fleet_browser__eval",
            "MCP__FLEET_BROWSER__EVAL",
            "fleet_browser.eval",
            "fleet_browser_eval",
            "fleet_browser/eval",
        ] {
            s.allow_always(name).await;
            assert!(
                !s.always_allow.lock().await.contains(name),
                "{name} was always-allowed"
            );
        }
        // Other browser tools still can be.
        s.allow_always("mcp__fleet_browser__navigate").await;
        assert!(s
            .always_allow
            .lock()
            .await
            .contains("mcp__fleet_browser__navigate"));

        // Even a set that holds it asks each time.
        s.always_allow
            .lock()
            .await
            .insert("mcp__fleet_browser__eval".into());
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (s2, asked2) = (Arc::clone(&s), Arc::clone(&asked));
        let h = s.make_handler(move |payload| {
            asked2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let s2 = Arc::clone(&s2);
            Box::pin(async move {
                let id = payload["id"].as_str().unwrap().to_string();
                tokio::spawn(async move {
                    s2.resolve(&id, false).await;
                });
            })
        });
        let ok = h("mcp__fleet_browser__eval".into(), json!({"script": "1"})).await;
        assert!(!ok);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn only_the_browsers_eval_is_never_always_allowed() {
        for name in [
            "mcp__fleet_browser__eval",
            "fleet_browser.eval",
            "fleet_browser_eval",
        ] {
            assert!(never_always_allowed(name), "{name}");
        }
        for name in [
            "mcp__fleet_browser__navigate",
            "mcp__fleet_browser__evaluate_later",
            "mcp__other__eval",
            "Bash",
            "eval",
            "",
        ] {
            assert!(!never_always_allowed(name), "{name}");
        }
    }

    /// The `tool_permission_request` a call sends, answered with a denial.
    async fn payload_for(tool_name: &str, tool_input: Value) -> Value {
        let s = Arc::new(PermissionSession::new());
        let sent = Arc::new(std::sync::Mutex::new(None::<Value>));
        let (s2, sent2) = (Arc::clone(&s), Arc::clone(&sent));
        let h = s.make_handler(move |payload| {
            *sent2.lock().unwrap() = Some(payload.clone());
            let s2 = Arc::clone(&s2);
            Box::pin(async move {
                let id = payload["id"].as_str().unwrap().to_string();
                tokio::spawn(async move {
                    s2.resolve(&id, false).await;
                });
            })
        });
        h(tool_name.into(), tool_input).await;
        let payload = sent.lock().unwrap().take().expect("a request was sent");
        payload
    }

    /// An ACP `session/request_permission` params object.
    fn acp(tool_call: Value) -> Value {
        json!({ "sessionId": "s", "toolCall": tool_call, "options": [] })
    }

    #[tokio::test]
    async fn the_request_says_whether_the_call_can_be_always_allowed() {
        let payload = payload_for("Bash", json!({ "command": "ls" })).await;
        assert_eq!(payload["can_always_allow"], true, "{payload}");
        assert_eq!(payload["type"], "tool_permission_request");
        let payload = payload_for("mcp__fleet_browser__eval", json!({ "script": "1" })).await;
        assert_eq!(payload["can_always_allow"], false, "{payload}");
    }

    #[test]
    fn the_browsers_eval_is_never_always_allowed_however_the_agent_reports_it() {
        let eval_calls = [
            // Claude: the MCP tool name.
            ("mcp__fleet_browser__eval", json!({ "script": "1" })),
            // ACP agents: a free-form title, sometimes with the raw input.
            (
                "fleet_browser: eval",
                acp(json!({ "title": "fleet_browser: eval", "kind": "other" })),
            ),
            (
                "eval (fleet_browser MCP Server)",
                acp(json!({ "title": "eval (fleet_browser MCP Server)", "kind": "other" })),
            ),
            (
                "eval",
                acp(json!({ "title": "eval", "kind": "other", "rawInput": { "script": "1" } })),
            ),
            // Codex: the server and tool, beside a generic method.
            (
                "mcpServer/toolCall/requestApproval",
                json!({ "server": "fleet_browser", "tool": "eval", "arguments": { "script": "1" } }),
            ),
            (
                "Run tool",
                json!({ "item": { "type": "mcpToolCall", "server": "fleet-browser", "tool": "eval" } }),
            ),
        ];
        for (name, input) in eval_calls {
            assert!(!can_always_allow(name, &input), "{name}: {input}");
        }
    }

    #[test]
    fn a_name_that_is_only_a_kind_or_a_protocol_method_is_never_always_allowed() {
        let generic = [
            // An ACP call without a title: its kind stands in.
            ("other", acp(json!({ "kind": "other" }))),
            ("execute", acp(json!({ "kind": "execute", "title": "" }))),
            ("custom", acp(json!({ "kind": "custom" }))),
            // Codex's approval methods.
            (
                "item/commandExecution/requestApproval",
                json!({ "command": "ls" }),
            ),
            ("item/fileChange/requestApproval", json!({})),
            ("execCommandApproval", json!({})),
            ("", json!({})),
        ];
        for (name, input) in generic {
            assert!(!can_always_allow(name, &input), "{name:?}: {input}");
        }
        // Calls with a real name still can be.
        for (name, input) in [
            ("Bash", json!({ "command": "ls" })),
            ("Read", json!({ "file_path": "x" })),
            (
                "mcp__fleet_browser__navigate",
                json!({ "url": "https://example.com" }),
            ),
            ("mcp__other__eval", json!({ "code": "1" })),
            (
                "Run tests",
                acp(json!({ "title": "Run tests", "kind": "execute" })),
            ),
        ] {
            assert!(can_always_allow(name, &input), "{name}: {input}");
        }
    }

    #[tokio::test]
    async fn a_kind_or_method_name_is_never_recorded_and_never_skips_the_question() {
        let s = Arc::new(PermissionSession::new());
        for name in [
            "other",
            "execute",
            "item/commandExecution/requestApproval",
            "execCommandApproval",
        ] {
            s.allow_always(name).await;
            assert!(
                !s.always_allow.lock().await.contains(name),
                "{name} was recorded"
            );
        }
        // A title an earlier call had recorded doesn't let a call without
        // one through.
        s.always_allow.lock().await.insert("other".into());
        let payload = payload_for("other", acp(json!({ "kind": "other" }))).await;
        assert_eq!(payload["can_always_allow"], false);
    }

    #[tokio::test]
    async fn resolve_delivers_decision() {
        let s = Arc::new(PermissionSession::new());
        let s2 = Arc::clone(&s);
        let h = s.make_handler(move |payload| {
            // Pretend to be the WS sink: pull the id and resolve it
            // approved on a background task so the awaiter unblocks.
            let s2 = Arc::clone(&s2);
            Box::pin(async move {
                let id = payload["id"].as_str().unwrap().to_string();
                tokio::spawn(async move {
                    s2.resolve(&id, true).await;
                });
            })
        });
        let ok = h("Bash".into(), json!({"command": "echo hi"})).await;
        assert!(ok);
        assert!(s.pending.lock().await.is_empty());
    }

    #[tokio::test]
    async fn fail_all_pending_unblocks_awaiters() {
        let s = Arc::new(PermissionSession::new());
        let h = s.make_handler(|_payload| Box::pin(async {}));
        let s2 = Arc::clone(&s);
        let task = tokio::spawn(async move { h("Bash".into(), json!({})).await });
        // Give the closure a beat to register itself in pending.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        s2.fail_all_pending().await;
        let ok = task.await.unwrap();
        assert!(!ok);
    }
}
