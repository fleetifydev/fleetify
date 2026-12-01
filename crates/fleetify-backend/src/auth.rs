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

// ── JWKS cache (24h soft TTL + single-flight force-refresh) ──────────
#[derive(Deserialize)]
struct Jwk {
    kty: String,
    kid: Option<String>,
    /// `sig` or `enc` (RFC 7517 4.2); absent means either.
    #[serde(default, rename = "use")]
    key_use: Option<String>,
    /// The one algorithm the key is for (RFC 7517 4.4); absent means any.
    #[serde(default)]
    alg: Option<String>,
    /// The curve of an EC or OKP key.
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
}

#[derive(Deserialize)]
struct JwksDoc {
    #[serde(default)]
    keys: Vec<Jwk>,
}

const JWKS_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// After a fetch, how long before the JWKS is fetched again for a refresh
/// or an unknown `kid`. Without it, every request went to the network
/// while the identity provider was down (one after another, each up to the
/// 10 s timeout, behind the refresh lock), and every token with an unknown
/// `kid` forced a fetch of its own.
const JWKS_RETRY_AFTER: Duration = Duration::from_secs(30);
/// How long past [`JWKS_TTL`] a JWKS whose refreshes keep failing is still
/// used. Past that its keys may have been rotated out for a reason, so the
/// cache stops answering until a refresh works again.
const JWKS_STALE_GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The largest JWKS read. A few keys take a few kilobytes.
const JWKS_MAX_BYTES: usize = 64 * 1024;

/// A key from the JWKS, with the one algorithm it verifies.
pub(crate) struct SigningKey {
    key: DecodingKey,
    alg: Algorithm,
}

impl Jwk {
    /// The key and its algorithm, for a JWK that is for signatures (`use`
    /// absent or `sig`) and is one of the three kinds tokens are signed with
    /// here: RSA for RS256, EC on P-256 for ES256 and OKP on Ed25519 for
    /// EdDSA. A JWK that names another algorithm (`alg`), another curve, or
    /// none for an EC or OKP key, is left out.
    fn signing_key(&self) -> Option<SigningKey> {
        if self.key_use.as_deref().is_some_and(|u| u != "sig") {
            return None;
        }
        let (alg, key) = match self.kty.as_str() {
            "RSA" => (
                Algorithm::RS256,
                DecodingKey::from_rsa_components(self.n.as_deref()?, self.e.as_deref()?).ok()?,
            ),
            "EC" if self.crv.as_deref() == Some("P-256") => (
                Algorithm::ES256,
                DecodingKey::from_ec_components(self.x.as_deref()?, self.y.as_deref()?).ok()?,
            ),
            // OKP = Ed25519 (better-auth's default). Dropping these
            // historically made every Bearer fail kid lookup. An Ed25519
            // public key is 32 bytes: leave out a JWK whose x is any other
            // size (jsonwebtoken 10 and later panic when they verify with a
            // shorter one).
            "OKP" if self.crv.as_deref() == Some("Ed25519") => {
                let x = self
                    .x
                    .as_deref()
                    .filter(|x| URL_SAFE_NO_PAD.decode(x).is_ok_and(|b| b.len() == 32))?;
                (Algorithm::EdDSA, DecodingKey::from_ed_components(x).ok()?)
            }
            _ => return None,
        };
        let named = match self.alg.as_deref() {
            None => alg,
            Some(name) => name.parse::<Algorithm>().ok()?,
        };
        (named == alg).then_some(SigningKey { key, alg })
    }
}

pub struct JwksCache {
    url: String,
    keys: RwLock<HashMap<String, Arc<SigningKey>>>,
    fetched_at: RwLock<Option<Instant>>,
    /// When the last fetch ran, and whether it worked.
    last_attempt: RwLock<Option<(Instant, bool)>>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl JwksCache {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            keys: RwLock::new(HashMap::new()),
            fetched_at: RwLock::new(None),
            last_attempt: RwLock::new(None),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn has_keys(&self) -> bool {
        !self
            .keys
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    fn is_stale(&self) -> bool {
        self.older_than(JWKS_TTL)
    }

    /// Whether the keys were fetched more than `age` ago, or never.
    fn older_than(&self, age: Duration) -> bool {
        match *self.fetched_at.read().unwrap_or_else(|e| e.into_inner()) {
            None => true,
            Some(t) => t.elapsed() > age,
        }
    }

    pub(crate) async fn get_signing_key(
        &self,
        kid: &str,
    ) -> Result<Option<Arc<SigningKey>>, AuthError> {
        if self.is_stale() {
            // A day-old JWKS whose refresh fails still holds good keys: keep
            // using them. Failing here turned every API call into a 503
            // once the app had run a day without reaching the provider (a
            // laptop gone offline). An empty cache is an error, and so is
            // one past its grace period (`JWKS_STALE_GRACE`).
            if let Err(e) = self.refresh(false, None).await {
                if !self.has_keys() || self.older_than(JWKS_TTL + JWKS_STALE_GRACE) {
                    return Err(e);
                }
            }
        }
        if let Some(k) = self.keys.read().unwrap_or_else(|e| e.into_inner()).get(kid) {
            return Ok(Some(k.clone()));
        }
        // Unknown kid → one force-refresh (single-flight; siblings short-circuit).
        self.refresh(true, Some(kid)).await?;
        Ok(self
            .keys
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(kid)
            .cloned())
    }

    async fn refresh(&self, force: bool, target_kid: Option<&str>) -> Result<(), AuthError> {
        let _guard = self.refresh_lock.lock().await;
        if !force && !self.is_stale() {
            return Ok(());
        }
        if force {
            if let Some(k) = target_kid {
                if self
                    .keys
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(k)
                {
                    return Ok(()); // a sibling refreshed while we waited
                }
            }
        }
        // Fetched a moment ago (by us or a sibling we queued behind): answer
        // with that outcome instead of going to the network again.
        let recent = *self.last_attempt.read().unwrap_or_else(|e| e.into_inner());
        if let Some((at, ok)) = recent {
            if at.elapsed() < JWKS_RETRY_AFTER {
                return if ok {
                    Ok(())
                } else {
                    Err(AuthError::JwksUnreachable)
                };
            }
        }
        let fetched = self.fetch().await;
        *self.last_attempt.write().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), fetched.is_ok()));
        if fetched.is_err() {
            tracing::warn!(target: "fleetify.auth", url = %self.url, "JWKS fetch failed");
        }
        let doc = fetched?;

        let mut new_keys: HashMap<String, Arc<SigningKey>> = HashMap::new();
        for jwk in doc.keys {
            let Some(kid) = jwk.kid.clone() else { continue };
            if let Some(k) = jwk.signing_key() {
                new_keys.insert(kid, Arc::new(k));
            }
        }
        *self.keys.write().unwrap_or_else(|e| e.into_inner()) = new_keys;
        *self.fetched_at.write().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        Ok(())
    }

    async fn fetch(&self) -> Result<JwksDoc, AuthError> {
        let resp = fleetify_core::tls::http_client()
            .get(&self.url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|_| AuthError::JwksUnreachable)?;
        if !resp.status().is_success() {
            return Err(AuthError::JwksUnreachable);
        }
        let body = fleetify_core::capped::read_capped(resp, JWKS_MAX_BYTES)
            .await
            .map_err(|_| AuthError::JwksUnreachable)?;
        serde_json::from_slice(&body).map_err(|_| AuthError::JwksUnreachable)
    }
}

type JwksCacheSingleton = Mutex<Option<(String, Arc<JwksCache>)>>;

/// Singleton keyed by URL (parity with `get_default_jwks_cache`).
pub fn default_jwks_cache(jwks_url: &str) -> Arc<JwksCache> {
    static SINGLETON: OnceLock<JwksCacheSingleton> = OnceLock::new();
    let cell = SINGLETON.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((url, cache)) = guard.as_ref() {
        if url == jwks_url {
            return cache.clone();
        }
    }
    let cache = Arc::new(JwksCache::new(jwks_url));
    *guard = Some((jwks_url.to_string(), cache.clone()));
    cache
}

// ── Token validation ────────────────────────────────────────────────
pub async fn validate_token(
    token: &str,
    cfg: &AuthConfig,
    jwks: &JwksCache,
) -> Result<Principal, AuthError> {
    let header = decode_header(token).map_err(|e| AuthError::BadHeader(e.to_string()))?;
    let kid = header.kid.ok_or(AuthError::MissingKid)?;

    let key = jwks
        .get_signing_key(&kid)
        .await?
        .ok_or(AuthError::UnknownKey)?;

    // Allowlist (parity with Python JWT_ALGORITHMS = EdDSA/RS256/ES256),
    // then validate with the token's OWN alg. jsonwebtoken rejects a
    // multi-family `algorithms` vec against a single-family key as an
    // algorithm-confusion mitigation, so we pass exactly the header alg —
    // which is consistent with the kid-selected JWKS key.
    let alg = header.alg;
    if !matches!(alg, Algorithm::EdDSA | Algorithm::RS256 | Algorithm::ES256) {
        return Err(AuthError::Invalid(format!("Disallowed alg: {alg:?}")));
    }
    // The kid selects a key for one algorithm: a token naming another is
    // refused here rather than by the signature check.
    if alg != key.alg {
        return Err(AuthError::Invalid(format!(
            "alg {alg:?} doesn't match the key's {:?}",
            key.alg
        )));
    }
    let mut v = Validation::new(alg);
    v.leeway = 60;
    // Off by default in jsonwebtoken: a token isn't good before its `nbf`,
    // with the same leeway as `exp`.
    v.validate_nbf = true;
    v.set_audience(&[cfg.expected_audience.as_str()]);
    v.set_issuer(&[cfg.auth_base.as_str()]);
    // jsonwebtoken treats a claim of the wrong JSON type as absent, and
    // rejects an absent claim only when it is required: requiring `aud` and
    // `iss` as well as `exp` keeps a malformed one from skipping its check.
    v.set_required_spec_claims(&["exp", "aud", "iss"]);

    let data = decode::<serde_json::Value>(token, &key.key, &v).map_err(|e| {
        use jsonwebtoken::errors::ErrorKind::*;
        match e.kind() {
            ExpiredSignature => AuthError::Expired,
            InvalidAudience => AuthError::BadAudience,
            InvalidIssuer => AuthError::BadIssuer,
            _ => AuthError::Invalid(e.to_string()),
        }
    })?;

    let claims = data.claims;
    let sub = claims
        .get("sub")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AuthError::Invalid("missing sub".into()))?
        .to_string();
    let email = claims
        .get("email")
        .and_then(|v| v.as_str())
        .map(String::from);
    let name = claims
        .get("name")
        .and_then(|v| v.as_str())
        .map(String::from);

    Ok(Principal {
        sub,
        email,
        name,
        raw_claims: claims,
    })
}

// ── User JIT resolution (parity with _resolve_user) ─────────────────
pub async fn resolve_user(principal: &Principal, pool: &SqlitePool) -> anyhow::Result<User> {
    if let Some(mut user) = sqlx::query_as::<_, User>("SELECT * FROM users WHERE external_sub = ?")
        .bind(&principal.sub)
        .fetch_optional(pool)
        .await?
    {
        if let Some(n) = &principal.name {
            if user.name.as_deref() != Some(n.as_str()) {
                sqlx::query("UPDATE users SET name = ?, updated_at = ? WHERE id = ?")
                    .bind(n)
                    .bind(now_rfc3339())
                    .bind(&user.id)
                    .execute(pool)
                    .await?;
                user.name = Some(n.clone());
            }
        }
        // A new email is saved only when the token doesn't call it
        // unverified, and only when no other row holds it: emails are unique,
        // and a sign-in must never fail on one. Either way the user keeps the
        // email they have.
        if let Some(e) = &principal.email {
            if user.email.as_deref() != Some(e.as_str()) && !email_marked_unverified(principal) {
                let saved = sqlx::query(
                    "UPDATE users SET email = ?, updated_at = ? WHERE id = ? \
                     AND NOT EXISTS (SELECT 1 FROM users WHERE email = ? AND id != ?)",
                )
                .bind(e)
                .bind(now_rfc3339())
                .bind(&user.id)
                .bind(e)
                .bind(&user.id)
                .execute(pool)
                .await;
                match saved {
                    Ok(done) if done.rows_affected() == 1 => user.email = Some(e.clone()),
                    Ok(_) => {}
                    Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {}
                    Err(err) => return Err(err.into()),
                }
            }
        }
        return Ok(user);
    }

    // The email the new row gets: none when any row holds it already, since
    // emails are unique (a legacy row this sign-in may not take over, or
    // another signed-in user's).
    let mut new_email = principal.email.clone();
    if let Some(email) = &principal.email {
        if let Some(mut legacy) = sqlx::query_as::<_, User>(
            "SELECT * FROM users WHERE email = ? AND external_sub IS NULL",
        )
        .bind(email)
        .fetch_optional(pool)
        .await?
        {
            // A token that says its email isn't verified doesn't get the
            // account that email names: an unverified address may be
            // someone else's. Tokens without the claim link as before.
            if email_marked_unverified(principal) {
                new_email = None;
            } else {
                legacy.external_sub = Some(principal.sub.clone());
                legacy.name = principal.name.clone().or(legacy.name);
                sqlx::query(
                    "UPDATE users SET external_sub = ?, name = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&legacy.external_sub)
                .bind(&legacy.name)
                .bind(now_rfc3339())
                .bind(&legacy.id)
                .execute(pool)
                .await?;
                return Ok(legacy);
            }
        }
        let taken: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE email = ?")
            .bind(email)
            .fetch_optional(pool)
            .await?;
        if taken.is_some() {
            new_email = None;
        }
    }

    let id = uuid::Uuid::new_v4().to_string();
    let created_at = now_rfc3339();
    let insert = |email: Option<String>| {
        sqlx::query(
            "INSERT INTO users (id, name, email, external_sub, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, NULL)",
        )
        .bind(id.clone())
        .bind(principal.name.clone())
        .bind(email)
        .bind(principal.sub.clone())
        .bind(created_at.clone())
        .execute(pool)
    };

    let mut inserted = insert(new_email.clone()).await;
    if is_unique_violation(&inserted) && new_email.is_some() {
        // A row took the email since the check above, unless the clash is on
        // the sub (another request created this user first): no email then,
        // never a refused sign-in.
        let by_sub: Option<String> =
            sqlx::query_scalar("SELECT id FROM users WHERE external_sub = ?")
                .bind(&principal.sub)
                .fetch_optional(pool)
                .await?;
        if by_sub.is_none() {
            inserted = insert(None).await;
        }
    }

    match inserted {
        Ok(_) => Ok(
            sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = ?")
                .bind(&id)
                .fetch_one(pool)
                .await?,
        ),
        Err(sqlx::Error::Database(db)) if db.is_unique_violation() => {
            // Race: another request created it first.
            Ok(
                sqlx::query_as::<_, User>("SELECT * FROM users WHERE external_sub = ?")
                    .bind(&principal.sub)
                    .fetch_one(pool)
                    .await?,
            )
        }
        Err(e) => Err(e.into()),
    }
}

/// Whether `result` failed on a unique index.
fn is_unique_violation<T>(result: &Result<T, sqlx::Error>) -> bool {
    matches!(result, Err(sqlx::Error::Database(db)) if db.is_unique_violation())
}

/// Whether the token says its email isn't verified: an `email_verified`
/// claim that isn't `true`. A token without the claim says nothing.
fn email_marked_unverified(principal: &Principal) -> bool {
    principal
        .raw_claims
        .get("email_verified")
        .is_some_and(|v| v != &serde_json::Value::Bool(true))
}

pub async fn resolve_user_from_token(
    token: &str,
    cfg: &AuthConfig,
    jwks: &JwksCache,
    pool: &SqlitePool,
) -> anyhow::Result<User> {
    let principal = validate_token(token, cfg, jwks)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    resolve_user(&principal, pool).await
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ── WebSocket-only token → user_id cache (sha256[:32], 30s, 256 LRU) ─
const TOKEN_USER_TTL: Duration = Duration::from_secs(30);
const TOKEN_USER_MAX: usize = 256;

fn token_cache_key(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex::encode(digest)[..32].to_string()
}

// tiny hex (avoid an extra dep)
mod hex {
    pub fn encode(bytes: impl AsRef<[u8]>) -> String {
        let mut s = String::with_capacity(bytes.as_ref().len() * 2);
        for b in bytes.as_ref() {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }
}

fn token_cache() -> &'static Mutex<HashMap<String, (Instant, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub async fn resolve_user_id_from_token_cached(
    token: &str,
    cfg: &AuthConfig,
    jwks: &JwksCache,
    pool: &SqlitePool,
) -> anyhow::Result<String> {
    if is_no_auth() {
        let user = resolve_user(&noauth_principal(), pool).await?;
        return Ok(user.id);
    }
    let key = token_cache_key(token);
    {
        let mut c = token_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((exp, uid)) = c.get(&key) {
            if *exp > Instant::now() {
                return Ok(uid.clone());
            }
            c.remove(&key);
        }
    }
    let user = resolve_user_from_token(token, cfg, jwks, pool).await?;
    let mut c = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.insert(key, (Instant::now() + TOKEN_USER_TTL, user.id.clone()));
    if c.len() > TOKEN_USER_MAX {
        // Evict the soonest-to-expire entry (TTL/LRU approximation).
        if let Some(victim) = c
            .iter()
            .min_by_key(|(_, (exp, _))| *exp)
            .map(|(k, _)| k.clone())
        {
            c.remove(&victim);
        }
    }
    Ok(user.id)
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
mod tests {
    use super::*;

    mod jwks_cache {
        use super::*;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        fn jwks_with(kid: &str) -> serde_json::Value {
            serde_json::json!({ "keys": [{
                "kty": "OKP", "crv": "Ed25519", "kid": kid,
                "x": URL_SAFE_NO_PAD.encode([7u8; 32]),
            }]})
        }

        async fn server(status: u16, body: serde_json::Value) -> MockServer {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/jwks"))
                .respond_with(ResponseTemplate::new(status).set_body_json(body))
                .mount(&server)
                .await;
            server
        }

        fn age(cache: &JwksCache) {
            let long_ago = Instant::now().checked_sub(JWKS_TTL + JWKS_RETRY_AFTER);
            *cache.fetched_at.write().unwrap() = long_ago;
            *cache.last_attempt.write().unwrap() = long_ago.map(|t| (t, true));
        }

        #[tokio::test]
        async fn a_stale_cache_keeps_its_keys_when_the_refresh_fails() {
            let ok = server(200, jwks_with("k1")).await;
            let cache = JwksCache::new(format!("{}/jwks", ok.uri()));
            assert!(cache.get_signing_key("k1").await.unwrap().is_some());

            // A day later the provider can't be reached.
            age(&cache);
            let down = server(503, serde_json::json!({})).await;
            let cache = JwksCache {
                url: format!("{}/jwks", down.uri()),
                ..cache
            };
            assert!(
                cache.get_signing_key("k1").await.unwrap().is_some(),
                "the cached key still works"
            );
        }

        #[tokio::test]
        async fn a_cache_stale_past_the_grace_period_stops_answering() {
            let ok = server(200, jwks_with("k1")).await;
            let cache = JwksCache::new(format!("{}/jwks", ok.uri()));
            assert!(cache.get_signing_key("k1").await.unwrap().is_some());

            // Over a week past its refresh, with the provider still down:
            // the keys may have been rotated out long ago.
            let long_ago =
                Instant::now().checked_sub(JWKS_TTL + JWKS_STALE_GRACE + Duration::from_secs(3600));
            *cache.fetched_at.write().unwrap() = long_ago;
            *cache.last_attempt.write().unwrap() = long_ago.map(|t| (t, true));
            let down = server(503, serde_json::json!({})).await;
            let cache = JwksCache {
                url: format!("{}/jwks", down.uri()),
                ..cache
            };
            assert!(matches!(
                cache.get_signing_key("k1").await,
                Err(AuthError::JwksUnreachable)
            ));
        }

        #[tokio::test]
        async fn an_oversized_jwks_is_not_read() {
            let mut doc = jwks_with("k1");
            doc["padding"] = serde_json::json!("x".repeat(JWKS_MAX_BYTES));
            let big = server(200, doc).await;
            let cache = JwksCache::new(format!("{}/jwks", big.uri()));
            assert!(matches!(
                cache.get_signing_key("k1").await,
                Err(AuthError::JwksUnreachable)
            ));
        }

        #[tokio::test]
        async fn failures_and_unknown_kids_do_not_refetch_on_every_request() {
            let down = server(503, serde_json::json!({})).await;
            let cache = JwksCache::new(format!("{}/jwks", down.uri()));
            for _ in 0..3 {
                assert!(matches!(
                    cache.get_signing_key("k1").await,
                    Err(AuthError::JwksUnreachable)
                ));
            }
            assert_eq!(down.received_requests().await.unwrap().len(), 1);

            let ok = server(200, jwks_with("k1")).await;
            let cache = JwksCache::new(format!("{}/jwks", ok.uri()));
            for _ in 0..3 {
                assert!(cache.get_signing_key("nope").await.unwrap().is_none());
            }
            assert!(cache.get_signing_key("k1").await.unwrap().is_some());
            assert_eq!(ok.received_requests().await.unwrap().len(), 1);
        }
    }

    fn principal(sub: &str, email: &str, verified: Option<bool>) -> Principal {
        let mut claims = serde_json::json!({ "sub": sub, "email": email });
        if let Some(v) = verified {
            claims["email_verified"] = serde_json::json!(v);
        }
        Principal {
            sub: sub.into(),
            email: Some(email.into()),
            name: None,
            raw_claims: claims,
        }
    }

    async fn email_of(pool: &SqlitePool, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT email FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_user_not_linked_to_the_legacy_row_with_their_email_signs_in_again() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        sqlx::query(
            "INSERT INTO users (id,name,email,external_sub,created_at) \
             VALUES ('legacy','Old','a@b.com',NULL,'2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let p = principal("new-sub", "a@b.com", Some(false));
        let first = resolve_user(&p, &pool).await.unwrap();
        // Every later request resolves the same user, without taking the
        // email the legacy row holds.
        for _ in 0..2 {
            let again = resolve_user(&p, &pool).await.unwrap();
            assert_eq!(again.id, first.id);
        }
        assert_eq!(email_of(&pool, &first.id).await, None);
        assert_eq!(email_of(&pool, "legacy").await.as_deref(), Some("a@b.com"));
    }

    #[tokio::test]
    async fn a_new_user_whose_email_a_linked_row_holds_signs_in() {
        for verified in [Some(true), None, Some(false)] {
            let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
            sqlx::query(
                "INSERT INTO users (id,name,email,external_sub,created_at) \
                 VALUES ('a','A','a@b.com','sub-A','2026-01-01T00:00:00Z')",
            )
            .execute(&pool)
            .await
            .unwrap();
            let p = principal("sub-B", "a@b.com", verified);
            let first = resolve_user(&p, &pool)
                .await
                .unwrap_or_else(|e| panic!("email_verified {verified:?}: {e}"));
            assert_ne!(first.id, "a");
            let again = resolve_user(&p, &pool).await.unwrap();
            assert_eq!(again.id, first.id, "email_verified {verified:?}");
            assert_eq!(email_of(&pool, &first.id).await, None);
            assert_eq!(email_of(&pool, "a").await.as_deref(), Some("a@b.com"));
        }
    }

    #[tokio::test]
    async fn a_known_user_keeps_their_email_when_the_new_one_is_unverified_or_taken() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        for (id, email, sub) in [("u1", "one@b.com", "s1"), ("u2", "two@b.com", "s2")] {
            sqlx::query(
                "INSERT INTO users (id,name,email,external_sub,created_at) \
                 VALUES (?,NULL,?,?,'2026-01-01T00:00:00Z')",
            )
            .bind(id)
            .bind(email)
            .bind(sub)
            .execute(&pool)
            .await
            .unwrap();
        }
        // Unverified: not saved.
        let u = resolve_user(&principal("s1", "new@b.com", Some(false)), &pool)
            .await
            .unwrap();
        assert_eq!(u.id, "u1");
        assert_eq!(email_of(&pool, "u1").await.as_deref(), Some("one@b.com"));
        // Another row's email: the old one stays, and the request goes on.
        for verified in [Some(true), None] {
            let u = resolve_user(&principal("s1", "two@b.com", verified), &pool)
                .await
                .unwrap();
            assert_eq!(u.id, "u1");
            assert_eq!(email_of(&pool, "u1").await.as_deref(), Some("one@b.com"));
        }
        // A verified new address is saved.
        resolve_user(&principal("s1", "new@b.com", Some(true)), &pool)
            .await
            .unwrap();
        assert_eq!(email_of(&pool, "u1").await.as_deref(), Some("new@b.com"));
    }

    #[tokio::test]
    async fn a_legacy_user_is_linked_only_by_an_email_not_marked_unverified() {
        for (verified, links) in [
            (Some(serde_json::json!(false)), false),
            (Some(serde_json::json!("true")), false),
            (Some(serde_json::json!(true)), true),
            // Tokens without the claim link as they did.
            (None, true),
        ] {
            let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
            sqlx::query(
                "INSERT INTO users (id,name,email,external_sub,created_at) \
                 VALUES ('legacy','Old','a@b.com',NULL,'2026-01-01T00:00:00Z')",
            )
            .execute(&pool)
            .await
            .unwrap();
            let mut claims = serde_json::json!({ "sub": "new-sub", "email": "a@b.com" });
            if let Some(v) = &verified {
                claims["email_verified"] = v.clone();
            }
            let principal = Principal {
                sub: "new-sub".into(),
                email: Some("a@b.com".into()),
                name: None,
                raw_claims: claims,
            };
            let user = resolve_user(&principal, &pool).await;
            if links {
                assert_eq!(user.unwrap().id, "legacy", "email_verified {verified:?}");
            } else {
                // Not linked: a user of its own, who can still sign in.
                assert_ne!(
                    user.unwrap().id,
                    "legacy",
                    "email_verified {verified:?} linked the legacy user"
                );
                let sub: Option<String> =
                    sqlx::query_scalar("SELECT external_sub FROM users WHERE id = 'legacy'")
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                assert_eq!(sub, None, "email_verified {verified:?}");
            }
        }
    }

    #[test]
    fn auth_config_new_derives_prod_urls() {
        let c = AuthConfig::new(
            "https://fleetify.dev".into(),
            "https://fleetify.dev/api".into(),
        );
        assert_eq!(c.auth_base, "https://fleetify.dev/api/auth");
        assert_eq!(c.jwks_url, "https://fleetify.dev/api/auth/jwks");
        assert_eq!(c.expected_audience, "https://fleetify.dev/api");
    }
}
