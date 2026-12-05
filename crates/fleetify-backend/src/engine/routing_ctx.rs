//! Which agent and model a user's turn runs on: the session's own, or for an
//! Auto session the one the build's Auto routing picks.

use super::*;

/// Resolve the routing of a user's turn of `session` for `text`, before its
/// bridge is built. An Auto session is swapped to the routed agent and model,
/// and the turn's windows are told what Auto picked; a pinned session is left
/// as it is.
pub(super) async fn route_turn(
    st: &AppState,
    ctx: &TurnContext,
    session: &mut Session,
    text: &str,
) -> crate::services::routing::persist::RoutingResolution {
    let sid = session.id.clone();
    // ── Provider routing, resolved BEFORE the bridge is built ──
    // For an "Auto" session (tool == "auto") we must dispatch to the ROUTED
    // provider's bridge, not a literal "auto" bridge. So resolve routing
    // here, then swap session.tool/model to the routed pair so the existing
    // bridge match below builds the right bridge. A pinned (non-auto) session
    // keeps its single-agent candidate set and is left untouched.
    // Auto is keyed on the TOOL sentinel only. A manual agent can
    // legitimately have model_name == "auto" (e.g. GitHub Copilot's native
    // `auto` model), which must NOT trigger Auto routing.
    let is_auto = session.tool == "auto";
    // Auto's agent and model are the build's to decide; a non-auto (manual /
    // pinned) session keeps the user's orchestrator path.
    let resolution = if is_auto {
        st.intelligence.route_auto_turn(st, &sid, text).await
    } else {
        let route_task = crate::services::routing::traits::RoutingTask {
            flow: crate::services::routing::traits::TaskFlow::Chat {
                session_id: sid.clone(),
            },
            user_prompt: text.to_string(),
            conversation_history: None,
            workspace_context: crate::services::routing::traits::WorkspaceHints::default(),
            user_hint: None,
            allowed_agents: match session.tool.as_str() {
                "claude-code" => vec![crate::services::routing::traits::AgentKind::Claude],
                "openai" => vec![crate::services::routing::traits::AgentKind::OpenAI],
                "codex-cli" => vec![crate::services::routing::traits::AgentKind::Codex],
                "github-copilot" => {
                    vec![crate::services::routing::traits::AgentKind::GitHubCopilot]
                }
                _ => vec![crate::services::routing::traits::AgentKind::Claude],
            },
            budget_remaining: None,
        };
        crate::services::routing::persist::resolve_routing_for_turn(
            &st.auth.pool,
            &st.routing,
            &sid,
            &session.tool,
            session.model_name.as_deref(),
            route_task,
        )
        .await
    };
    // Auto bridge-swap: mutate `session` to the routed (agent, model). If the
    // master toggle is off so routing didn't pick (model stays "auto"), fall
    // back to a safe default — never feed a bridge the "auto" sentinel.
    if is_auto {
        // tool_override carries the chosen execution path (claude / codex /
        // openai / gemini-api / anthropic); fall back to the agent's
        // default tool string defensively.
        session.tool = resolution.tool_override.clone().unwrap_or_else(|| {
            crate::services::routing::persist::agent_kind_to_str(resolution.agent).to_string()
        });
        session.model_name = if resolution.model.is_empty() || resolution.model == "auto" {
            Some("claude-sonnet-4-6".to_string())
        } else {
            Some(resolution.model.clone())
        };
        // Tell the renderer what Auto picked for this turn, and the effort the
        // bridge will really run with, so the composer can show it.
        let model = session.model_name.clone().unwrap_or_default();
        let requested = session.effort.clone().unwrap_or_default();
        ctx.emitter
            .emit(json!({
                "type": "routed",
                "session_id": sid,
                "agent": session.tool,
                "model": model,
                "effort": applied_effort(&session.tool, &model, &requested),
                "requested_effort": requested,
            }))
            .await;
    }
    resolution
}

/// The context a user's turn hands its bridge for `resolution`: the routed
/// model, the session's account, and the user's gateway for an HTTP
/// provider while their routing is on. With it, the account a sign-in card
/// must sign in (`None`: the System account).
pub(super) async fn user_turn_bridge_context(
    st: &AppState,
    session: &Session,
    resolution: &crate::services::routing::persist::RoutingResolution,
) -> (crate::bridges::BridgeContext, Option<String>) {
    let sid = session.id.clone();
    // ── Provider routing per turn ──
    // Resolved ABOVE (before the bridge was built) into `resolution`, so an
    // Auto session dispatches to the routed provider's bridge. `resolution`
    // drives BridgeContext.model_override + the cost-emitter decision id below.
    //
    // If routing picked a DIFFERENT agent than the bridge we already
    // constructed from session.tool, warn — we can override the model
    // via BridgeContext but cannot swap the bridge identity mid-turn.
    // Full bridge-swap is deferred (see task notes).
    let bridge_tool_str = match session.tool.as_str() {
        "claude-code" | "openai" | "codex-cli" | "github-copilot" => session.tool.as_str(),
        _ => "claude-code",
    };
    let resolution_tool_str =
        crate::services::routing::persist::agent_kind_to_str(resolution.agent);
    if resolution_tool_str != bridge_tool_str {
        tracing::warn!(
            target: "fleet-backend",
            session_id = %sid,
            bridge_agent = bridge_tool_str,
            routed_agent = resolution_tool_str,
            "routing: decision picked a different agent than session.tool; \
             keeping bridge identity, applying model override only"
        );
    }

    // Build the BridgeContext: model override is always set (so the
    // bridge uses the pinned / freshly-routed tier). Proxy gateway
    // resolution depends on the routed agent's provider family AND on
    // the master toggle — when routing is disabled in Settings → Routers
    // we MUST NOT redirect outbound traffic through the active proxy
    // gateway. Mirrors the gate `resolve_routing_for_dispatch` applies in
    // `persist.rs` so chat and dispatch flows agree on what "routing off"
    // means end-to-end.
    // Kimi and GitHub Copilot share the OpenAI-compatible bucket: the
    // routing layer has no Cli provider family.
    let provider_for_proxy = crate::services::routing::persist::provider_kind_for(resolution.agent);
    // Multi-account: resolve the session's account to the subprocess env
    // (CLAUDE_CONFIG_DIR for config-dir agents, HOME bundle otherwise) + a HOME
    // path for antigravity's in-process disk reads. HTTP bridges use account_id.
    let account_env = crate::services::accounts::resolve_env(
        &st.auth.pool,
        &session.tool,
        session.account_id.as_deref(),
        session.user_id.as_deref().unwrap_or(""),
    )
    .await;
    let home_override =
        crate::services::accounts::resolve_home(&st.auth.pool, session.account_id.as_deref()).await;
    // The account a sign-in card must sign in, so the retry finds the login:
    // the session's pinned account, else the provider's main account (what
    // resolve_env just used), else System (`None`).
    let login_account_id: Option<String> = match session.account_id.as_deref() {
        Some(id) if crate::services::accounts::is_system(Some(id)) => None,
        Some(id) => Some(id.to_string()),
        None => {
            crate::services::accounts::default_account_for(
                &st.auth.pool,
                &session.tool,
                session.user_id.as_deref().unwrap_or(""),
            )
            .await
        }
    };
    let mut bridge_ctx = crate::bridges::BridgeContext {
        model_override: if resolution.model.is_empty() {
            None
        } else {
            Some(resolution.model.clone())
        },
        home_override,
        account_env,
        account_id: session.account_id.clone(),
        // Written out, not `..Default::default()`: that left this `false` on
        // the user's own turns, so the credential opt-in never took effect
        // and every turn failed the credential pre-flight.
        container_mount_credentials: mounts_credentials(session),
        base_url_override: None,
        extra_headers: http::HeaderMap::new(),
    };
    // A gateway takes an HTTP provider's calls only: a CLI agent calls its
    // own service, so its context gets none, and the log below says where
    // the call really goes.
    if st.routing.enabled() && crate::services::routing::vendor::is_http_provider(&session.tool) {
        if let Some((url, headers)) = st.routing.proxy_for(provider_for_proxy) {
            bridge_ctx.base_url_override = Some(url);
            bridge_ctx.extra_headers = headers;
            // A gateway that names models its own way (`openai/gpt-5`).
            let model = bridge_ctx
                .model_override
                .clone()
                .or_else(|| session.model_name.clone())
                .filter(|m| !m.is_empty());
            if let Some(m) = model.and_then(|m| st.routing.proxy_model(provider_for_proxy, &m)) {
                bridge_ctx.model_override = Some(m);
            }
        }
    }
    // Surface the routing decision in the dev console so you can see at a
    // glance which provider/proxy got chosen for this turn and what's about
    // to land in the bridge. Pairs with the per-bridge `…bridge spawn` log.
    tracing::info!(
        target: "fleetify::routing::dispatch",
        session = %sid,
        flow = "chat-turn",
        agent = ?resolution.agent,
        model = %resolution.model,
        decision_id = ?resolution.decision_id,
        provider = ?provider_for_proxy,
        base_url_override = ?bridge_ctx.base_url_override,
        proxy_header_count = bridge_ctx.extra_headers.len(),
        "routing decision applied to bridge context"
    );
    (bridge_ctx, login_account_id)
}
