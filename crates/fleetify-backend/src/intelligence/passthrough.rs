//! The fallback decision router of the basic build: it decides nothing.
//! The turn runs on the agent it was going to run on, with that agent's
//! default model.

use async_trait::async_trait;

use crate::services::routing::traits::{
    AgentCandidate, DecisionRouter, DecisionSource, RouterDecision, RouterError, RoutingTask,
};

/// A [`DecisionRouter`] that keeps the session's agent and names no model.
/// It has the built-in router's id, the one settings store for "no router
/// of the user's".
#[derive(Debug, Clone, Copy, Default)]
pub struct PassthroughRouter;

#[async_trait]
impl DecisionRouter for PassthroughRouter {
    fn id(&self) -> &'static str {
        "builtin"
    }

    fn display_name(&self) -> &'static str {
        "Built-in"
    }

    async fn health_check(&self) -> Result<(), RouterError> {
        Ok(())
    }

    /// The first candidate, else the first allowed agent, with no model.
    async fn recommend(
        &self,
        task: &RoutingTask,
        candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        let agent = candidates
            .first()
            .map(|c| c.agent)
            .or_else(|| task.allowed_agents.first().copied())
            .ok_or_else(|| RouterError::Internal("no allowed agents and no candidates".into()))?;
        Ok(RouterDecision {
            agent,
            model: String::new(),
            rationale: "builtin: the session's agent, its default model".into(),
            source: DecisionSource::BuiltIn,
            fallback_chain: vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::routing::traits::{AgentKind, TaskFlow, WorkspaceHints};

    fn task(allowed: Vec<AgentKind>) -> RoutingTask {
        RoutingTask {
            flow: TaskFlow::Chat {
                session_id: "s".into(),
            },
            user_prompt: "refactor the parser".into(),
            conversation_history: None,
            workspace_context: WorkspaceHints::default(),
            user_hint: None,
            allowed_agents: allowed,
            budget_remaining: None,
        }
    }

    #[tokio::test]
    async fn it_keeps_the_agent_and_names_no_model() {
        let d = PassthroughRouter
            .recommend(&task(vec![AgentKind::Codex]), &[])
            .await
            .unwrap();
        assert_eq!(d.agent, AgentKind::Codex);
        assert_eq!(d.model, "");
        assert_eq!(d.source, DecisionSource::BuiltIn);

        let candidate = AgentCandidate {
            agent: AgentKind::OpenAI,
            tiers: vec!["gpt-5".into()],
        };
        let d = PassthroughRouter
            .recommend(&task(vec![AgentKind::Codex]), &[candidate])
            .await
            .unwrap();
        assert_eq!(d.agent, AgentKind::OpenAI);
        assert_eq!(d.model, "");
    }

    #[tokio::test]
    async fn without_an_agent_it_is_an_error() {
        assert!(PassthroughRouter
            .recommend(&task(vec![]), &[])
            .await
            .is_err());
    }
}
