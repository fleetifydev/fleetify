//! The live reload from a freshly built routing setup.

use std::sync::Arc;

use super::RoutingOrchestrator;
use crate::services::routing::traits::{DecisionRouter, ProxyGateway};

/// The router ids a `RoutingSetup` builds from a connected router's key. A
/// reload replaces only these: a router the build registered itself has no
/// key in the setup, so the reload keeps it rather than drop it for good.
const FROM_SETUP: &[&str] = &[
    "notdiamond",
    "openrouter",
    "requesty",
    "vercel",
    "portkey",
    "cloudflare",
    "weave",
    "litellm",
];

impl RoutingOrchestrator {
    /// Live reload — wipes external registry entries and re-hydrates from
    /// a freshly-built `RoutingSetup`. Triggered by the Tauri IPC layer
    /// whenever the user connects / disconnects / activates a router so
    /// the change takes effect immediately, without an app restart.
    ///
    /// Built-in (decision) and None-Direct (proxy) survive the wipe — the
    /// registries refuse to unregister them, and `reset_to_setup` knows
    /// not to try. So does a router the build registered itself (any id
    /// outside `FROM_SETUP`): the setup can't rebuild it, and selecting it
    /// must still hold after the reload.
    pub fn reload_from_setup(&self, setup: crate::services::routing::setup::RoutingSetup) {
        use crate::services::routing::decision::notdiamond::NotDiamondRouter;
        use crate::services::routing::decision::probe::ProbeRouter;
        use crate::services::routing::decision::weave::WeaveDecisionRouter;
        use crate::services::routing::proxy::compat::CompatGateway;
        use crate::services::routing::proxy::litellm::LiteLLMGateway;
        use crate::services::routing::proxy::weave::WeaveProxyGateway;

        const DEFAULT_WEAVE_MANAGED: &str = "https://router.workweave.ai";
        const DEFAULT_LITELLM_LOCAL: &str = "http://localhost:4000";

        // Build the new external registries first (cheap), then swap inside
        // the locks so the registry is never half-populated mid-routing.
        let mut new_decisions: Vec<Arc<dyn DecisionRouter>> = Vec::new();
        let mut new_proxies: Vec<Arc<dyn ProxyGateway>> = Vec::new();

        for (id, cred) in setup.resolved.iter() {
            match id.as_str() {
                "notdiamond" => {
                    new_decisions.push(Arc::new(NotDiamondRouter::new(cred.api_key.clone())));
                }
                // Routers that route and run a call: a probe decides with
                // them, and they are gateways too.
                "openrouter" => {
                    new_decisions.push(Arc::new(ProbeRouter::openrouter(cred.api_key.clone())));
                    new_proxies.push(Arc::new(CompatGateway::openrouter(cred.api_key.clone())));
                }
                "requesty" => {
                    new_decisions.push(Arc::new(ProbeRouter::requesty(cred.api_key.clone())));
                    new_proxies.push(Arc::new(CompatGateway::requesty(cred.api_key.clone())));
                }
                "vercel" => {
                    new_proxies.push(Arc::new(CompatGateway::vercel(cred.api_key.clone())));
                }
                "portkey" => {
                    new_proxies.push(Arc::new(CompatGateway::portkey(cred.api_key.clone())));
                }
                "cloudflare" => match cred.base_url.as_deref().filter(|u| !u.trim().is_empty()) {
                    Some(url) => {
                        new_proxies.push(Arc::new(CompatGateway::cloudflare(
                            cred.api_key.clone(),
                            url,
                        )));
                    }
                    None => tracing::warn!(
                        target: "fleet-backend",
                        "routing reload: Cloudflare AI Gateway needs its gateway URL"
                    ),
                },
                "weave" => {
                    let url = cred
                        .base_url
                        .clone()
                        .unwrap_or_else(|| DEFAULT_WEAVE_MANAGED.into());
                    new_decisions.push(Arc::new(WeaveDecisionRouter::with_base_url(
                        cred.api_key.clone(),
                        url.clone(),
                    )));
                    new_proxies.push(Arc::new(WeaveProxyGateway::new(cred.api_key.clone(), url)));
                }
                "litellm" => {
                    let url = cred
                        .base_url
                        .clone()
                        .unwrap_or_else(|| DEFAULT_LITELLM_LOCAL.into());
                    // Its auto router decides too.
                    new_decisions.push(Arc::new(ProbeRouter::litellm(cred.api_key.clone(), &url)));
                    new_proxies.push(Arc::new(LiteLLMGateway::new(cred.api_key.clone(), url)));
                }
                other => {
                    tracing::warn!(target: "fleet-backend", "routing reload: unknown router id {other}");
                }
            }
        }

        // Wipe + re-register decision side. We collect ids first so the
        // borrow checker doesn't choke on `unregister` mutating the map
        // while we iterate it.
        {
            let mut dr = self.decision.write();
            let ids_to_drop: Vec<String> = dr
                .list()
                .into_iter()
                .filter_map(|(id, _name)| FROM_SETUP.contains(&id.as_str()).then_some(id))
                .collect();
            for id in ids_to_drop {
                dr.unregister(&id);
            }
            for r in new_decisions {
                dr.register(r);
            }
            if let Err(e) = dr.set_active(&setup.active_decision_router) {
                tracing::warn!(
                    target: "fleet-backend",
                    "routing reload: set_active_decision({}) failed: {e}; falling back to builtin",
                    setup.active_decision_router
                );
                let _ = dr.set_active("builtin");
            }
        }

        // Same for the proxy side, preserving none-proxy.
        {
            let mut pr = self.proxy.write();
            let ids_to_drop: Vec<String> = pr
                .list()
                .into_iter()
                .filter_map(|(id, _name)| FROM_SETUP.contains(&id.as_str()).then_some(id))
                .collect();
            for id in ids_to_drop {
                pr.unregister(&id);
            }
            for g in new_proxies {
                pr.register(g);
            }
            if let Err(e) = pr.set_active(&setup.active_proxy_gateway) {
                tracing::warn!(
                    target: "fleet-backend",
                    "routing reload: set_active_proxy({}) failed: {e}; falling back to none-proxy",
                    setup.active_proxy_gateway
                );
                let _ = pr.set_active("none-proxy");
            }
        }

        *self.credentials.write() = setup
            .resolved
            .iter()
            .map(|(id, cred)| (id.clone(), (cred.api_key.clone(), cred.base_url.clone())))
            .collect();
        self.set_enabled(setup.enabled);

        tracing::info!(
            target: "fleet-backend",
            enabled = setup.enabled,
            resolved = setup.resolved.len(),
            active_decision = %setup.active_decision_router,
            active_proxy = %setup.active_proxy_gateway,
            "routing: orchestrator reloaded"
        );
    }
}
