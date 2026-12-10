//! The build without Fleet's logic: every answer is the trait's default.
//! Fleet has no prompt, a turn's answer asks for nothing, tasks go out as
//! they were written, nothing is remembered or recalled, Auto runs the
//! default agent with its default model, there is no enhancer and no
//! built-in persona, and a message to Fleet goes as it was typed, whatever
//! the renderer sends beside it (`FleetTurn`).

use super::FleetIntelligence;

/// [`FleetIntelligence`] without Fleet's logic.
#[derive(Debug, Clone, Copy, Default)]
pub struct BasicIntelligence;

impl FleetIntelligence for BasicIntelligence {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intelligence::Features;

    #[test]
    fn the_basic_build_has_none_of_fleets_features() {
        assert_eq!(BasicIntelligence.features(), Features::default());
        assert!(BasicIntelligence.personas().is_empty());
        assert!(BasicIntelligence.fleet_subagents().is_none());
        assert_eq!(BasicIntelligence.fallback_router().id(), "builtin");
    }

    #[test]
    fn the_basic_build_offers_the_renderer_nothing_of_fleets() {
        use crate::services::features::server_features;
        let f = server_features(&BasicIntelligence);
        assert!(!f.fleet && !f.missions && !f.auto_routing);
        assert!(!f.prompt_enhancer && !f.personas && !f.studio);
        assert_eq!(BasicIntelligence.persona_cards(), serde_json::json!([]));
        assert_eq!(BasicIntelligence.rewrite_turn("fix it"), "fix it");
        let turn = serde_json::json!({"auto_mode": true, "roster": []});
        assert_eq!(BasicIntelligence.fleet_turn_text("hi", &turn), None);
    }
}
