//! Which optional features this build of the backend carries.
//!
//! The renderer asks once (`GET /api/features`) and hides what is absent:
//! the Fleet hub shows a note instead, the prompt enhancer's button, the
//! built-in personas and the "Auto" model choice go. [`server_features`] is
//! the single place that answers: from the build's intelligence, and for the
//! session backends from their registry; nothing else decides it.

use serde::Serialize;

use crate::intelligence::{Features, FleetIntelligence};
use crate::session_backends::SessionBackends;

/// The optional features, each `true` when this build carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ServerFeatures {
    /// The Fleet chat and its orchestration (the hub, Ask Fleet, plans).
    pub fleet: bool,
    /// Several agents working on one request together.
    pub missions: bool,
    /// The "Auto" model choice: the backend picks agent and model per turn.
    pub auto_routing: bool,
    /// Rewriting a draft prompt to be clearer.
    pub prompt_enhancer: bool,
    /// The ready-made agent roles of the new-agent dialog.
    pub personas: bool,
    /// Image and video generation (also gated by the renderer's own flag).
    pub studio: bool,
    /// Sessions of other backends, listed and shown read-only
    /// ([`crate::session_backends`]). Left out of the answer when off, so a
    /// build without any answers as it always has; the renderer counts it
    /// off unless the answer says `true`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub session_backends: bool,
}

impl ServerFeatures {
    /// Every feature present.
    pub const ALL: ServerFeatures = ServerFeatures {
        fleet: true,
        missions: true,
        auto_routing: true,
        prompt_enhancer: true,
        personas: true,
        studio: true,
        session_backends: true,
    };
}

impl From<Features> for ServerFeatures {
    fn from(f: Features) -> Self {
        ServerFeatures {
            fleet: f.fleet,
            missions: f.missions,
            auto_routing: f.auto_routing,
            prompt_enhancer: f.prompt_enhancer,
            personas: f.personas,
            studio: f.studio,
            // Not the intelligence's to decide: see `server_features`.
            session_backends: false,
        }
    }
}

/// The features this build carries: those of its `intelligence`, and the
/// session backends when at least one is installed.
pub fn server_features(
    intelligence: &dyn FleetIntelligence,
    session_backends: &SessionBackends,
) -> ServerFeatures {
    ServerFeatures {
        session_backends: !session_backends.is_empty(),
        ..ServerFeatures::from(intelligence.features())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_names_are_the_renderers() {
        let v = serde_json::to_value(ServerFeatures::ALL).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "auto_routing",
                "fleet",
                "missions",
                "personas",
                "prompt_enhancer",
                "studio"
            ]
        );
    }
}
