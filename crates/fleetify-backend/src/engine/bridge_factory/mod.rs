//! Building the agent's bridge for a session's turn, and the system prompt
//! it starts with.

use super::*;

mod dispatched_turn;
mod user_turn;

pub(super) use dispatched_turn::dispatched_turn_bridge;
pub(super) use user_turn::user_turn_bridge;

/// Why a session's bridge could not be built: the error the turn's windows
/// are sent and the reason its end records.
pub(super) struct BridgeRefusal {
    pub(super) error: String,
    pub(super) reason: String,
}

/// Fleet's orchestrator prompt for the Fleet session; `None` for any other.
pub async fn fleet_prompt(st: &AppState, session: &Session) -> Option<String> {
    if !session.is_fleet() {
        return None;
    }
    // A build without one gives none.
    Some(st.intelligence.fleet_prompt(st, session).await).filter(|p| !p.is_empty())
}

/// The prompt a session's bridge starts with: Fleet's orchestrator prompt for
/// the Fleet session, otherwise its template's prompt, if it has one.
pub async fn system_prompt_for(st: &AppState, session: &Session) -> Option<String> {
    if session.is_fleet() {
        return fleet_prompt(st, session).await;
    }
    crate::services::templates::resolve(session.agent_template.as_deref())
        .map(|tpl| tpl.system_prompt.to_string())
}

#[cfg(test)]
mod tests;
