//! Public entry point for routing. Holds the decision + proxy registries,
//! a master enabled flag, and a 2-second timeout for the primary decision
//! router. On timeout / error, transparently falls back to built-in.

use std::sync::Arc;

use parking_lot::RwLock;

use crate::services::routing::decision::registry::DecisionRouterRegistry;
use crate::services::routing::proxy::registry::ProxyGatewayRegistry;
use crate::services::routing::traits::{DecisionRouter, ProxyGateway, RouterDecision};

pub struct RoutingOrchestrator {
    pub(crate) decision: Arc<RwLock<DecisionRouterRegistry>>,
    proxy: Arc<RwLock<ProxyGatewayRegistry>>,
    enabled: Arc<RwLock<bool>>,
    timeout_ms: u64,
    /// The keys (and base URLs) of the connected routers, from the last
    /// setup, for Auto routing to call them in its own way.
    credentials: Arc<RwLock<Credentials>>,
}

/// A connected router's key and base URL, by its id.
type Credentials = std::collections::HashMap<String, (String, Option<String>)>;

impl RoutingOrchestrator {
    /// The registry of decision routers, for code outside this crate that
    /// registers or activates one.
    pub fn decision_registry(&self) -> &Arc<RwLock<DecisionRouterRegistry>> {
        &self.decision
    }

    /// Convenience constructor for tests / app-entry-point fallback paths:
    /// builds an orchestrator with the basic fallback decision router (it
    /// keeps the session's agent and names no model) + DirectGateway.
    /// `enabled` flag is the initial master toggle.
    pub fn with_empty_defaults(enabled: bool) -> Arc<Self> {
        use crate::intelligence::PassthroughRouter;
        use crate::services::routing::proxy::direct::DirectGateway;

        let builtin: Arc<dyn DecisionRouter> = Arc::new(PassthroughRouter);
        let dr = Arc::new(RwLock::new(DecisionRouterRegistry::new(builtin)));
        let direct: Arc<dyn ProxyGateway> = Arc::new(DirectGateway);
        let pr = Arc::new(RwLock::new(ProxyGatewayRegistry::new(direct)));
        Arc::new(Self::new(dr, pr, enabled))
    }
}

pub struct RouteOutcome {
    pub decision: RouterDecision,
    pub latency_ms: u64,
    pub fallback_used: bool,
    pub primary_router_id: Option<String>,
}

/// Read-only snapshot of the orchestrator's live configuration, for the
/// `/api/routing/summary` endpoint. Owned Strings (not &'static str)
/// because the snapshot outlives the registry read-locks.
#[derive(Debug, Clone)]
pub struct RoutingStatus {
    pub enabled: bool,
    pub decision_id: String,
    pub decision_name: String,
    pub proxy_id: String,
    pub proxy_name: String,
}

/// A router the orchestrator holds, as `/api/internal/routing/registered`
/// lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RegisteredRouter {
    pub id: String,
    pub display_name: String,
    /// Whether it is the registry's active one.
    pub active: bool,
}

/// The decision routers and proxy gateways the orchestrator has registered
/// right now: the always-present defaults, and each connected router whose
/// key resolved. Sorted by id.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RegisteredRouting {
    /// The master routing toggle.
    pub enabled: bool,
    pub decision_routers: Vec<RegisteredRouter>,
    pub proxy_gateways: Vec<RegisteredRouter>,
}

mod proxy;
mod registry;
mod reload;
mod route;
mod state;

#[cfg(test)]
mod tests;
