//! The bridge for a task dispatched to an agent.

use super::*;

/// The bridge for a task dispatched to `target`, run in `target_cwd`. A
/// dispatched task never lands on the Fleet session, so the bridge gets the
/// target's template prompt, never Fleet's, and its prompts are asked through
/// `ask`, on the target session's card, under the one-asker rule (R48) for
/// the `servers` attached to the target. With the bridge comes the dispatched
/// Claude turn's handler registration, which must live as long as the turn.
/// The error is the summary the staff chat is told.
pub(in crate::engine) fn dispatched_turn_bridge(
    target: &Session,
    target_cwd: &str,
    turn_prompts: &crate::services::dispatch_prompts::TurnPrompts,
    servers: &TurnServers,
    ask: impl Fn(PromptSource) -> crate::bridges::permission::PermissionHandler,
) -> Result<
    (
        AnyBridge,
        Option<crate::services::dispatch_prompts::ClaudeRegistration>,
    ),
    String,
> {
    let target_id = target.id.clone();
    let target_cwd = target_cwd.to_string();
    let server_entries = &servers.entries;
    let servers_block = &servers.block;
    // The one-asker rule around the handler that asks the windows following
    // the target. Claude's asks arrive over `fleet_permission`, which
    // applies the rule itself.
    let dispatch_rule = |handler| servers.rule(handler);
    let mut claude_prompts = None;
    let any_bridge: AnyBridge = match target.tool.as_str() {
        "claude-code" => {
            let mut b = claude_bridge_for(target, target_cwd.clone());
            b.is_staff = false; // dispatched tasks always land on non-staff agents
            b.servers = server_entries.clone();
            b.servers_prompt = servers_block.clone();
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            // A dispatched turn asks the windows subscribed to the session.
            let handler = ask(PromptSource::Claude);
            claude_prompts = Some(crate::services::dispatch_prompts::register_claude(
                &target_id, &handler,
            ));
            b = b.with_permission_handler(handler);
            AnyBridge::Claude(std::sync::Arc::new(b))
        }
        "openai"
        | "anthropic"
        | "deepseek"
        | "grok"
        | "nvidia-nim"
        | "kimi-api"
        | "gemini-api"
        | "ollama"
        | "ollama-cloud"
        | "openrouter"
        | "cloudflare-workers-ai" => {
            let pid = target.tool.as_str();
            let Some(spec) = crate::providers::find_provider(pid) else {
                return Err(format!(
                    "Cannot dispatch: no provider `{pid}` is available."
                ));
            };
            let model = target.model_name.clone().unwrap_or_else(|| {
                spec.default_models
                    .first()
                    .map(|m| m.id.to_string())
                    .unwrap_or_default()
            });
            // A dispatched task gets this chat bridge, which has no tools:
            // nothing to work on a server with.
            if super::run_server_of(&target_id, &target_cwd)?.is_some() {
                return Err(crate::services::remote::profiles::no_tools_reason(&model));
            }
            let mut b = crate::bridges::openai_compat::OpenAICompatBridge::from_spec(
                spec,
                target_id.clone(),
                model,
                target.account_id.as_deref(),
            );
            if pid == "cloudflare-workers-ai" {
                match cloudflare_base_url() {
                    Some(u) => b.base_url = u,
                    None => {
                        return Err(
                            "Cannot dispatch: Cloudflare Workers AI has no account ID set."
                                .to_owned(),
                        );
                    }
                }
            }
            if pid == "ollama-cloud" {
                b.base_url = ollama_cloud_base_url_from_cfg();
            }
            AnyBridge::OpenAICompat(std::sync::Arc::new(b))
        }
        "perplexity" => {
            let model = target
                .model_name
                .clone()
                .unwrap_or_else(|| "sonar".to_string());
            // No tools: nothing to work on a server with.
            if super::run_server_of(&target_id, &target_cwd)?.is_some() {
                return Err(crate::services::remote::profiles::no_tools_reason(&model));
            }
            AnyBridge::Perplexity(std::sync::Arc::new(
                crate::bridges::perplexity::PerplexityBridge::new(
                    target_id.clone(),
                    model,
                    target.account_id.as_deref(),
                ),
            ))
        }
        "kimi-code" => {
            let mut b = crate::bridges::kimi::KimiBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.servers = server_entries.clone();
            // A dispatched Kimi agent inherits its template's system prompt
            // (e.g. reverse_engineering). Mirror the Claude dispatch arm.
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            if target.permission_mode == "default" {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Acp)));
            }
            AnyBridge::Kimi(std::sync::Arc::new(b))
        }
        "codex-cli" => {
            // Dispatched tasks always land on non-staff agents.
            let mut b = codex_bridge_for(target, target_cwd.clone(), false);
            b.servers = server_entries.clone();
            // Mirror the Claude dispatch arm: a dispatched Codex agent
            // inherits its template's system prompt (e.g. reverse_engineering).
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            if !matches!(
                target.permission_mode.as_str(),
                "never" | "bypassPermissions" | "dontAsk"
            ) {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Codex)));
            }
            // Its own questions, on the target session's card.
            b.question_asker = Some(crate::services::dispatch_prompts::question_asker(
                &target_id,
                turn_prompts,
            ));
            AnyBridge::Codex(std::sync::Arc::new(b))
        }
        "opencode" => {
            let mut b = crate::bridges::opencode::OpenCodeBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                target.effort.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.resume_session_id = target.claude_session_id.clone();
            b.servers = server_entries.clone();
            if !matches!(
                target.permission_mode.as_str(),
                "bypassPermissions" | "dontAsk"
            ) {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Acp)));
            }
            AnyBridge::OpenCode(std::sync::Arc::new(b))
        }
        "hermes-agent" => {
            let mut b = crate::bridges::hermes::HermesBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                target.effort.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.resume_session_id = target.claude_session_id.clone();
            b.servers = server_entries.clone();
            // A dispatched Hermes agent inherits its template's system prompt.
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            if !matches!(
                target.permission_mode.as_str(),
                "bypassPermissions" | "dontAsk"
            ) {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Acp)));
            }
            AnyBridge::Hermes(std::sync::Arc::new(b))
        }
        "cursor-cli" => {
            let mut b = crate::bridges::cursor::CursorBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                target.effort.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.resume_session_id = target.claude_session_id.clone();
            b.servers = server_entries.clone();
            if !matches!(
                target.permission_mode.as_str(),
                "bypassPermissions" | "dontAsk"
            ) {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Acp)));
            }
            AnyBridge::Cursor(std::sync::Arc::new(b))
        }
        "grok-build" => {
            let mut b = crate::bridges::grok_cli::GrokCliBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                target.effort.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.resume_session_id = target.claude_session_id.clone();
            b.servers = server_entries.clone();
            if !matches!(
                target.permission_mode.as_str(),
                "bypassPermissions" | "dontAsk"
            ) {
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Acp)));
            }
            AnyBridge::GrokCli(std::sync::Arc::new(b))
        }
        "github-copilot" => {
            let mut b = crate::bridges::github_copilot::GitHubCopilotBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                target.effort.clone(),
                Some(serde_json::json!({
                    "mcpServers": crate::services::mcp_dispatch::build_session_map(
                        &target_id,
                        false,
                        target.agent_template.as_deref(),
                        server_entries,
                    )
                })),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.servers = server_entries.clone();
            AnyBridge::GitHubCopilot(std::sync::Arc::new(b))
        }
        "antigravity-sdk" => {
            let system_prompt =
                crate::services::templates::resolve(target.agent_template.as_deref())
                    .map(|tpl| tpl.system_prompt.to_string());
            AnyBridge::AntigravitySdk(std::sync::Arc::new(
                crate::bridges::antigravity_sdk::AntigravitySdkBridge::new(
                    target_id.clone(),
                    target_cwd.clone(),
                    target.permission_mode.clone(),
                    target.model_name.clone(),
                    false, // dispatched tasks always land on non-staff agents
                    target.agent_template.clone(),
                    system_prompt,
                ),
            ))
        }
        tool if crate::bridges::acp_agent::profile(tool).is_some() => {
            let profile = crate::bridges::acp_agent::profile(tool).expect("checked above");
            let mut b = crate::bridges::acp_agent::AcpAgentBridge::new(
                profile,
                target_id.clone(),
                target_cwd.clone(),
                target.permission_mode.clone(),
                target.model_name.clone(),
                false, // dispatched tasks always land on non-staff agents
                target.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(target.tool_overrides.as_deref());
            b.resume_session_id = target.claude_session_id.clone();
            // An agent that takes no MCP servers gets no server tools either.
            let servers_block = if profile.mcp_servers {
                b.servers = server_entries.clone();
                servers_block.as_str()
            } else {
                ""
            };
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            if !crate::bridges::acp_agent::is_bypass(&target.permission_mode) {
                // Its prompts are translated to Claude Code's tool shapes, as
                // in a window.
                b = b.with_permission_handler(dispatch_rule(ask(PromptSource::Claude)));
            }
            AnyBridge::AcpAgent(std::sync::Arc::new(b))
        }
        "pi-agent" => {
            let mut b = crate::bridges::pi::PiBridge::new(
                target_id.clone(),
                target_cwd.clone(),
                target.model_name.clone(),
            );
            b.resume_session_id = target.claude_session_id.clone();
            b.permission_mode = target.permission_mode.clone();
            if let Some(tpl) = crate::services::templates::resolve(target.agent_template.as_deref())
            {
                b.system_prompt = Some(tpl.system_prompt.to_string());
            }
            // Its extensions' dialogs, on the target session's card.
            b.question_asker = Some(crate::services::dispatch_prompts::question_asker(
                &target_id,
                turn_prompts,
            ));
            AnyBridge::Pi(std::sync::Arc::new(b))
        }
        other => {
            return Err(format!(
                "Cannot dispatch: agent uses unsupported tool `{other}`."
            ));
        }
    };
    Ok((any_bridge, claude_prompts))
}
