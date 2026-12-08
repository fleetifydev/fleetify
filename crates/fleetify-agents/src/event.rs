//! The normalized event every agent driver emits, and its wire shape.

use serde_json::{json, Value};

/// Normalized event (parity with `ClaudeBridgeEvent`). `to_json()` is the
/// exact `{type, …}` envelope sent over the chat WebSocket.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeEvent {
    Status {
        status: String,
    },
    Init {
        session_id: String,
        claude_session_id: Option<String>,
        model: String,
        tools_count: usize,
    },
    MessageDelta {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolStart {
        tool_id: String,
        name: String,
        input: Value,
    },
    ToolUpdate {
        tool_id: String,
        input: Value,
    },
    ToolEnd {
        tool_id: String,
        output: String,
        is_error: bool,
    },
    Cost {
        usage: Value,
        cost_usd: f64,
        model: String,
    },
    Error {
        error: String,
    },
    CompactBoundary {
        compact_metadata: Value,
    },
    /// Web citation emitted by search-grounded providers (Perplexity
    /// Sonar). Renderer renders these as a CitationCard under the
    /// assistant bubble; multiple Citation events accumulate into the
    /// same card client-side.
    Citation {
        url: String,
        title: Option<String>,
        snippet: Option<String>,
    },
    /// Richer search-result row from providers that surface them
    /// separately from citations (Perplexity's `search_results` field).
    /// Carries an explicit title + optional date so the card can render
    /// "Article — Site — 2026-01-01" rows.
    SearchResult {
        url: String,
        title: String,
        snippet: Option<String>,
        date: Option<String>,
    },
    /// The agentic loop's permission gate is asking the user to approve
    /// a write/shell tool that the session's mode flagged as Ask. The
    /// renderer shows an inline approve/deny dialog tied to `call_id`;
    /// clicking either button comes back as the `permission_response`
    /// WebSocket command, which resolves the gate's
    /// pending oneshot and the loop continues. `tool_name` + `input`
    /// are included so the dialog can summarise the action.
    PermissionRequest {
        call_id: String,
        tool_name: String,
        input: Value,
    },
    /// Live, per-session model catalog surfaced by an agent that sources its
    /// models at runtime rather than from the static provider catalog
    /// (OpenCode). `models` is an array of `{id, label}`; `current` is the
    /// active model id. The renderer renders these in the composer's model
    /// picker and round-trips a `model_switch` command to change them.
    AvailableModels {
        models: Value,
        current: String,
    },
    /// Slash commands the agent advertises at runtime (OpenCode's
    /// `available_commands_update`). `commands` is an array of
    /// `{name, description}`; the composer merges them into its slash menu.
    SlashCommands {
        commands: Value,
    },
    /// The bridge needs the user to complete an external sign-in
    /// flow before it can produce a reply. The shell intercepts
    /// this event to open `url` in the OS browser (flipping
    /// `opened_in_browser` to true on success), then forwards it
    /// to the renderer which renders an info card. The bridge
    /// itself always emits `opened_in_browser: false`.
    AuthRequired {
        /// Logical provider id for routing (`"antigravity"` for now;
        /// future bridges can reuse this variant).
        provider: String,
        /// The exact URL the user should visit. Forwarded verbatim
        /// to the renderer so the "Open sign-in" fallback button
        /// can use it when shell-open failed.
        url: String,
        /// Set true by the shell layer after a successful OS-browser
        /// open. Bridge always emits false.
        opened_in_browser: bool,
    },
    /// The agent can't answer because it isn't signed in, and recovery is a
    /// sign-in outside the chat (not an in-chat OOB code like `AuthRequired`):
    /// the agent's login command, or an API key for the Antigravity SDK.
    /// Emitted instead of `Error` (or, for Claude Code, instead of the
    /// "Not logged in · Please run /login" reply). The renderer shows a
    /// sign-in card for the provider and re-sends the user's prompt once the
    /// sign-in succeeds.
    LoginRequired {
        /// Catalog id of the CLI agent (`"claude-code"`, `"grok-build"`, …):
        /// selects the login command (`cli_auth::login_spec`) and branding.
        provider: String,
        /// What the agent said, when it said something (shown on the card).
        detail: Option<String>,
    },
    /// How the agent's account is billed and how much of its plan's usage windows it has used
    /// (see `crate::usage`). On a subscription the windows are what runs out, not dollars;
    /// the renderer shows them instead of an API-priced cost. Any field may be absent.
    /// What the session runs with, as its agent starts it: the CLI's version, the permission mode,
    /// its MCP servers and their status, and the tools, skills, plugins and sub-agents it has.
    Env {
        detail: Value,
    },
    /// How the turn went: how long it took (`duration_ms`, `api_ms`, `ttft_ms`), how many model
    /// calls (`turns`), why it stopped (`stop_reason`), permissions it was denied (`denied`: tool
    /// names), and its tokens per model (`models`: [{model, input, output, cache_read,
    /// cache_write, web_searches}]). Fields an agent does not report are absent.
    TurnStats {
        detail: Value,
    },
    /// What the agent is going through right now that is not a step of its own: an API retry
    /// (`retry` {attempt, max, delay_ms, error, status}), compacting its conversation
    /// (`compacting`, then `compacted` {ok}), a model switch (`fallback` {from, to}), or its
    /// thinking so far (`thinking` {tokens}). `idle` clears it. Without this the agent looks frozen.
    Live {
        kind: String,
        detail: Value,
    },
    /// How full the session's context window is after the turn: the last request's tokens
    /// (what the model holds now) against the model's window. Near the top the agent compacts.
    Context {
        used: u64,
        window: u64,
    },
    /// A background task of the agent's, already in its wire shape: a sub-agent, a command it left
    /// running (`run_in_background`) or a workflow, as `subagent_start` {task_id, tool_use_id,
    /// description, task_type, kind}, `subagent_progress` and `subagent_end` {status, summary,
    /// usage}. `kind` is the agent's own word for it (Claude Code: `local_bash`, `local_agent`, …).
    Task {
        frame: Value,
    },
    Usage {
        /// the agent (`"claude"`, `"codex"`)
        provider: String,
        /// `"subscription"` or `"api"`, when the agent said
        billing: Option<String>,
        /// the subscription's plan, when known
        plan: Option<String>,
        /// `[{id, used, resets_at, status, minutes, overage}]`
        windows: Value,
    },
}

impl BridgeEvent {
    /// What this event says about the agent's sign-in: `Some(false)` when it
    /// asks for one, `Some(true)` when the model is answering (a signed-out
    /// agent never gets that far), else `None`. `Init` says nothing: Claude
    /// Code announces a session before it finds out it's signed out.
    pub fn sign_in_evidence(&self) -> Option<bool> {
        match self {
            BridgeEvent::LoginRequired { .. } => Some(false),
            BridgeEvent::MessageDelta { .. }
            | BridgeEvent::Thinking { .. }
            | BridgeEvent::ToolStart { .. } => Some(true),
            _ => None,
        }
    }

    /// The event for an agent that failed with `err`: a sign-in card when the
    /// agent says it isn't signed in ([`is_sign_in_error`]), else
    /// `fallback` as an error.
    pub fn sign_in_or_error(provider: &str, err: &str, fallback: String) -> Self {
        if is_sign_in_error(err) {
            BridgeEvent::LoginRequired {
                provider: provider.to_string(),
                detail: Some(err.to_string()),
            }
        } else {
            BridgeEvent::Error { error: fallback }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            BridgeEvent::Status { status } => json!({"type": "status", "status": status}),
            BridgeEvent::Init {
                session_id,
                claude_session_id,
                model,
                tools_count,
            } => json!({
                "type": "init", "session_id": session_id,
                "claude_session_id": claude_session_id, "model": model,
                "tools_count": tools_count
            }),
            BridgeEvent::MessageDelta { text } => {
                json!({"type": "message_delta", "delta": {"type": "text", "text": text}})
            }
            BridgeEvent::Thinking { text } => json!({"type": "thinking", "text": text}),
            BridgeEvent::ToolStart {
                tool_id,
                name,
                input,
            } => {
                json!({"type": "tool_start", "tool_id": tool_id, "name": name, "input": input})
            }
            BridgeEvent::ToolUpdate { tool_id, input } => {
                json!({"type": "tool_update", "tool_id": tool_id, "input": input})
            }
            BridgeEvent::ToolEnd {
                tool_id,
                output,
                is_error,
            } => json!({
                "type": "tool_end", "tool_id": tool_id, "output": output, "is_error": is_error
            }),
            BridgeEvent::Cost {
                usage,
                cost_usd,
                model,
            } => {
                json!({"type": "cost", "usage": usage, "cost_usd": cost_usd, "model": model})
            }
            BridgeEvent::Error { error } => json!({"type": "error", "error": error}),
            BridgeEvent::Env { detail } => json!({"type": "env", "env": detail}),
            BridgeEvent::TurnStats { detail } => {
                let mut v = detail.clone();
                if let Value::Object(ref mut m) = v {
                    m.insert("type".into(), json!("turn_stats"));
                }
                v
            }
            BridgeEvent::Task { frame } => frame.clone(),
            BridgeEvent::Live { kind, detail } => {
                json!({"type": "live", "kind": kind, "detail": detail})
            }
            BridgeEvent::Context { used, window } => {
                json!({"type": "context", "used": used, "window": window})
            }
            BridgeEvent::Usage {
                provider,
                billing,
                plan,
                windows,
            } => {
                json!({"type": "usage", "provider": provider, "billing": billing, "plan": plan, "windows": windows})
            }
            BridgeEvent::CompactBoundary { compact_metadata } => {
                json!({"type": "compact_boundary", "compact_metadata": compact_metadata})
            }
            BridgeEvent::Citation {
                url,
                title,
                snippet,
            } => json!({
                "type": "citation",
                "url": url,
                "title": title,
                "snippet": snippet,
            }),
            BridgeEvent::SearchResult {
                url,
                title,
                snippet,
                date,
            } => json!({
                "type": "search_result",
                "url": url,
                "title": title,
                "snippet": snippet,
                "date": date,
            }),
            BridgeEvent::PermissionRequest {
                call_id,
                tool_name,
                input,
            } => json!({
                "type": "permission_request",
                // `id` (not `call_id`) on the wire so the renderer reuses
                // its existing PermissionRequest store entry + dialog
                // component shape from the CLI-MCP flow. Backend keeps
                // `call_id` internally for clarity.
                "id": call_id,
                "tool_name": tool_name,
                "input": input,
            }),
            BridgeEvent::AvailableModels { models, current } => json!({
                "type": "available_models_update",
                "models": models,
                "current_model": current,
            }),
            BridgeEvent::SlashCommands { commands } => json!({
                "type": "slash_commands_update",
                "commands": commands,
            }),
            BridgeEvent::AuthRequired {
                provider,
                url,
                opened_in_browser,
            } => json!({
                "type": "auth_required",
                "provider": provider,
                "url": url,
                "opened_in_browser": opened_in_browser,
            }),
            BridgeEvent::LoginRequired { provider, detail } => {
                let mut v = json!({
                    "type": "login_required",
                    "provider": provider,
                });
                if let Some(d) = detail {
                    v["detail"] = json!(d);
                }
                v
            }
        }
    }
}

impl serde::Serialize for BridgeEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

/// Does an agent's error mean "sign in first"? ACP reserves `-32000` for
/// auth-required, worded "Authentication required" (Grok, Kimi);
/// neither half is enough alone, since Fleetify's own handler errors use
/// `-32000` too and "407 Proxy Authentication Required" isn't the agent's
/// login. Outside that code agents say "Not authenticated", "No
/// authentication information found" (Copilot) or "Not logged in" (Codex),
/// and Hermes' equivalent is having no model provider configured (`hermes
/// model` fixes it). Matched on the formatted error text so every ACP bridge
/// can use it on start-up and prompt errors. Fleetify's own wrappers (Kimi's
/// "Kimi authentication failed (…)") don't count by themselves: the agent's
/// words inside them decide.
pub fn is_sign_in_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    if m.contains("-32000") && m.contains("authentication required") {
        return true;
    }
    [
        "not authenticated",
        "unauthenticated",
        "no authentication information found",
        "not logged in",
        "login required",
        "please log in",
        "please login",
        "no llm provider configured",
    ]
    .iter()
    .any(|phrase| m.contains(phrase))
}
