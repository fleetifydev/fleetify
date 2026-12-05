//! A short-lived token-to-user cache for WebSocket handshakes.

use super::*;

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
