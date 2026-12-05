//! JWKS-based JWT auth — faithful port of `backend/app/auth.py` +
//! `backend/app/services/jwks_cache.py`. Validates Bearer tokens issued by
//! the Fleetify identity provider's better-auth OIDC plugin
//! (EdDSA / RS256 / ES256), JIT-resolves users, and caches WS token→user_id.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use fleetify_core::endpoints;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::models::user::User;

mod jwks;
mod user;
mod validate;
mod ws_cache;

pub use jwks::*;
pub use user::*;
pub use validate::*;
pub use ws_cache::*;

// ── No-auth dev mode ────────────────────────────────────────────────
// `FLEETIFY_NOAUTH=1` short-circuits every protected route to a stub
// "John Doe" user so the desktop UI can run without an identity provider.
//
// Release builds IGNORE the env var unconditionally — `cfg!(debug_assertions)`
// is the same gate `shell::auth::is_prod()` uses to pin prod URLs, so the
// shipped binary cannot be tricked into honouring `FLEETIFY_NOAUTH=1` from
// the user's environment. Anyone building from source can remove the gate,
// but that's outside the threat model.
//
// Read once via OnceLock; the env var is a process-wide constant set by
// `npm run dev:noauth`.
pub fn is_no_auth() -> bool {
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(|| {
        if !cfg!(debug_assertions) {
            return false;
        }
        std::env::var("FLEETIFY_NOAUTH").as_deref() == Ok("1")
    })
}

fn noauth_principal() -> Principal {
    Principal {
        sub: "noauth-john-doe".into(),
        email: Some("john.doe@fleetify.local".into()),
        name: Some("John Doe".into()),
        raw_claims: serde_json::json!({}),
    }
}

// ── Config (env, parity with app/auth.py) ───────────────────────────
#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// e.g. `http://localhost:3001` (dev) / `https://fleetify.dev` (prod).
    pub issuer_origin: String,
    /// `${origin}/api/auth` — better-auth stamps `iss` WITH this base path.
    pub auth_base: String,
    pub jwks_url: String,
    pub expected_audience: String,
}

impl AuthConfig {
    /// Derives the better-auth base (`{origin}/api/auth`, also the expected
    /// `iss`) and its JWKS URL from the identity-provider origin.
    pub fn new(issuer_origin: String, expected_audience: String) -> Self {
        let auth_base = format!("{issuer_origin}/api/auth");
        let jwks_url = format!("{auth_base}/jwks");
        Self {
            issuer_origin,
            auth_base,
            jwks_url,
            expected_audience,
        }
    }

    /// Production `fleetify.dev` values in release builds, whatever the
    /// environment says; debug builds read `FLEETIFY_ISSUER` and
    /// `FLEETIFY_RESOURCE` / `FLEETIFY_AUDIENCE` (see
    /// [`fleetify_core::endpoints`]). The shell's OAuth client resolves the
    /// same values, so the tokens it obtains are the ones validated here.
    pub fn from_env() -> Self {
        Self::new(endpoints::issuer_origin(), endpoints::api_resource())
    }
}

// ── Principal ───────────────────────────────────────────────────────
#[derive(Debug, Clone)]
pub struct Principal {
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub raw_claims: serde_json::Value,
}

// ── Errors → HTTP status (parity with the Python HTTPException codes) ─
#[derive(Debug)]
pub enum AuthError {
    NotAuthenticated,
    BadHeader(String),
    MissingKid,
    JwksUnreachable,
    UnknownKey,
    Expired,
    BadAudience,
    BadIssuer,
    Invalid(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::NotAuthenticated => write!(f, "Not authenticated"),
            AuthError::BadHeader(e) => write!(f, "Bad token header: {e}"),
            AuthError::MissingKid => write!(f, "Token missing kid"),
            AuthError::JwksUnreachable => write!(f, "Identity provider unreachable"),
            AuthError::UnknownKey => write!(f, "Unknown signing key"),
            AuthError::Expired => write!(f, "Token expired"),
            AuthError::BadAudience => write!(f, "Wrong audience"),
            AuthError::BadIssuer => write!(f, "Wrong issuer"),
            AuthError::Invalid(e) => write!(f, "Invalid token: {e}"),
        }
    }
}

impl std::error::Error for AuthError {}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let code = match self {
            AuthError::JwksUnreachable => StatusCode::SERVICE_UNAVAILABLE, // 503
            _ => StatusCode::UNAUTHORIZED,                                 // 401
        };
        (code, self.to_string()).into_response()
    }
}

// ── axum extractor (state-driven; wired into the router in Phase 1c) ─
#[derive(Clone)]
pub struct AuthState {
    pub pool: SqlitePool,
    pub cfg: Arc<AuthConfig>,
    pub jwks: Arc<JwksCache>,
}

pub struct AuthUser(pub User);

impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
    AuthState: FromRef<S>,
{
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let st = AuthState::from_ref(state);
        if is_no_auth() {
            let user = resolve_user(&noauth_principal(), &st.pool)
                .await
                .map_err(|e| AuthError::Invalid(e.to_string()))?;
            return Ok(AuthUser(user));
        }
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(AuthError::NotAuthenticated)?
            .to_string();
        let principal = validate_token(&token, &st.cfg, &st.jwks).await?;
        let user = resolve_user(&principal, &st.pool)
            .await
            .map_err(|e| AuthError::Invalid(e.to_string()))?;
        Ok(AuthUser(user))
    }
}

#[cfg(test)]
mod tests;
