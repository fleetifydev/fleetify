//! The routing orchestrator a start builds, hydrated with the external
//! routers the shell set up.

use std::sync::Arc;

use crate::intelligence::FleetIntelligence;
use crate::services;
use crate::services::routing::setup::RoutingSetup;
use crate::services::routing::RoutingOrchestrator;

/// The orchestrator with its always-present defaults (the fallback decision
/// router of `intelligence`, and the direct gateway), and the routers in
/// `routing_setup` registered and activated.
pub(super) fn orchestrator(
    routing_setup: RoutingSetup,
    intelligence: &dyn FleetIntelligence,
) -> Arc<RoutingOrchestrator> {
    use parking_lot::RwLock;
    use services::routing::decision::registry::DecisionRouterRegistry;
    use services::routing::proxy::direct::DirectGateway;
    use services::routing::proxy::registry::ProxyGatewayRegistry;
    use services::routing::traits::{DecisionRouter, ProxyGateway};
    use services::routing::RoutingOrchestrator;

    let builtin: Arc<dyn DecisionRouter> = intelligence.fallback_router();
    let dr = Arc::new(RwLock::new(DecisionRouterRegistry::new(builtin)));
    let direct: Arc<dyn ProxyGateway> = Arc::new(DirectGateway);
    let pr = Arc::new(RwLock::new(ProxyGatewayRegistry::new(direct)));
    let orch = Arc::new(RoutingOrchestrator::new(dr, pr, false));

    // Hydrate external routers from the supplied setup. Walk the
    // resolved-credentials map, register the right router type per
    // known id, then apply the saved active selections + master
    // toggle. Unknown ids are logged + skipped so a stale config
    // entry can't brick the backend.
    {
        use services::routing::decision::notdiamond::NotDiamondRouter;
        use services::routing::decision::weave::{WeaveDecisionRouter, DEFAULT_MANAGED_URL};
        use services::routing::proxy::litellm::LiteLLMGateway;
        use services::routing::proxy::weave::WeaveProxyGateway;

        for (id, cred) in routing_setup.resolved.iter() {
            match id.as_str() {
                "notdiamond" => {
                    let r = NotDiamondRouter::new(cred.api_key.clone());
                    orch.register_decision(Arc::new(r));
                }
                "weave" => {
                    let base = cred
                        .base_url
                        .clone()
                        .unwrap_or_else(|| DEFAULT_MANAGED_URL.to_string());
                    let dec =
                        WeaveDecisionRouter::with_base_url(cred.api_key.clone(), base.clone());
                    let prx = WeaveProxyGateway::new(cred.api_key.clone(), base);
                    orch.register_decision(Arc::new(dec));
                    orch.register_proxy(Arc::new(prx));
                }
                "litellm" => {
                    let base = cred
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "http://localhost:4000".to_string());
                    let prx = LiteLLMGateway::new(cred.api_key.clone(), base);
                    orch.register_proxy(Arc::new(prx));
                }
                other => {
                    tracing::warn!(
                        target: "fleet-backend",
                        router_id = %other,
                        "routing: unknown router id in setup; skipping"
                    );
                }
            }
        }

        // Apply saved active selections — log+ignore failures so a
        // disconnected router that's still pinned in config falls
        // back to builtin / none-proxy via the registry's `active()`
        // accessor (which defensively returns the immortal default
        // when the saved active id is unregistered).
        if !routing_setup.active_decision_router.is_empty()
            && routing_setup.active_decision_router != "builtin"
        {
            if let Err(e) = orch.set_active_decision(&routing_setup.active_decision_router) {
                tracing::warn!(
                    target: "fleet-backend",
                    router_id = %routing_setup.active_decision_router,
                    error = %e,
                    "routing: saved active decision router not registered; using builtin"
                );
            }
        }
        if !routing_setup.active_proxy_gateway.is_empty()
            && routing_setup.active_proxy_gateway != "none-proxy"
        {
            if let Err(e) = orch.set_active_proxy(&routing_setup.active_proxy_gateway) {
                tracing::warn!(
                    target: "fleet-backend",
                    gateway_id = %routing_setup.active_proxy_gateway,
                    error = %e,
                    "routing: saved active proxy gateway not registered; using none-proxy"
                );
            }
        }

        orch.set_enabled(routing_setup.enabled);
        tracing::info!(
            target: "fleet-backend",
            enabled = routing_setup.enabled,
            resolved = routing_setup.resolved.len(),
            active_decision = %routing_setup.active_decision_router,
            active_proxy = %routing_setup.active_proxy_gateway,
            "routing: orchestrator hydrated"
        );
    }

    orch
}
