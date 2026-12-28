//! Phase 1c integration: real `serve()` (in-memory DB) behind JWKS auth.
//! Mocks the IdP JWKS, mints a JWT, then exercises the faithful /api flow:
//! /healthz shape, POST/GET /api/sessions round-trip, 401 without bearer.

mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use common::TestServer;
use jsonwebtoken::{encode, EncodingKey, Header};
use rsa::pkcs8::EncodePrivateKey;
use rsa::traits::PublicKeyParts;
use rsa::{PrivateKey, PublicKey};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[tokio::test]
async fn sessions_api_round_trip_with_auth() {
    // 1. RSA keypair + JWK.
    let mut rng = rand::rngs::SysRng;
    let priv_key = PrivateKey::new(&mut rng, 2048).unwrap();
    let pem = priv_key.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).unwrap();
    let pub_key = PublicKey::from(&priv_key);
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let n = b64.encode(pub_key.n_bytes());
    let e = b64.encode(pub_key.e_bytes());
    let doc = serde_json::json!({
        "keys": [{ "kty": "RSA", "kid": "test", "alg": "RS256", "n": n, "e": e }]
    });

    // 2. Mock IdP JWKS at /api/auth/jwks.
    let jwks_app = axum::Router::new().route(
        "/api/auth/jwks",
        axum::routing::get(move || {
            let d = doc.clone();
            async move { axum::Json(d) }
        }),
    );
    let jwks_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let jwks_addr = jwks_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(jwks_listener, jwks_app).await.unwrap();
    });

    // 3. Env for serve()'s AuthConfig::from_env + in-memory DB.
    let origin = format!("http://127.0.0.1:{}", jwks_addr.port());
    std::env::set_var("FLEET_DB_URL", "sqlite::memory:");
    common::pin_fleetify_home();
    std::env::set_var("FLEETIFY_ISSUER", &origin);
    std::env::set_var("FLEETIFY_AUDIENCE", "http://127.0.0.1:8765");
    // The terminal sessions poller stays off: it would surface the Claude
    // Code sessions open on the machine the test runs on.
    std::env::set_var("FLEETIFY_CLAUDE_BG_AUTODETECT", "0");

    // 4. Boot the real backend.
    let server = TestServer::start().await;
    let base = server.url("");

    // 5. Mint a valid JWT (iss = auth_base, aud = expected).
    let mut header = Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some("test".into());
    let token = encode(
        &header,
        &serde_json::json!({
            "sub": "user-1", "email": "a@b.com", "name": "Alice",
            "iss": format!("{origin}/api/auth"),
            "aud": "http://127.0.0.1:8765",
            "iat": now(), "exp": now() + 3600
        }),
        &EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap(),
    )
    .unwrap();

    // Every request carries the API token; the bearer is per request.
    let client = server.client();

    // /healthz shape: {"status":"ok","version":<the crate's version>}.
    let hz: serde_json::Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hz["status"], "ok");
    assert_eq!(hz["version"], env!("CARGO_PKG_VERSION"));

    // No bearer → 401.
    let unauth = client
        .get(format!("{base}/api/sessions"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // POST /api/sessions (project_path must be an existing dir).
    // A folder of its own: the session makes it a git repository.
    let project = tempfile::tempdir().unwrap();
    let tmp = project.path();
    let created = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "title": "T", "project_path": tmp.to_string_lossy() }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status().as_u16(), 200, "create failed");
    let s: serde_json::Value = created.json().await.unwrap();
    assert!(s["id"].as_str().is_some());
    assert_eq!(s["tool"], "claude-code");
    assert_eq!(
        s["command"],
        "claude -p --output-format stream-json --verbose"
    );

    // GET /api/sessions → contains it.
    let list: serde_json::Value = client
        .get(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(list.as_array().unwrap().iter().any(|x| x["id"] == s["id"]));

    // Archiving is the user's dismissal, and un-archiving takes all of it back.
    let id = s["id"].as_str().unwrap();
    for (action, archived_by) in [
        ("archive", serde_json::json!("user")),
        ("unarchive", serde_json::Value::Null),
    ] {
        let done = client
            .post(format!("{base}/api/sessions/{id}/{action}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(done.status().as_u16(), 200, "{action} failed");
        let row: serde_json::Value = client
            .get(format!("{base}/api/sessions/{id}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(row["archived_by"], archived_by, "after {action}");
        assert_eq!(row["archived_at"].is_null(), action == "unarchive");
    }

    // "Show sessions from terminals" is on until the user turns it off, and
    // it takes a signed-in user to read or change it.
    let settings = format!("{base}/api/cli-sessions/settings");
    let unauth = client.get(&settings).send().await.unwrap();
    assert_eq!(unauth.status().as_u16(), 401);
    for (change, enabled) in [(None, true), (Some(false), false), (Some(true), true)] {
        if let Some(on) = change {
            let stored = client
                .put(&settings)
                .bearer_auth(&token)
                .json(&serde_json::json!({ "enabled": on }))
                .send()
                .await
                .unwrap();
            assert_eq!(stored.status().as_u16(), 200, "storing {on}");
            let stored: serde_json::Value = stored.json().await.unwrap();
            assert_eq!(stored, serde_json::json!({ "enabled": on }));
        }
        let shown: serde_json::Value = client
            .get(&settings)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(shown, serde_json::json!({ "enabled": enabled }));
    }

    // Opening a row in the chat view is recorded on the row.
    let viewed = client
        .post(format!("{base}/api/sessions/{id}/viewed"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(viewed.status().as_u16(), 200, "viewed failed");
    let viewed: serde_json::Value = viewed.json().await.unwrap();
    assert_eq!(viewed, serde_json::json!({ "ok": true }));
    let row: serde_json::Value = client
        .get(format!("{base}/api/sessions/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        row["viewed_at"].is_string(),
        "viewed_at: {}",
        row["viewed_at"]
    );

    // Whether a session is open outside Fleetify is its user's to ask. This
    // row continues no CLI conversation, so the answer is "not open" without
    // a listing: no CLI is started on the machine the test runs on.
    let external = format!("{base}/api/sessions/{id}/external");
    let unauth = client.get(&external).send().await.unwrap();
    assert_eq!(unauth.status().as_u16(), 401);
    let answer = client
        .get(&external)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status().as_u16(), 200, "external failed");
    let answer: serde_json::Value = answer.json().await.unwrap();
    assert_eq!(
        answer,
        serde_json::json!({
            "open": false,
            "where": null,
            "state": null,
            "release": "none",
            "can_copy": false,
        })
    );

    // Archiving stops a session Fleetify runs. A session surfaced from a
    // terminal that nobody sent to from Fleetify is not Fleetify's to stop
    // or to report: archive and delete leave its status as it is.
    let surfaced: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "title": "From a terminal",
            "project_path": tmp.to_string_lossy(),
            "use_worktree": false,
            "origin": "cli",
            "claude_session_id": "conv-1",
            "account_id": "system",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(surfaced["origin"], "cli");
    let surfaced = surfaced["id"].as_str().unwrap();

    // A session that mirrors a CLI conversation stays on it. It can't move
    // to another provider, folder or account, or be cleared, and neither a
    // patch nor a reset takes its upstream id.
    let linked = format!("{base}/api/sessions/{surfaced}");
    let refusal = serde_json::json!({
        "error": "linked_to_cli",
        "message": "This session mirrors a CLI conversation. Start a new session instead.",
    });
    let elsewhere = tempfile::tempdir().unwrap();
    for refused in [
        client
            .patch(&linked)
            .json(&serde_json::json!({ "tool": "codex-cli", "title": "Moved" })),
        client.patch(&linked).json(&serde_json::json!({
            "project_path": elsewhere.path().to_string_lossy(),
            "title": "Moved",
        })),
        client
            .patch(&linked)
            .json(&serde_json::json!({ "account_id": "work", "title": "Moved" })),
        client.delete(format!("{linked}/messages")),
    ] {
        let answer = refused.bearer_auth(&token).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), 409);
        let answer: serde_json::Value = answer.json().await.unwrap();
        assert_eq!(answer, refusal);
    }
    let untouched: serde_json::Value = client
        .get(&linked)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(untouched["tool"], "claude-code");
    assert_eq!(untouched["account_id"], "system");
    assert_eq!(untouched["title"], "From a terminal", "a refused patch");
    // A patch that names the provider, folder and account the session has
    // moves nothing, so the rest of it is applied.
    let folder = untouched["project_path"].clone();
    let patched = client
        .patch(&linked)
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "title": "Renamed",
            "claude_session_id": "conv-2",
            "tool": "claude-code",
            "project_path": folder,
            "account_id": "system",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status().as_u16(), 200, "patch failed");
    let patched: serde_json::Value = patched.json().await.unwrap();
    assert_eq!(patched["title"], "Renamed");
    assert_eq!(patched["tool"], "claude-code");
    assert_eq!(patched["project_path"], folder);
    assert_eq!(patched["account_id"], "system");
    assert_eq!(patched["claude_session_id"], "conv-1");
    let reset: serde_json::Value = client
        .post(format!("{linked}/reset"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reset,
        serde_json::json!({ "ok": true, "status": "idle", "claude_session_id": "conv-1" })
    );
    // Any other session takes all three, as before.
    let plain = format!("{base}/api/sessions/{id}");
    let patched: serde_json::Value = client
        .patch(&plain)
        .bearer_auth(&token)
        .json(&serde_json::json!({ "tool": "codex-cli", "claude_session_id": "thread-1" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["tool"], "codex-cli");
    assert_eq!(patched["claude_session_id"], "thread-1");
    let cleared = client
        .delete(format!("{plain}/messages"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(cleared.status().as_u16(), 200, "clear failed");
    let reset: serde_json::Value = client
        .post(format!("{plain}/reset"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reset,
        serde_json::json!({ "ok": true, "status": "idle", "claude_session_id": null })
    );
    for (id, action, status) in [
        (id, "archive", "stopped"),
        (surfaced, "archive", "idle"),
        (surfaced, "delete", "idle"),
    ] {
        let url = format!("{base}/api/sessions/{id}");
        let started = client
            .post(format!("{url}/start"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(started.status().as_u16(), 200);
        let removal = match action {
            "delete" => client.delete(&url),
            _ => client.post(format!("{url}/{action}")),
        };
        let done = removal.bearer_auth(&token).send().await.unwrap();
        assert_eq!(done.status().as_u16(), 200, "{action} failed");
        let row: serde_json::Value = client
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(row["status"], status, "after {action} of {}", row["title"]);
        assert_eq!(row["archived_by"], "user", "after {action}");
    }

    // Another user on the same install can't touch or use this user's
    // account.
    let mint = |sub: &str| {
        encode(
            &header,
            &serde_json::json!({
                "sub": sub, "email": format!("{sub}@b.com"),
                "iss": format!("{origin}/api/auth"),
                "aud": "http://127.0.0.1:8765",
                "iat": now(), "exp": now() + 3600
            }),
            &EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap(),
        )
        .unwrap()
    };
    let other = mint("user-2");
    let created: serde_json::Value = client
        .post(format!("{base}/api/providers/openai/accounts"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "label": "Work", "kind": "http" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let account = created["account"]["id"].as_str().expect("an account id");
    let accounts = format!("{base}/api/providers/openai/accounts/{account}");
    for (what, refused) in [
        (
            "rename",
            client
                .patch(&accounts)
                .json(&serde_json::json!({ "label": "Mine" })),
        ),
        ("make main", client.post(format!("{accounts}/default"))),
        ("delete", client.delete(format!("{accounts}?force=1"))),
        (
            "start a session on",
            client
                .post(format!("{base}/api/sessions"))
                .json(&serde_json::json!({
                    "title": "T2", "project_path": tmp.to_string_lossy(), "account_id": account,
                })),
        ),
    ] {
        let answer = refused.bearer_auth(&other).send().await.unwrap();
        assert_eq!(
            answer.status().as_u16(),
            404,
            "another user could {what} the account"
        );
    }
    let theirs: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&other)
        .json(&serde_json::json!({ "title": "T3", "project_path": tmp.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let moved = client
        .patch(format!(
            "{base}/api/sessions/{}",
            theirs["id"].as_str().unwrap()
        ))
        .bearer_auth(&other)
        .json(&serde_json::json!({ "account_id": account }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        moved.status().as_u16(),
        404,
        "another user's session moved onto the account"
    );
    // The owner still can.
    let renamed = client
        .patch(&accounts)
        .bearer_auth(&token)
        .json(&serde_json::json!({ "label": "Personal" }))
        .send()
        .await
        .unwrap();
    assert_eq!(renamed.status().as_u16(), 200);

    server.handle.shutdown();
}
