use super::*;
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::intelligence::PassthroughRouter;
use crate::services::routing::proxy::direct::DirectGateway;
use crate::services::routing::traits::{
    AgentCandidate, AgentKind, ProviderKind, RouterError, RoutingTask, TaskFlow, WorkspaceHints,
};
use std::time::Duration;

fn task(prompt: &str) -> RoutingTask {
    RoutingTask {
        flow: TaskFlow::Chat {
            session_id: "s".into(),
        },
        user_prompt: prompt.into(),
        conversation_history: None,
        workspace_context: WorkspaceHints::default(),
        user_hint: None,
        allowed_agents: vec![AgentKind::Claude],
        budget_remaining: None,
    }
}

fn make_orch() -> RoutingOrchestrator {
    let builtin: Arc<dyn DecisionRouter> = Arc::new(PassthroughRouter);
    let dr = Arc::new(RwLock::new(DecisionRouterRegistry::new(builtin)));
    let direct: Arc<dyn ProxyGateway> = Arc::new(DirectGateway);
    let pr = Arc::new(RwLock::new(ProxyGatewayRegistry::new(direct)));
    RoutingOrchestrator::new(dr, pr, true)
}

#[tokio::test]
async fn builtin_path_no_fallback() {
    let orch = make_orch();
    let out = orch.route(&task("Refactor"), &[]).await;
    assert!(!out.fallback_used);
    assert!(out.primary_router_id.is_none());
    assert_eq!(out.decision.agent, AgentKind::Claude);
}

#[tokio::test]
async fn enabled_toggle_round_trip() {
    let orch = make_orch();
    assert!(orch.enabled());
    orch.set_enabled(false);
    assert!(!orch.enabled());
    orch.set_enabled(true);
    assert!(orch.enabled());
}

#[tokio::test]
async fn proxy_for_direct_returns_none() {
    let orch = make_orch();
    assert!(orch.proxy_for(ProviderKind::Anthropic).is_none());
    assert!(orch.proxy_for(ProviderKind::OpenAI).is_none());
}

// --- Mock decision router that errors / times out, to exercise fallback paths ---
struct ErroringRouter;
#[async_trait]
impl DecisionRouter for ErroringRouter {
    fn id(&self) -> &'static str {
        "erroring"
    }
    fn display_name(&self) -> &'static str {
        "Erroring Mock"
    }
    async fn health_check(&self) -> Result<(), RouterError> {
        Err(RouterError::Auth)
    }
    async fn recommend(
        &self,
        _task: &RoutingTask,
        _candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        Err(RouterError::Upstream("500".into()))
    }
}

#[tokio::test]
async fn falls_back_to_builtin_on_primary_error() {
    let orch = make_orch();
    // Register and activate the erroring router.
    {
        let mut reg = orch.decision.write();
        reg.register(Arc::new(ErroringRouter));
        reg.set_active("erroring").unwrap();
    }
    let out = orch.route(&task("hi"), &[]).await;
    assert!(out.fallback_used);
    assert_eq!(out.primary_router_id.as_deref(), Some("erroring"));
    assert_eq!(out.decision.agent, AgentKind::Claude); // built-in decided
}

// Slow router that holds the call open past the 2s timeout.
struct SlowRouter {
    calls: AtomicUsize,
}
#[async_trait]
impl DecisionRouter for SlowRouter {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn display_name(&self) -> &'static str {
        "Slow Mock"
    }
    async fn health_check(&self) -> Result<(), RouterError> {
        Ok(())
    }
    async fn recommend(
        &self,
        _task: &RoutingTask,
        _candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(5)).await;
        Err(RouterError::Internal("should have timed out".into()))
    }
}

#[tokio::test(start_paused = true)]
async fn falls_back_on_timeout() {
    let orch = make_orch();
    let slow = Arc::new(SlowRouter {
        calls: AtomicUsize::new(0),
    });
    {
        let mut reg = orch.decision.write();
        reg.register(slow.clone());
        reg.set_active("slow").unwrap();
    }
    let out = orch.route(&task("hi"), &[]).await;
    assert!(out.fallback_used);
    assert_eq!(out.primary_router_id.as_deref(), Some("slow"));
    assert!(slow.calls.load(Ordering::SeqCst) >= 1);
}

#[tokio::test]
async fn test_router_unknown_id() {
    let orch = make_orch();
    assert!(orch.test_router("nonexistent").await.is_err());
}

#[tokio::test]
async fn test_router_builtin_ok() {
    let orch = make_orch();
    assert_eq!(orch.test_router("builtin").await.ok(), Some(true));
}

#[tokio::test]
async fn test_router_direct_ok() {
    let orch = make_orch();
    assert_eq!(orch.test_router("none-proxy").await.ok(), Some(true));
}

#[tokio::test]
async fn external_router_register_and_activate() {
    use crate::services::routing::decision::notdiamond::NotDiamondRouter;
    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let r = Arc::new(NotDiamondRouter::new("test-key".into()));
    orch.register_decision(r);
    assert!(orch.set_active_decision("notdiamond").is_ok());
    assert!(orch.set_active_decision("does-not-exist-router").is_err());
}

#[tokio::test]
async fn external_proxy_register_and_activate() {
    use crate::services::routing::proxy::litellm::LiteLLMGateway;
    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let g = Arc::new(LiteLLMGateway::new(
        "test-key".into(),
        "http://localhost:4000".into(),
    ));
    orch.register_proxy(g);
    assert!(orch.set_active_proxy("litellm").is_ok());
    assert!(orch.set_active_proxy("does-not-exist-proxy").is_err());
}

#[tokio::test]
async fn reload_from_setup_swaps_external_routers_and_active_selection() {
    use crate::services::routing::setup::{ResolvedRouterCredential, RoutingSetup};
    use std::collections::HashMap;

    let orch = RoutingOrchestrator::with_empty_defaults(false);

    // Start clean: only builtin + none-proxy.
    assert_eq!(orch.decision.read().list().len(), 1);
    assert_eq!(orch.proxy.read().list().len(), 1);

    // Reload with notdiamond registered + weave (decision + proxy) +
    // litellm proxy. Active selections + enabled flag flip too.
    let mut resolved = HashMap::new();
    resolved.insert(
        "notdiamond".into(),
        ResolvedRouterCredential {
            id: "notdiamond".into(),
            api_key: "k1".into(),
            base_url: None,
        },
    );
    resolved.insert(
        "weave".into(),
        ResolvedRouterCredential {
            id: "weave".into(),
            api_key: "k2".into(),
            base_url: Some("https://my-weave.example".into()),
        },
    );
    resolved.insert(
        "litellm".into(),
        ResolvedRouterCredential {
            id: "litellm".into(),
            api_key: "k3".into(),
            base_url: Some("http://localhost:4000".into()),
        },
    );
    let setup = RoutingSetup {
        enabled: true,
        active_decision_router: "notdiamond".into(),
        active_proxy_gateway: "weave".into(),
        resolved,
    };
    orch.reload_from_setup(setup);

    assert!(orch.enabled());
    let dr = orch.decision.read();
    // builtin + notdiamond + weave
    let dec_ids: std::collections::HashSet<String> =
        dr.list().into_iter().map(|(id, _)| id).collect();
    assert!(dec_ids.contains("builtin"));
    assert!(dec_ids.contains("notdiamond"));
    assert!(dec_ids.contains("weave"));
    assert_eq!(dr.active().id(), "notdiamond");
    drop(dr);

    let pr = orch.proxy.read();
    let prx_ids: std::collections::HashSet<String> =
        pr.list().into_iter().map(|(id, _)| id).collect();
    assert!(prx_ids.contains("none-proxy"));
    assert!(prx_ids.contains("weave"));
    assert!(prx_ids.contains("litellm"));
    assert_eq!(pr.active().id(), "weave");
    drop(pr);

    // Reload with empty setup → external routers wiped, active falls
    // back to defaults.
    orch.reload_from_setup(RoutingSetup::default());
    assert!(!orch.enabled());
    let dr = orch.decision.read();
    assert_eq!(dr.list().len(), 1, "only builtin should remain");
    assert_eq!(dr.active().id(), "builtin");
    drop(dr);
    let pr = orch.proxy.read();
    assert_eq!(pr.list().len(), 1, "only none-proxy should remain");
    assert_eq!(pr.active().id(), "none-proxy");
}

#[tokio::test]
async fn reload_with_invalid_active_falls_back_to_builtin() {
    use crate::services::routing::setup::RoutingSetup;
    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let setup = RoutingSetup {
        enabled: true,
        active_decision_router: "ghost-router".into(),
        active_proxy_gateway: "ghost-proxy".into(),
        resolved: Default::default(),
    };
    orch.reload_from_setup(setup);
    assert_eq!(orch.decision.read().active().id(), "builtin");
    assert_eq!(orch.proxy.read().active().id(), "none-proxy");
}

#[test]
fn status_snapshots_enabled_and_active_ids() {
    let orch = RoutingOrchestrator::with_empty_defaults(false);
    let s = orch.status();
    assert!(!s.enabled);
    assert_eq!(s.decision_id, "builtin");
    assert_eq!(s.proxy_id, "none-proxy");
    assert!(!s.decision_name.is_empty());
    assert!(!s.proxy_name.is_empty());

    orch.set_enabled(true);
    assert!(orch.status().enabled);
}
