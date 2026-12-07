//! Building the orchestrator, and reading its live state.

use std::sync::Arc;

use parking_lot::RwLock;

use super::{RegisteredRouter, RegisteredRouting, RoutingOrchestrator, RoutingStatus};
use crate::services::routing::decision::registry::DecisionRouterRegistry;
use crate::services::routing::proxy::registry::ProxyGatewayRegistry;
use crate::services::routing::traits::{ProviderKind, ProxyGateway};

impl RoutingOrchestrator {
    pub fn new(
        decision: Arc<RwLock<DecisionRouterRegistry>>,
        proxy: Arc<RwLock<ProxyGatewayRegistry>>,
        enabled: bool,
    ) -> Self {
        Self {
            decision,
            proxy,
            enabled: Arc::new(RwLock::new(enabled)),
            timeout_ms: 2000,
            credentials: Arc::default(),
        }
    }

    /// Master "intelligent routing" toggle. When off, callers should bypass
    /// `route()` and use the user's manual selection. This struct doesn't
    /// enforce the toggle inside `route()` — callers (chat / dispatch) check
    /// `enabled()` first.
    pub fn enabled(&self) -> bool {
        *self.enabled.read()
    }

    /// The model id the active gateway wants for `model` on `provider`, when
    /// it names models its own way; `None` keeps the model as it is.
    pub fn proxy_model(&self, provider: ProviderKind, model: &str) -> Option<String> {
        let g: Arc<dyn ProxyGateway> = self.proxy.read().active();
        g.base_url(provider)?;
        g.model_id(provider, model)
    }

    /// The key and base URL the connected router `id` was set up with.
    pub fn credential(&self, id: &str) -> Option<(String, Option<String>)> {
        self.credentials.read().get(id).cloned()
    }
    pub fn set_enabled(&self, v: bool) {
        *self.enabled.write() = v;
    }

    /// Snapshot the live state: master toggle + active decision router +
    /// active proxy gateway. Locks are taken briefly and released before
    /// returning — never hold them across an await.
    pub fn status(&self) -> RoutingStatus {
        let (decision_id, decision_name) = {
            let reg = self.decision.read();
            let a = reg.active();
            (a.id().to_string(), a.display_name().to_string())
        };
        let (proxy_id, proxy_name) = {
            let reg = self.proxy.read();
            let a = reg.active();
            (a.id().to_string(), a.display_name().to_string())
        };
        RoutingStatus {
            enabled: self.enabled(),
            decision_id,
            decision_name,
            proxy_id,
            proxy_name,
        }
    }

    /// Every router the registries hold, with the active one of each
    /// flagged. The locks are taken briefly, one at a time.
    pub fn registered(&self) -> RegisteredRouting {
        fn rows(list: Vec<(String, String)>, active: &str) -> Vec<RegisteredRouter> {
            let mut rows: Vec<RegisteredRouter> = list
                .into_iter()
                .map(|(id, display_name)| RegisteredRouter {
                    active: id == active,
                    id,
                    display_name,
                })
                .collect();
            rows.sort_by(|a, b| a.id.cmp(&b.id));
            rows
        }
        let decision_routers = {
            let reg = self.decision.read();
            rows(reg.list(), reg.active().id())
        };
        let proxy_gateways = {
            let reg = self.proxy.read();
            rows(reg.list(), reg.active().id())
        };
        RegisteredRouting {
            enabled: self.enabled(),
            decision_routers,
            proxy_gateways,
        }
    }
}
