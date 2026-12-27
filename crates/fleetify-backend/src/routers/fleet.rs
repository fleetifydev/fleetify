//! `/api/fleet/*`: the user's FLEET.md rules and the permission mode of
//! the agents Fleet starts. The rest of Fleet's hub comes with the build's
//! intelligence (`FleetIntelligence::routes`).

use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::{ApiError, AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/fleet/rules", get(get_rules).put(set_rules))
        .route("/fleet/agent-mode", get(get_agent_mode).put(set_agent_mode))
}

/// `GET /api/fleet/agent-mode` — how the agents Fleet starts run:
/// `{ "mode": "ask" | "full" }` (`fleet_agent_mode`).
async fn get_agent_mode(AuthUser(_user): AuthUser) -> Json<Value> {
    Json(json!({ "mode": crate::services::fleet_agent_mode::get() }))
}

#[derive(Deserialize)]
struct AgentModeBody {
    mode: crate::services::fleet_agent_mode::AgentMode,
}

/// `PUT /api/fleet/agent-mode` — the user picks how the agents Fleet starts
/// run. Kept beside FLEET.md; Fleet's next spawn uses it.
async fn set_agent_mode(
    AuthUser(_user): AuthUser,
    Json(b): Json<AgentModeBody>,
) -> Result<Json<Value>, ApiError> {
    crate::services::fleet_agent_mode::set(&fleetify_core::fleetify_home(), b.mode)
        .map_err(|e| ApiError::Internal(format!("could not keep the agent mode: {e}")))?;
    Ok(Json(json!({ "mode": b.mode })))
}

/// `GET /api/fleet/rules` — the current FLEET.md text (empty when absent).
/// `unreadable` says that the file is there but can't be read, so an editor
/// doesn't take it for an empty one and save over it.
async fn get_rules() -> Json<Value> {
    let read = crate::services::fleet_rules::read(&fleetify_core::fleetify_home());
    if let Err(error) = &read {
        tracing::warn!(%error, "FLEET.md can't be read");
    }
    let unreadable = read.is_err();
    Json(json!({ "content": read.unwrap_or_default(), "unreadable": unreadable }))
}

#[derive(Deserialize, Default)]
struct RulesBody {
    #[serde(default)]
    content: String,
}

/// `PUT /api/fleet/rules` — persist FLEET.md (creating `~/.fleetify/` if
/// needed); empty/whitespace content deletes the file (delete-on-empty).
async fn set_rules(Json(b): Json<RulesBody>) -> Result<Json<Value>, ApiError> {
    crate::services::fleet_rules::save(&fleetify_core::fleetify_home(), &b.content)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "content": b.content })))
}
