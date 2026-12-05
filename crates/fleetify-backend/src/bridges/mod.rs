//! Agent bridges. Phase 1d: ClaudeBridge (subprocess `claude
//! --output-format stream-json`). Codex/OpenAI/SDK bridges are
//! Phase 2 (spec II.6). The normalized `BridgeEvent` is the exact wire
//! shape the `/ws/sessions` handler forwards (unchanged React client).

pub mod account_env;
pub mod acp;
pub mod acp_agent;
pub mod agentic_runner;
pub mod antigravity;
pub mod antigravity_sdk;
pub mod claude;
pub mod codex;
pub mod codex_client;
pub mod cursor;
pub mod github_copilot;
pub mod grok_cli;
pub mod hermes;
pub mod kimi;
pub(crate) mod mcp;
pub mod openai_compat;
pub mod openai_compat_tools;
pub mod opencode;
pub mod permission;
pub mod perplexity;
pub mod pi;
pub(crate) mod prompt;
pub mod questions;
pub(crate) mod spawn;
pub mod sse;
pub mod stderr_tail;
pub mod usage;

use std::sync::Arc;

use serde_json::Value;

mod context;
mod event;
mod overrides;
mod process;

pub use context::BridgeContext;
pub use event::{turn_sign_in, BridgeEvent};
pub use overrides::{acp_override_decision, parse_tool_overrides};
pub use process::apply_clean_path;
pub(crate) use process::end_process_tree;
pub(crate) use spawn::refuse_non_host_target;
/// Tool-dispatch wrapper used by the `/ws/sessions` send flow (parity
/// with chat.py picking ClaudeBridge / SdkBridge / Codex
/// by `session.tool`). Codex is an honest deferred stub (Phase 2
/// follow-up) that emits a clear "not implemented" + done.
#[derive(Clone)]
pub enum AnyBridge {
    Claude(Arc<claude::ClaudeBridge>),
    Codex(Arc<codex::CodexBridge>),
    /// Shared driver for every OpenAI-compatible cloud provider in the
    /// catalog (DeepSeek, Grok, NVIDIA NIM, Kimi-API, Gemini-API,
    /// Ollama, plus OpenAI itself going forward). Provider id lives on
    /// the inner bridge so we can preserve isolation in error messages
    /// + telemetry without N near-identical enum variants.
    OpenAICompat(Arc<openai_compat::OpenAICompatBridge>),
    /// Perplexity (Sonar) gets its own variant because it ALSO emits
    /// citations / search_results alongside the text delta — bridges
    /// see those as new `BridgeEvent`s, the renderer parks them under
    /// the assistant bubble.
    Perplexity(Arc<perplexity::PerplexityBridge>),
    /// Kimi (Moonshot) Code CLI over ACP (`kimi acp`). Shares the
    /// `AcpClient` with the other ACP bridges; spawns plain `kimi acp`
    /// (no model/approval flags), authenticates out-of-band (`kimi` →
    /// `/login`), and attaches MCP over `session/new`.
    Kimi(Arc<kimi::KimiBridge>),
    /// OpenCode CLI over ACP (`opencode acp`). Shares the `AcpClient` with
    /// the other ACP bridges; skips the ACP `authenticate` step and supports
    /// runtime model switching via `session/set_config_option`.
    OpenCode(Arc<opencode::OpenCodeBridge>),
    /// Hermes Agent over ACP (`hermes acp`). Forked from the OpenCode bridge;
    /// switches models via `session/set_model` and modes via `session/set_mode`,
    /// and prepends a system prompt as a leading text block.
    Hermes(Arc<hermes::HermesBridge>),
    /// Cursor CLI over ACP (`cursor-agent acp`). Forked from the OpenCode
    /// bridge — same live model/config switching + session resume; additionally
    /// answers Cursor's blocking `cursor/ask_question` / `cursor/create_plan`
    /// extension methods (routed to a renderer card via the chat router).
    Cursor(Arc<cursor::CursorBridge>),
    /// Grok Build CLI over ACP (`grok agent stdio`). Forked from the Cursor
    /// bridge — same live model/config switching + session resume. Auth is via
    /// an injected `XAI_API_KEY` env (no ACP `authenticate`); MCP is filtered to
    /// http/sse only (grok rejects stdio MCP entries).
    GrokCli(Arc<grok_cli::GrokCliBridge>),
    /// Antigravity SDK — the Python `google-antigravity` package, driven
    /// from a sidecar process, with API-key auth. The Antigravity CLI
    /// (`agy acp`) runs on [`AnyBridge::AcpAgent`].
    AntigravitySdk(Arc<antigravity_sdk::AntigravitySdkBridge>),
    /// Provider-agnostic agentic runner. Wraps any `ToolAdapter`
    /// (OpenAI-compat today; Anthropic/Gemini-direct/others slot in
    /// without enum churn) and drives the shared `drive_agentic_loop`,
    /// translating `TurnEvent` → `BridgeEvent` so the WS handler stays
    /// untouched. Dispatched by `chat.rs` when the session opts into
    /// tool use via `permission_mode = "acceptEdits"` (Chat-mode tools)
    /// or `"bypassPermissions"` (Autonomous tools).
    Agentic(Arc<agentic_runner::AgenticBridgeRunner>),
    /// GitHub Copilot CLI — ACP bridge (mirrors the other ACP agents).
    /// Spawns `copilot --acp --stdio` and drives the shared AcpClient.
    GitHubCopilot(Arc<github_copilot::GitHubCopilotBridge>),
    /// Every agent that speaks ACP the standard way (Kilo, Cline, Qwen Code,
    /// Goose, Kiro, oh-my-pi, OpenClaw): one bridge, configured per agent by
    /// an `acp_agent::AcpProfile`.
    AcpAgent(Arc<acp_agent::AcpAgentBridge>),
    /// Pi over its own JSONL RPC mode (`pi --mode rpc`): it has no ACP.
    Pi(Arc<pi::PiBridge>),
}

impl AnyBridge {
    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<BridgeEvent>> {
        match self {
            AnyBridge::Claude(b) => b.send_message(msg, ctx).await,
            AnyBridge::Codex(b) => b.send_message(msg, ctx).await,
            AnyBridge::OpenAICompat(b) => b.send_message(msg, ctx).await,
            AnyBridge::Perplexity(b) => b.send_message(msg, ctx).await,
            AnyBridge::Kimi(b) => b.send_message(msg, ctx).await,
            AnyBridge::OpenCode(b) => b.send_message(msg, ctx).await,
            AnyBridge::Hermes(b) => b.send_message(msg, ctx).await,
            AnyBridge::Cursor(b) => b.send_message(msg, ctx).await,
            AnyBridge::GrokCli(b) => b.send_message(msg, ctx).await,
            AnyBridge::AntigravitySdk(b) => b.send_message(msg, ctx).await,
            AnyBridge::Agentic(b) => b.send_message(msg, ctx).await,
            AnyBridge::GitHubCopilot(b) => b.send_message(msg, ctx).await,
            AnyBridge::AcpAgent(b) => b.send_message(msg, ctx).await,
            AnyBridge::Pi(b) => b.send_message(msg, ctx).await,
        }
    }
    pub async fn abort(&self) {
        match self {
            AnyBridge::Claude(b) => b.abort().await,
            AnyBridge::Codex(b) => b.abort().await,
            AnyBridge::OpenAICompat(b) => b.abort().await,
            AnyBridge::Perplexity(b) => b.abort().await,
            AnyBridge::Kimi(b) => b.abort().await,
            AnyBridge::OpenCode(b) => b.abort().await,
            AnyBridge::Hermes(b) => b.abort().await,
            AnyBridge::Cursor(b) => b.abort().await,
            AnyBridge::GrokCli(b) => b.abort().await,
            AnyBridge::AntigravitySdk(b) => b.abort().await,
            AnyBridge::Agentic(b) => b.abort().await,
            AnyBridge::GitHubCopilot(b) => b.abort().await,
            AnyBridge::AcpAgent(b) => b.abort().await,
            AnyBridge::Pi(b) => b.abort().await,
        }
    }
    /// claude_session_id (if the agent emitted one in `init`). For
    /// non-Claude bridges this is `None` — no resumable session.
    pub fn claude_session_id(&self) -> Option<String> {
        match self {
            AnyBridge::Claude(b) => b.claude_session_id.clone(),
            AnyBridge::GitHubCopilot(b) => {
                // ACP session id surfaces as `claude_session_id` for renderer parity.
                b.acp_session_id.try_lock().ok().and_then(|g| g.clone())
            }
            _ => None,
        }
    }

    /// Switch the live session's model, returning the refreshed model list as
    /// a `[{id, label}]` array. Only OpenCode supports mid-session switching
    /// today (its ACP `session/set_config_option`); other bridges error so
    /// the caller can surface a clear message.
    pub async fn set_model(&self, model_id: &str) -> anyhow::Result<Value> {
        match self {
            AnyBridge::OpenCode(b) => {
                let models = b.set_model(model_id).await?;
                Ok(opencode::models_to_json(&models))
            }
            AnyBridge::Cursor(b) => {
                let models = b.set_model(model_id).await?;
                Ok(cursor::models_to_json(&models))
            }
            AnyBridge::GrokCli(b) => {
                let models = b.set_model(model_id).await?;
                Ok(grok_cli::models_to_json(&models))
            }
            AnyBridge::Hermes(b) => {
                let models = b.set_model(model_id).await?;
                Ok(hermes::models_to_json(&models))
            }
            AnyBridge::AcpAgent(b) => {
                let models = b.set_model(model_id).await?;
                Ok(acp_agent::models_to_json(&models))
            }
            AnyBridge::Pi(b) => {
                let models = b.set_model(model_id).await?;
                Ok(pi::models_to_json(&models))
            }
            _ => Err(anyhow::anyhow!(
                "mid-session model switching is not supported for this agent"
            )),
        }
    }

    /// Set an arbitrary live-session config option (e.g. `effort`, `mode`).
    /// OpenCode-only today; returns the refreshed model list as `[{id,label}]`.
    pub async fn set_config(&self, config_id: &str, value: &str) -> anyhow::Result<Value> {
        match self {
            AnyBridge::OpenCode(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(opencode::models_to_json(&models))
            }
            AnyBridge::Cursor(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(cursor::models_to_json(&models))
            }
            AnyBridge::GrokCli(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(grok_cli::models_to_json(&models))
            }
            AnyBridge::Hermes(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(hermes::models_to_json(&models))
            }
            AnyBridge::AcpAgent(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(acp_agent::models_to_json(&models))
            }
            _ => Err(anyhow::anyhow!(
                "live config switching is not supported for this agent"
            )),
        }
    }
}

#[cfg(test)]
mod any_bridge_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn any_bridge_github_copilot_variant_exists() {
        let bridge = Arc::new(github_copilot::GitHubCopilotBridge::new(
            "test-session",
            "/tmp/test-project",
            "default",
            None,
            None,
            None,
        ));
        let any = AnyBridge::GitHubCopilot(bridge);
        assert!(any.claude_session_id().is_none());
    }
}

#[cfg(test)]
mod tests;
