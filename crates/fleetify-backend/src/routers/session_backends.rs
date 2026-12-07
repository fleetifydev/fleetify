//! `GET /api/session-backends`: each installed session backend with its
//! status and its sessions ([`crate::session_backends`]), which the renderer
//! lists read-only. An empty list in this repository's build.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use crate::auth::AuthUser;
use crate::routers::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/session-backends", get(list))
}

async fn list(State(st): State<AppState>, AuthUser(_user): AuthUser) -> Json<Value> {
    Json(st.session_backends.listing().await)
}
