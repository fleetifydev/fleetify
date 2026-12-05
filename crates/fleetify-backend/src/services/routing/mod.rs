//! Routing module — `DecisionRouter` and `ProxyGateway` traits + shared core types.
//! Spec: docs/superpowers/specs/2026-05-22-provider-router-design.md

pub mod decision;
pub mod orchestrator;
pub mod persist;
pub mod proxy;
pub mod routing_models;
pub mod setup;
pub mod traits;
pub mod vendor;

pub use orchestrator::{RouteOutcome, RoutingOrchestrator};
pub use traits::{
    AgentCandidate, AgentKind, ComplexityHint, DecisionRouter, DecisionSource, Message,
    ProviderKind, ProxyGateway, RouterDecision, RouterError, RoutingTask, TaskFlow, WorkspaceHints,
};
