//! `/api/features` and `/api/personas`: what this build offers the renderer.
//!
//! `/features` answers which optional features are present
//! ([`server_features`], from the build's intelligence); the renderer hides
//! the rest. `/personas` lists the ready-made roles of the new-agent dialog
//! (names, icons, starting model), empty when the build has none. Read-only, like the other catalog routes.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::routers::AppState;
use crate::services::features::{server_features, ServerFeatures};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/features", get(features))
        .route("/personas", get(personas))
}

async fn features(State(st): State<AppState>) -> Json<ServerFeatures> {
    Json(server_features(&*st.intelligence))
}

async fn personas(State(st): State<AppState>) -> Json<Value> {
    if !server_features(&*st.intelligence).personas {
        return Json(json!([]));
    }
    Json(st.intelligence.persona_cards())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn get_json(path: &str) -> Value {
        let state = crate::test_support::app_state().await;
        let res = router()
            .with_state(state)
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn the_basic_build_lists_every_feature_as_absent() {
        let v = get_json("/features").await;
        assert_eq!(
            v,
            json!({
                "fleet": false,
                "missions": false,
                "auto_routing": false,
                "prompt_enhancer": false,
                "personas": false,
                "studio": false,
            })
        );
    }

    #[tokio::test]
    async fn the_basic_build_lists_no_persona() {
        assert_eq!(get_json("/personas").await, json!([]));
    }
}
