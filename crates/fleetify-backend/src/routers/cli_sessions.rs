//! The routes for the sessions that run in the user's terminals: the
//! Settings switch that shows them in Fleet, the mark a row gets when the
//! user first opens it, and whether a session is open outside Fleetify
//! right now.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::sessions::owned;
use crate::routers::{ApiError, AppState};
use crate::services::cli_sessions::guard::{self, ExternalInfo};
use crate::services::cli_sessions::{poller, reconcile};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/cli-sessions/settings",
            get(get_settings).put(put_settings),
        )
        .route("/sessions/{id}/viewed", post(viewed))
        .route("/sessions/{id}/external", get(external))
}

/// "Show sessions from terminals", as the routes send and take it.
#[derive(Deserialize)]
struct Settings {
    enabled: bool,
}

/// `GET /api/cli-sessions/settings`: whether the switch is on.
async fn get_settings(State(st): State<AppState>, AuthUser(_user): AuthUser) -> Json<Value> {
    Json(json!({"enabled": poller::enabled(&st.auth.pool).await}))
}

/// `PUT /api/cli-sessions/settings`: turn the switch on or off. It is the
/// app's, not one user's: there is one set of terminals. The poller reads it
/// on its next pass, so the rows follow within a few seconds.
async fn put_settings(
    State(st): State<AppState>,
    AuthUser(_user): AuthUser,
    Json(settings): Json<Settings>,
) -> Result<Json<Value>, ApiError> {
    poller::set_enabled(&st.auth.pool, settings.enabled).await?;
    Ok(Json(json!({"enabled": settings.enabled})))
}

/// `POST /api/sessions/{id}/viewed`: the user opened this row in the chat
/// view. Only the first time is recorded.
async fn viewed(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    reconcile::mark_viewed(&st.auth.pool, &id).await?;
    Ok(Json(json!({"ok": true})))
}

/// `GET /api/sessions/{id}/external`: how the row's session stands outside
/// Fleetify right now, from the check a send goes through. `open` is
/// `true` or `null` (it could not be checked) when a send would be refused,
/// and `false` when it would start a turn.
async fn external(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ExternalInfo>, ApiError> {
    let session = owned(&st, &id, &user.id).await?;
    let outcome = guard::check(&st.auth.pool, &session).await;
    Ok(Json(outcome.into_info()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthConfig, AuthState};
    use crate::models::user::User;
    use crate::session_manager::SessionManager;
    use std::sync::Arc;

    const ME: &str = "user-me";

    /// The state the handlers get, over a database of its own.
    async fn state() -> AppState {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        let cfg = Arc::new(AuthConfig::from_env());
        let jwks = crate::auth::default_jwks_cache(&cfg.jwks_url);
        AppState {
            auth: AuthState { pool, cfg, jwks },
            app_cfg: Arc::new(crate::config::AppConfig::load(None).expect("the built-in config")),
            sm: Box::leak(Box::new(SessionManager::for_tests())),
            internal_secret: Arc::new("test-secret".to_string()),
            routing: crate::services::routing::RoutingOrchestrator::with_empty_defaults(false),
            permission_registry: Default::default(),
            ask_registry: Default::default(),
            agent_scan_cache: Default::default(),
            http_health_cache: Default::default(),
        }
    }

    /// The signed-in user, as the extractor hands it to a handler.
    fn me() -> AuthUser {
        AuthUser(User {
            id: ME.to_string(),
            name: None,
            email: None,
            external_sub: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: None,
        })
    }

    /// The body of a `PUT /cli-sessions/settings`, read as the route reads it.
    fn body(enabled: bool) -> Json<Settings> {
        Json(serde_json::from_value(json!({"enabled": enabled})).expect("a settings body"))
    }

    /// A surfaced row. `owner` is the user it belongs to: the poller's rows
    /// have none until a user's session list claims them.
    async fn insert(st: &AppState, id: &str, owner: Option<&str>) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,origin,user_id) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z','cli',?)",
        )
        .bind(id)
        .bind(id)
        .bind(owner)
        .execute(&st.auth.pool)
        .await
        .expect("insert session row");
    }

    async fn viewed_at(st: &AppState, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT viewed_at FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&st.auth.pool)
            .await
            .expect("the row exists")
    }

    async fn view(st: &AppState, id: &str) -> Result<Json<Value>, ApiError> {
        viewed(State(st.clone()), me(), Path(id.to_string())).await
    }

    async fn external_of(st: &AppState, id: &str) -> Result<Json<ExternalInfo>, ApiError> {
        external(State(st.clone()), me(), Path(id.to_string())).await
    }

    #[tokio::test]
    async fn the_switch_is_on_until_it_is_turned_off() {
        let st = state().await;
        let Json(shown) = get_settings(State(st.clone()), me()).await;
        assert_eq!(shown, json!({"enabled": true}));

        for on in [false, true] {
            let Json(answer) = put_settings(State(st.clone()), me(), body(on))
                .await
                .expect("the switch is stored");
            assert_eq!(answer, json!({"enabled": on}));
            let Json(shown) = get_settings(State(st.clone()), me()).await;
            assert_eq!(shown, json!({"enabled": on}));
            // What the poller's loops read.
            assert_eq!(poller::enabled(&st.auth.pool).await, on);
        }
    }

    #[tokio::test]
    async fn viewed_marks_the_callers_row_and_a_row_without_an_owner() {
        let st = state().await;
        insert(&st, "mine", Some(ME)).await;
        insert(&st, "unclaimed", None).await;

        for id in ["mine", "unclaimed"] {
            let Json(answer) = view(&st, id).await.expect("the row is marked");
            assert_eq!(answer, json!({"ok": true}), "{id}");
            assert!(viewed_at(&st, id).await.is_some(), "{id}");
        }
    }

    #[tokio::test]
    async fn viewing_a_row_again_keeps_when_it_was_first_viewed() {
        let st = state().await;
        insert(&st, "mine", Some(ME)).await;
        assert!(view(&st, "mine").await.is_ok(), "the first view");
        let first = viewed_at(&st, "mine").await;
        assert!(first.is_some());

        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let Json(answer) = view(&st, "mine").await.expect("a second view is fine");

        assert_eq!(answer, json!({"ok": true}));
        assert_eq!(viewed_at(&st, "mine").await, first);
    }

    #[tokio::test]
    async fn viewed_leaves_another_users_row_alone() {
        let st = state().await;
        insert(&st, "theirs", Some("user-someone-else")).await;

        let refused = view(&st, "theirs").await;

        assert!(
            matches!(refused, Err(ApiError::Forbidden(_))),
            "{refused:?}"
        );
        assert_eq!(viewed_at(&st, "theirs").await, None);
    }

    #[tokio::test]
    async fn viewed_of_a_row_that_does_not_exist_is_not_found() {
        let st = state().await;

        let refused = view(&st, "no-such-row").await;

        assert!(matches!(refused, Err(ApiError::NotFound(_))), "{refused:?}");
    }

    /// A row that continues no upstream conversation can't be open anywhere
    /// else, so nothing is listed for it: no CLI is started here.
    #[tokio::test]
    async fn external_says_a_send_would_start_for_a_row_with_no_conversation() {
        let st = state().await;
        insert(&st, "mine", Some(ME)).await;
        insert(&st, "unclaimed", None).await;

        for id in ["mine", "unclaimed"] {
            let Json(answer) = external_of(&st, id).await.expect("an answer");
            assert_eq!(
                serde_json::to_value(answer).expect("it serializes"),
                json!({
                    "open": false,
                    "where": null,
                    "state": null,
                    "release": "none",
                    "can_copy": false,
                }),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn external_tells_nothing_about_another_users_row() {
        let st = state().await;
        insert(&st, "theirs", Some("user-someone-else")).await;

        let refused = external_of(&st, "theirs").await;

        assert!(
            matches!(refused, Err(ApiError::Forbidden(_))),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn external_of_a_row_that_does_not_exist_is_not_found() {
        let st = state().await;

        let refused = external_of(&st, "no-such-row").await;

        assert!(matches!(refused, Err(ApiError::NotFound(_))), "{refused:?}");
    }
}
