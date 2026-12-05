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
