//! Registering, activating and health-checking routers after construction.

use std::sync::Arc;

use super::RoutingOrchestrator;
use crate::services::routing::traits::{DecisionRouter, ProxyGateway};

impl RoutingOrchestrator {
    /// Register an external decision router after construction. Used by
    /// the startup hydration path (Task 20) to plug in Not Diamond / Weave
    /// once their credentials are resolved on the Tauri side. Registering
    /// the builtin id is a no-op (the registry refuses to overwrite it).
    pub fn register_decision(&self, r: Arc<dyn DecisionRouter>) {
        self.decision.write().register(r);
    }

    /// Register an external proxy gateway after construction. Mirrors
    /// `register_decision` for the proxy side (Weave / LiteLLM).
    pub fn register_proxy(&self, g: Arc<dyn ProxyGateway>) {
        self.proxy.write().register(g);
    }

    /// Set the active decision router by id. Errors if `id` isn't
    /// registered. Used by startup hydration after `register_decision`.
    pub fn set_active_decision(&self, id: &str) -> Result<(), String> {
        self.decision.write().set_active(id)
    }

    /// Set the active proxy gateway by id. Errors if `id` isn't
    /// registered. Used by startup hydration after `register_proxy`.
    pub fn set_active_proxy(&self, id: &str) -> Result<(), String> {
        self.proxy.write().set_active(id)
    }

    /// Look up a router (decision OR proxy) by id and call its health_check.
    /// Used by the `test_router` IPC command (Task 20 wiring).
    pub async fn test_router(&self, id: &str) -> Result<bool, String> {
        let dec = self.decision.read().routers.get(id).cloned();
        if let Some(d) = dec {
            return d
                .health_check()
                .await
                .map(|_| true)
                .map_err(|e| e.to_string());
        }
        let prx = self.proxy.read().gateways.get(id).cloned();
        if let Some(p) = prx {
            return p
                .health_check()
                .await
                .map(|_| true)
                .map_err(|e| e.to_string());
        }
        Err(format!("router {id} not found"))
    }
}
