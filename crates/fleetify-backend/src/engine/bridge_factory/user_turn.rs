//! The bridge for a user's turn.

use super::*;

/// The bridge for a user's turn of `session`, run in `agent_cwd`, with the
/// `servers` attached to the session.
pub(in crate::engine) async fn user_turn_bridge(
    st: &AppState,
    ctx: &TurnContext,
    session: &Session,
    agent_cwd: &str,
    servers: &TurnServers,
) -> Result<AnyBridge, BridgeRefusal> {
    let sid = session.id.clone();
    let agent_cwd = agent_cwd.to_string();
    let server_entries = &servers.entries;
    let servers_block = &servers.block;
    let server_rule = |handler| servers.rule(handler);
    let any_bridge: AnyBridge = match session.tool.as_str() {
        "claude-code" => {
            let mut b = claude_bridge_for(session, agent_cwd.clone());
            // Claude mounts each attached server and waits as long as the
            // user takes to answer a server tool's ask.
            b.servers = server_entries.clone();
            b.servers_prompt = servers_block.clone();
            b.effort = session.effort.clone().unwrap_or_default();
            // Staff vs non-staff (parity with chat.py: title gates the
            // orchestrator role). Staff gets the dispatch-protocol
            // system prompt; non-staff inherits its template's prompt
            // (e.g. reverse_engineering) when one is set.
            let is_staff = session.is_fleet();
            b.is_staff = is_staff;
            if is_staff {
                b.staff_agents = st.intelligence.fleet_subagents();
            }
            if let Some(prompt) = system_prompt_for(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // Wire fleet-permission for every non-staff Claude session,
            // in ALL modes. Default mode round-trips each gated tool
            // through `/api/internal/permission_prompt` → the renderer
            // dialog. Bypass/acceptEdits auto-allow ordinary tools via the
            // CLI mode flag (they never hit the tool), but Claude's
            // built-in AskUserQuestion can't render headlessly, so the CLI
            // falls back to the permission tool for it regardless of mode —
            // that's how the interactive question card reaches the user
            // even under bypass. (The AskUserQuestion branch in
            // internal.rs intercepts it before this yes/no handler runs.)
            // Permission is served IN-PROCESS now (backend MCP-over-HTTP
            // endpoint, routers::internal::mcp_permission_*), so it's always
            // reachable - no sidecar binary to gate on (this used to skip
            // wiring when fleet-permission-mcp wasn't built, which silently
            // disabled the approval dialog). Wire it for every non-staff
            // session; claude.rs only adds --permission-prompt-tool when a
            // handler is present.
            if !is_staff {
                let handler = waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Claude, &ctx.prompts),
                );
                st.permission_registry
                    .lock()
                    .await
                    .insert(sid.clone(), handler.clone());
                b = b.with_permission_handler(handler);
            }
            // ask_user (interactive question card) — wired for EVERY Claude
            // session, staff included. The in-process fleet_permission server
            // is always reachable, and the model-facing `ask_user` tool is the
            // headless-safe replacement for AskUserQuestion: Claude Code 2.1.x
            // removed `--permission-prompt-tool` and can't render the built-in
            // ask card, so the old interception never fires. claude.rs mounts
            // fleet_permission + disables AskUserQuestion whenever this is set.
            b.ask_user_enabled = true;
            AnyBridge::Claude(Arc::new(b))
        }
        // Generic OpenAI-compatible cloud providers (including "openai"
        // itself). Each one's catalog entry supplies the base URL,
        // env-var hint, and default model list — the bridge stays
        // provider-agnostic.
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
            let pid = session.tool.as_str();
            let Some(spec) = crate::providers::find_provider(pid) else {
                return Err(BridgeRefusal {
                    error: format!("unknown provider {pid}"),
                    reason: format!("unknown provider {pid}"),
                });
            };
            // Safety-net: the session's model goes out as picked; a session
            // with no model heals to the provider's first baked model, or goes
            // out as is when the provider has no baked list (dynamic / CLI
            // providers like Ollama). `None` (nothing to heal to) surfaces the
            // same error-event shape as the `unknown provider` branch above.
            let model = match crate::providers::helpers::resolve_dispatch_model(
                session.model_name.as_deref(),
                spec,
            ) {
                Some(m) => m,
                None => {
                    return Err(BridgeRefusal {
                        error: format!("model is no longer available for {pid}"),
                        reason: format!("model is no longer available for {pid}"),
                    });
                }
            };

            // Agentic dispatch: HTTP-provider sessions ALWAYS run through
            // the agentic loop (workspace context in the system prompt +
            // tool access scaled to the session's permission_mode). The
            // legacy single-shot bridge survives ONLY for Ollama, where
            // local models can't reliably emit OpenAI-style tool_call
            // deltas and a half-broken loop would burn wall-clock on
            // turns that never converge.
            //
            // permission_mode → agentic Mode:
            //   "bypassPermissions" → Autonomous   (all tools auto)
            //   "acceptEdits"       → AcceptEdits  (reads + writes auto)
            //   anything else       → Chat         (reads auto, writes/shell deny)
            //
            // "default" now lands in Chat (was: legacy = no tools, no
            // context). Result: every HTTP session gets workspace context
            // and read tools from day one; the user opts up to writes /
            // shell via the Perms chip as needed.
            let agentic_mode = if pid == "ollama" || pid == "ollama-cloud" {
                None
            } else {
                Some(match session.permission_mode.as_str() {
                    "bypassPermissions" => crate::agentic::Mode::Autonomous,
                    "acceptEdits" => crate::agentic::Mode::AcceptEdits,
                    _ => crate::agentic::Mode::Chat,
                })
            };

            // A session on a server: the agent runs here, and its tools act
            // on the server. One with no tools has nothing to work there with.
            let run_server = super::run_server_of(&sid, &agent_cwd).map_err(super::refusal)?;
            if run_server.is_some() && agentic_mode.is_none() {
                return Err(super::refusal(
                    crate::services::remote::profiles::no_tools_reason(&model),
                ));
            }

            if let Some(mode) = agentic_mode {
                let workspace = if run_server.is_some() {
                    crate::agentic::Workspace::remote_only()
                } else {
                    match crate::agentic::Workspace::new(&agent_cwd) {
                        Ok(w) => w,
                        Err(e) => {
                            return Err(BridgeRefusal {
                                error: format!("agentic workspace init failed: {e}"),
                                reason: format!("agentic workspace init failed: {e}"),
                            });
                        }
                    }
                };
                // The run server's last probe describes it to the agent and
                // in its tools.
                let mut probes = servers.probes.clone();
                if let Some(server) = &run_server {
                    if let Some(probe) = st.remote.last_probe(&server.connection.id).await {
                        probes.insert(server.connection.id.clone(), probe);
                    }
                }
                let servers_text = match &run_server {
                    Some(server) => {
                        let block = crate::services::remote::context::run_server_block(
                            server,
                            probes.get(&server.connection.id),
                        );
                        if servers_block.is_empty() {
                            block
                        } else {
                            format!("{block}\n\n{servers_block}")
                        }
                    }
                    None => servers_block.clone(),
                };
                let mut tool_ctx = crate::bridges::BridgeContext {
                    account_id: session.account_id.clone(),
                    ..Default::default()
                };
                if pid == "cloudflare-workers-ai" {
                    match cloudflare_base_url() {
                        Some(u) => tool_ctx.base_url_override = Some(u),
                        None => {
                            return Err(BridgeRefusal {
                                error: CLOUDFLARE_NOT_CONNECTED.to_string(),
                                reason: CLOUDFLARE_NOT_CONNECTED.to_string(),
                            });
                        }
                    }
                }
                let adapter =
                    match crate::bridges::openai_compat_tools::OpenAICompatToolAdapter::from_spec(
                        spec,
                        model.clone(),
                        &tool_ctx,
                    )
                    .map(|a| a.with_effort(session.effort.clone()))
                    {
                        Ok(a) => a,
                        Err(e) => {
                            return Err(BridgeRefusal {
                                error: format!("agentic adapter init failed: {e}"),
                                reason: format!("agentic adapter init failed: {e}"),
                            });
                        }
                    };
                // System prompt build walks the workspace tree once at
                // session start; the runner caches it for the session's
                // lifetime. Stale-tree risk is acceptable (file listing
                // staleness; nothing the model couldn't recover via
                // list_dir on demand).
                // Staff orchestrator on a built-in agentic provider: lead with the
                // Fleet prompt from the installed intelligence
                // instead of the generic coding-assistant header; <environment> +
                // <tool_usage> still follow.
                let staff = fleet_prompt(st, session).await;
                let system_prompt = crate::agentic::build_system_context(
                    &workspace,
                    staff.as_deref(),
                    Some(&servers_text),
                )
                .await;
                let mut runner = crate::bridges::agentic_runner::AgenticBridgeRunner::new(
                    sid.clone(),
                    model,
                    std::sync::Arc::new(adapter),
                    workspace,
                    mode,
                    system_prompt,
                );
                // The attached servers' tools join this turn's catalog; the
                // runner is built anew each turn, so a change of attachments,
                // policy or plan mode applies on the next one. On a server
                // the run server's tools replace the base catalog, under the
                // same names.
                if run_server.is_some() || !servers.servers.is_empty() {
                    let on_server = run_server.is_some();
                    let remote = crate::agentic::RemoteTools {
                        mgr: st.remote.clone(),
                        run_server,
                        servers: servers.servers.to_vec(),
                        plan_mode: servers.plan_mode,
                        probes,
                        scope: crate::services::turn_scope::current(&sid),
                    };
                    if on_server {
                        runner.catalog = remote.catalog();
                    } else {
                        runner.catalog.extend(remote.catalog());
                    }
                    runner.remote = Some(Arc::new(remote));
                }
                AnyBridge::Agentic(Arc::new(runner))
            } else {
                // Legacy path — single-shot chat, no tools, identical to
                // pre-agentic behaviour. Ollama always lands here for now
                // (see comment above on tool_call reliability).
                let mut b = crate::bridges::openai_compat::OpenAICompatBridge::from_spec(
                    spec,
                    sid.clone(),
                    model,
                    session.account_id.as_deref(),
                );
                if pid == "ollama" {
                    if let Ok(home) = std::env::var("FLEETIFY_HOME") {
                        let cfg_path = std::path::PathBuf::from(home);
                        let cfg = std::fs::read_to_string(cfg_path.join("fleet.config.json"))
                            .ok()
                            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                            .unwrap_or_else(|| json!({}));
                        if let Some(url) = cfg
                            .get("providers")
                            .and_then(|p| p.get("ollama_base_url"))
                            .and_then(|u| u.as_str())
                        {
                            b.base_url = url.to_string();
                        }
                    }
                }
                if pid == "cloudflare-workers-ai" {
                    match cloudflare_base_url() {
                        Some(u) => b.base_url = u,
                        None => {
                            return Err(BridgeRefusal {
                                error: CLOUDFLARE_NOT_CONNECTED.to_string(),
                                reason: CLOUDFLARE_NOT_CONNECTED.to_string(),
                            });
                        }
                    }
                }
                if pid == "ollama-cloud" {
                    // TODO(ollama-cloud): dispatch goes to {base}/v1/chat/completions (local parity). Cloud /v1 is undocumented — if it 404s with a real key, add a native /api/chat sender. Verified in Task 16 E2E.
                    b.base_url = ollama_cloud_base_url_from_cfg();
                }
                AnyBridge::OpenAICompat(Arc::new(b))
            }
        }
        "perplexity" => {
            let model = session
                .model_name
                .clone()
                .unwrap_or_else(|| "sonar".to_string());
            // No tools: nothing to work on a server with.
            if super::run_server_of(&sid, &agent_cwd)
                .map_err(super::refusal)?
                .is_some()
            {
                return Err(super::refusal(
                    crate::services::remote::profiles::no_tools_reason(&model),
                ));
            }
            AnyBridge::Perplexity(Arc::new(crate::bridges::perplexity::PerplexityBridge::new(
                sid.clone(),
                model,
                session.account_id.as_deref(),
            )))
        }
        "kimi-code" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::kimi::KimiBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            b.servers = server_entries.clone();
            // ACP has no system-prompt slot — staff gets the orchestrator
            // prompt, non-staff inherits its
            // template prompt; KimiBridge prepends it onto the turn. Parity
            // with the Claude block.
            if let Some(prompt) = system_prompt_for(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // Live permission dialog only in `default` mode (the one mode ACP
            // routes through on_permission_request); staff sessions skip it.
            if !is_staff && session.permission_mode == "default" {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Acp, &ctx.prompts),
                )));
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            AnyBridge::Kimi(Arc::new(b))
        }
        "antigravity-sdk" => {
            let is_staff = session.is_fleet();
            let system_prompt = system_prompt_for(st, session).await;
            AnyBridge::AntigravitySdk(Arc::new(
                crate::bridges::antigravity_sdk::AntigravitySdkBridge::new(
                    sid.clone(),
                    agent_cwd.clone(),
                    session.permission_mode.clone(),
                    session.model_name.clone(),
                    is_staff,
                    session.agent_template.clone(),
                    system_prompt,
                ),
            ))
        }
        "codex-cli" => {
            let is_staff = session.is_fleet();
            // Codex's app-server has no system-prompt flag, so the staff
            // dispatch protocol (or a template prompt) is prepended to the
            // turn input by the bridge — parity with the antigravity arm.
            // Without this the Fleet (staff) Codex agent never learns
            // its Fleet prompt and can't delegate.
            let system_prompt = system_prompt_for(st, session).await;
            let mut b = codex_bridge_for(session, agent_cwd.clone(), is_staff);
            b.system_prompt = with_servers_block(system_prompt, servers_block);
            b.servers = server_entries.clone();
            // Codex V2 surfaces approvals through `on_approval_request`
            // in every mode except bypass/dontAsk/never. Wire the handler
            // for all ask-like modes (default, acceptEdits, untrusted,
            // on-request); skip for autonomous modes. The bridge itself
            // short-circuits inside the closure when perm_mode is bypass.
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "never" | "bypassPermissions" | "dontAsk"
                )
            {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Codex, &ctx.prompts),
                )));
            }
            // Its own questions (request_user_input), on the session's card.
            b.question_asker = Some(crate::services::session_runtime::question_asker(
                &sid,
                &ctx.prompts,
            ));
            AnyBridge::Codex(Arc::new(b))
        }
        "opencode" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::opencode::OpenCodeBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                session.effort.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            // Resume the prior OpenCode ACP session if we persisted one
            // (our Init event stamped it into session.claude_session_id).
            b.resume_session_id = session.claude_session_id.clone();
            b.servers = server_entries.clone();
            // Fleet's own session runs the orchestrator prompt, as on the
            // other providers: without it the model is a plain coding agent
            // that never dispatches.
            if let Some(prompt) = fleet_prompt(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // OpenCode surfaces tool approvals over ACP `session/request_permission`
            // in every mode except the bypass modes — wire the dialog whenever
            // the user-facing mode could ask (mirrors the Codex gate).
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "bypassPermissions" | "dontAsk"
                )
            {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Acp, &ctx.prompts),
                )));
            }
            AnyBridge::OpenCode(Arc::new(b))
        }
        "hermes-agent" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::hermes::HermesBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                session.effort.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            // Resume the prior Hermes ACP session if we persisted one.
            b.resume_session_id = session.claude_session_id.clone();
            b.servers = server_entries.clone();
            // Staff gets the orchestrator prompt; non-staff inherits its
            // template prompt. Hermes prepends it as a leading ACP text block.
            if let Some(prompt) = system_prompt_for(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // Wire the live permission dialog except in bypass modes.
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "bypassPermissions" | "dontAsk"
                )
            {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Acp, &ctx.prompts),
                )));
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            AnyBridge::Hermes(Arc::new(b))
        }
        "cursor-cli" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::cursor::CursorBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                session.effort.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            // Resume the prior Cursor ACP session if we persisted one (our Init
            // event stamped it into session.claude_session_id).
            b.resume_session_id = session.claude_session_id.clone();
            b.servers = server_entries.clone();
            // Cursor routes tool approvals over ACP `session/request_permission`
            // in every mode except the bypass modes — wire the dialog whenever
            // the user-facing mode could ask (mirrors the OpenCode gate).
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "bypassPermissions" | "dontAsk"
                )
            {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Acp, &ctx.prompts),
                )));
                // Cursor's blocking extension methods (ask_question / create_plan)
                // surface to the renderer through the same per-session round-trip
                // infrastructure as permissions (see interactive_session).
                b = b.with_cursor_request_handlers(
                    Some(asks_user(
                        &sid,
                        request_handler(&ctx.prompts, "cursor_ask_question"),
                    )),
                    Some(asks_user(
                        &sid,
                        request_handler(&ctx.prompts, "cursor_create_plan"),
                    )),
                );
            }
            AnyBridge::Cursor(Arc::new(b))
        }
        "grok-build" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::grok_cli::GrokCliBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                session.effort.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            // Resume the prior Grok ACP session if we persisted one (our Init
            // event stamped it into session.claude_session_id).
            b.resume_session_id = session.claude_session_id.clone();
            b.servers = server_entries.clone();
            // Grok routes tool approvals over ACP `session/request_permission`
            // in every mode except the bypass modes — wire the dialog whenever
            // the user-facing mode could ask (mirrors the Cursor gate). Grok has
            // no blocking extension methods (no with_cursor_request_handlers).
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "bypassPermissions" | "dontAsk"
                )
            {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(&sid, PromptSource::Acp, &ctx.prompts),
                )));
            }
            AnyBridge::GrokCli(Arc::new(b))
        }
        "github-copilot" => {
            let mut b = crate::bridges::github_copilot::GitHubCopilotBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                session.effort.clone(),
                Some(serde_json::json!({
                    "mcpServers": crate::services::mcp_dispatch::build_session_map(
                        &sid,
                        session.is_fleet(),
                        session.agent_template.as_deref(),
                        server_entries,
                    )
                })),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            b.servers = server_entries.clone();
            AnyBridge::GitHubCopilot(Arc::new(b))
        }
        // Every agent the generic ACP bridge drives (Kilo, Cline, Qwen Code,
        // Goose, Kiro, oh-my-pi, OpenClaw, Antigravity CLI).
        tool if crate::bridges::acp_agent::profile(tool).is_some() => {
            let profile = crate::bridges::acp_agent::profile(tool).expect("checked above");
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::acp_agent::AcpAgentBridge::new(
                profile,
                sid.clone(),
                agent_cwd.clone(),
                session.permission_mode.clone(),
                session.model_name.clone(),
                is_staff,
                session.agent_template.clone(),
            );
            b.tool_overrides =
                crate::bridges::parse_tool_overrides(session.tool_overrides.as_deref());
            // Resume the agent's own session: our Init event stamped its id
            // into session.claude_session_id.
            b.resume_session_id = session.claude_session_id.clone();
            // An agent that takes no MCP servers gets no server tools either.
            let servers_block = if profile.mcp_servers {
                b.servers = server_entries.clone();
                servers_block.as_str()
            } else {
                ""
            };
            // ACP has no system-prompt slot: staff gets the orchestrator
            // prompt, anyone else their template's, as a leading text block.
            if let Some(prompt) = system_prompt_for(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // The dialog for the modes that can ask; the bypass modes are
            // answered by the bridge without it.
            if !is_staff && !crate::bridges::acp_agent::is_bypass(&session.permission_mode) {
                b = b.with_permission_handler(server_rule(waits_on_user(
                    &sid,
                    permission_handler(
                        &sid,
                        // Its prompts are translated to Claude Code's tool shapes.
                        PromptSource::Claude,
                        &ctx.prompts,
                    ),
                )));
            }
            b.system_prompt = with_servers_block(b.system_prompt.take(), servers_block);
            AnyBridge::AcpAgent(Arc::new(b))
        }
        "pi-agent" => {
            let is_staff = session.is_fleet();
            let mut b = crate::bridges::pi::PiBridge::new(
                sid.clone(),
                agent_cwd.clone(),
                session.model_name.clone(),
            );
            // Resume Pi's own session (our Init event stamped its id).
            b.resume_session_id = session.claude_session_id.clone();
            b.permission_mode = session.permission_mode.clone();
            if !is_staff
                && !matches!(
                    session.permission_mode.as_str(),
                    "bypassPermissions" | "dontAsk"
                )
            {
                b.permission_handler = Some(server_rule(waits_on_user(
                    &sid,
                    permission_handler(
                        &sid,
                        // Pi's own tool names: an unknown shape always asks.
                        PromptSource::Claude,
                        &ctx.prompts,
                    ),
                )));
            }
            if let Some(prompt) = system_prompt_for(st, session).await {
                b.system_prompt = Some(prompt);
            }
            // Its extensions' dialogs, on the session's card.
            b.question_asker = Some(crate::services::session_runtime::question_asker(
                &sid,
                &ctx.prompts,
            ));
            AnyBridge::Pi(Arc::new(b))
        }
        other => {
            return Err(BridgeRefusal {
                error: format!("tool {other:?} not yet supported (Phase 2)"),
                reason: format!("tool {other:?} not yet supported"),
            });
        }
    };
    Ok(any_bridge)
}
