//! Decision Routers — Layer 2 of the two-layer router. Pluggable: the
//! build's fallback router (always available, offline, registered as
//! `builtin`), notdiamond (Task 11), weave (Task 12), inworld (v1.1).

pub mod notdiamond;
pub mod probe;
pub mod registry;
pub mod weave;
