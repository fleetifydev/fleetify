//! The identity provider's signing keys (JWKS): fetch, cache, refresh.

use super::*;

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

pub(super) const JWKS_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// After a fetch, how long before the JWKS is fetched again for a refresh
/// or an unknown `kid`. Without it, every request went to the network
/// while the identity provider was down (one after another, each up to the
/// 10 s timeout, behind the refresh lock), and every token with an unknown
/// `kid` forced a fetch of its own.
pub(super) const JWKS_RETRY_AFTER: Duration = Duration::from_secs(30);

/// How long past [`JWKS_TTL`] a JWKS whose refreshes keep failing is still
/// used. Past that its keys may have been rotated out for a reason, so the
/// cache stops answering until a refresh works again.
pub(super) const JWKS_STALE_GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The largest JWKS read. A few keys take a few kilobytes.
pub(super) const JWKS_MAX_BYTES: usize = 64 * 1024;

/// A key from the JWKS, with the one algorithm it verifies.
pub(crate) struct SigningKey {
    pub(super) key: DecodingKey,
    pub(super) alg: Algorithm,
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
    pub(super) url: String,
    pub(super) keys: RwLock<HashMap<String, Arc<SigningKey>>>,
    pub(super) fetched_at: RwLock<Option<Instant>>,
    /// When the last fetch ran, and whether it worked.
    pub(super) last_attempt: RwLock<Option<(Instant, bool)>>,
    pub(super) refresh_lock: tokio::sync::Mutex<()>,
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
