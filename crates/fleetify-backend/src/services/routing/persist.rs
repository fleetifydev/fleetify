//! Tiny SQLite helpers for persisting routing decisions and pinning
//! sessions to a chosen (agent, model). Lives next to the orchestrator
//! so call sites don't pull a routing-specific writer out of the generic
//! `db.rs` namespace.
//!
//! Also exports [`resolve_routing_for_turn`] — the per-turn helper the
//! chat WebSocket handler invokes to fold the three branches (pinned /
//! disabled / routed) into a single `RoutingResolution`.
//!
//! Split by what each part does: `store` keeps the rows and the pins,
//! `resolve_turn` and `resolve_dispatch` resolve a turn and a dispatched
//! task.

mod resolve_dispatch;
mod resolve_turn;
mod store;

pub use resolve_dispatch::resolve_routing_for_dispatch;
pub use resolve_turn::{provider_kind_for, resolve_routing_for_turn, RoutingResolution};
pub use store::decision_source_to_str;
pub use store::{
    agent_kind_to_str, insert_routing_decision, load_session_pin, load_session_routing,
    pin_session, str_to_agent_kind, SessionPin, SessionRoutingInfo,
};

#[cfg(test)]
mod tests;
