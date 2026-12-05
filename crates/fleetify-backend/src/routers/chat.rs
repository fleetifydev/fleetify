//! The chat route: the WebSocket that carries every session's chat
//! (`chat_conn`). The turns it starts run in `crate::engine`.

use axum::routing::get;
use axum::Router;

use crate::routers::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/ws/sessions", get(super::chat_conn::ws_entry))
}
