//! Hot-reload hook for the providers subsystem — sibling of
//! `routing_setup.rs`. After every `providers_*` IPC mutation (and once
//! at boot, after the migration runs), this walks `ProvidersConfig` +
//! the keychain to build a `{provider_id: api_key}` map and POSTs it to
//! the in-process backend's `/api/internal/providers/reload` endpoint.
//! The backend stores the keys in its process-wide cache so the next
//! chat turn picks them up — no restart needed.
//!
//! Fire-and-forget: failures land in tracing, never propagate to the
//! IPC caller. Config + keychain are the source of truth regardless, so
//! the next boot will rebuild the cache cleanly even if this fails.
//!
//! Keys go only to the app's own backend, once it has reported its bind
//! (`backend_ready::bound_port`): until then nothing is sent, not even the
//! request for its account list, whose answer decides which keychain
//! entries go out.

use std::collections::HashMap;
use std::path::Path;

use fleetify_backend::access::ApiToken;
use fleetify_desktop::{auth, config, providers_link};
use serde_json::json;

use crate::backend_ready;

/// Pushes the provider keys of whoever is signed in to the app's backend.
/// `data_dir` is the app's data folder, which holds the config; without one
/// only the account keys go.
pub async fn reload_backend(data_dir: Option<&Path>) {
    let Some(port) = backend_ready::bound_port() else {
        tracing::warn!(
            target: "fleet-shell",
            "providers reload: the app's backend hasn't reported its bind; not sending keys"
        );
        return;
    };
    // The shell's own secret, in this process's memory: the sidecars' one
    // doesn't open this route.
    let secret = fleetify_backend::services::internal_auth::shell_secret();

    // Build the {provider_id: api_key} payload from config + keychain.
    // Skip silently when the user isn't signed in (the cache stays
    // empty, bridges fall back to env-var hints from the catalog).
    let mut keys: HashMap<String, String> = HashMap::new();
    let mut cloudflare_account_id: Option<String> = None;
    let mut ollama_base_url: Option<String> = None;
    let mut ollama_cloud_base_url: Option<String> = None;
    // Signed out, nothing goes: the push then clears what the backend holds.
    let user = auth::get_user_id().await;
    if let Some(dir) = data_dir {
        let cfg = config::load_config_from(dir);
        let providers_cfg = config::providers_from(&cfg);
        cloudflare_account_id = providers_cfg.cloudflare_account_id.clone();
        ollama_base_url = providers_cfg.ollama_base_url.clone();
        ollama_cloud_base_url = providers_cfg.ollama_cloud_base_url.clone();
        if let Some(uid) = user.as_deref() {
            for (provider_id, connected) in providers_cfg.connected.iter() {
                if !connected {
                    continue;
                }
                match providers_link::read_secret(provider_id, uid) {
                    Ok(Some(k)) => {
                        keys.insert(provider_id.clone(), k);
                    }
                    Ok(None) => {
                        // Marked connected but keychain is empty (e.g.
                        // user disconnected, mutation hadn't reached
                        // the keychain when we read). Skip — the next
                        // reload after the keychain write lands will
                        // pick it up.
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: "fleet-shell",
                            provider_id = %provider_id,
                            error = %e,
                            "providers reload: keychain read failed; skipping this entry"
                        );
                    }
                }
            }
        }
    }

    // Never through a proxy: these are the keys (fleetify_core::loopback).
    let client = match fleetify_core::loopback::http_client_builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(
                target: "fleet-shell",
                error = %e,
                "providers reload: couldn't build the HTTP client; not sending keys"
            );
            return;
        }
    };

    // Multi-account: enumerate HTTP provider accounts from the backend, read
    // each labeled key from the keychain, and push them as `account_keys`
    // alongside the legacy System keys above. CLI agents need nothing here —
    // their isolation is a HOME override resolved from the DB at dispatch.
    let account_keys = build_account_keys(&client, port, secret, user.as_deref()).await;

    let url = backend_ready::backend_url(port, "/api/internal/providers/reload");
    let payload = json!({
        "keys": keys,
        "cloudflare_account_id": cloudflare_account_id,
        "ollama_base_url": ollama_base_url,
        "ollama_cloud_base_url": ollama_cloud_base_url,
        "account_keys": account_keys,
    });
    let key_count = keys.len();
    match client
        .post(&url)
        .header("X-Fleet-Internal", secret)
        .json(&payload)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            tracing::info!(
                target: "fleet-shell",
                key_count = key_count,
                "providers reload: backend acked"
            );
        }
        Ok(resp) => {
            tracing::warn!(
                target: "fleet-shell",
                status = %resp.status(),
                "providers reload: backend returned non-2xx"
            );
        }
        Err(e) => {
            tracing::warn!(
                target: "fleet-shell",
                error = %e,
                "providers reload: POST failed (config + keychain still updated; next boot will pick up the change)"
            );
        }
    }
}

/// Makes the app's backend resolve the signed-in user, which creates the
/// user's row on a first sign-in on this install. The account list the key
/// push asks for (`/api/internal/accounts/http?sub=`) is looked up by that
/// row, so a push before it existed sent no account keys. Does nothing when
/// nobody is signed in or the backend hasn't reported its bind; a failure is
/// logged, and the push goes on without the user's accounts. `api_token` is
/// this run's, which the backend asks every API request for.
pub async fn ensure_backend_user(api_token: &ApiToken) {
    if auth::get_user_id().await.is_none() {
        return;
    }
    let Some(port) = backend_ready::bound_port() else {
        return;
    };
    let Some(access_token) = auth::get_access_token(false)
        .await
        .and_then(|t| t.get("token")?.as_str().map(String::from))
    else {
        return;
    };
    let client = match fleetify_core::loopback::http_client_builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(target: "fleet-shell", error = %e, "couldn't build the HTTP client");
            return;
        }
    };
    if !touch_backend_user(&client, port, api_token.as_str(), &access_token).await {
        tracing::warn!(
            target: "fleet-shell",
            "the backend didn't resolve the signed-in user; their account keys load on the next reload"
        );
    }
}

/// `GET /api/auth/me` with the run's API token and the user's access token:
/// the backend resolves the user, creating the row on first sight. True when
/// it answered 2xx.
async fn touch_backend_user(
    client: &reqwest::Client,
    port: u16,
    api_token: &str,
    access_token: &str,
) -> bool {
    client
        .get(backend_ready::backend_url(port, "/api/auth/me"))
        .header(fleetify_backend::access::API_TOKEN_HEADER, api_token)
        .bearer_auth(access_token)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

/// Ask the backend which HTTP provider accounts the signed-in `user` (the
/// OIDC `sub`) has, then read each one's labeled key from the OS keychain.
/// Returns the `account_keys` array the reload endpoint folds into its
/// per-account cache: empty, with no request, when nobody is signed in, so a
/// sign-out clears it. Best-effort: any failure (backend not ready, no
/// accounts, keychain miss) yields an empty list so the System keys still
/// load.
async fn build_account_keys(
    client: &reqwest::Client,
    port: u16,
    secret: &str,
    user: Option<&str>,
) -> Vec<serde_json::Value> {
    let Some(user) = user else {
        return Vec::new();
    };
    let url = backend_ready::backend_url(port, "/api/internal/accounts/http");
    let resp = match client
        .get(&url)
        .query(&[("sub", user)])
        .header("X-Fleet-Internal", secret)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        _ => return Vec::new(),
    };
    let body: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Some(accounts) = body.get("accounts").and_then(|a| a.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for acc in accounts {
        let (Some(provider_id), Some(account_id)) = (
            acc.get("provider_id").and_then(|v| v.as_str()),
            acc.get("account_id").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        let is_default = acc
            .get("is_default")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // The labeled key is stored under `account = <account_id>` (System keys
        // use `account = <oidc-sub>`, handled by the legacy path above).
        if let Ok(Some(key)) = providers_link::read_secret(provider_id, account_id) {
            out.push(json!({
                "provider_id": provider_id,
                "account_id": account_id,
                "key": key,
                "is_default": is_default,
            }));
        }
    }
    out
}

/// Boot-time hydration: hydrate PROVIDER_KEYS *and* prime the
/// HttpHealthCache so the first chat turn doesn't see a "No API key"
/// error and Settings → Models doesn't flash a "Testing…" state.
///
/// Fire-and-forget. The app's start runs it only once the backend has reported its
/// bind and answered its health route; without that it sends nothing
/// (`backend_ready::bound_port`). The next user-driven IPC reruns
/// reload_backend, and the user can hit Test in Settings to refresh health
/// manually. No retry loop: the boot path stays simple.
pub async fn warm_providers_at_boot(data_dir: Option<&Path>) {
    let Some(port) = backend_ready::bound_port() else {
        tracing::warn!(
            target: "fleet-shell",
            "warm-health: the app's backend hasn't reported its bind; not sending anything"
        );
        return;
    };

    // 1) hydrate PROVIDER_KEYS from the keychain.
    reload_backend(data_dir).await;

    // 2) hit /api/internal/providers/warm-health to fan-out health
    //    probes against every keyed provider.
    // The shell's own secret, in this process's memory: the sidecars' one
    // doesn't open this route.
    let secret = fleetify_backend::services::internal_auth::shell_secret();
    let url = backend_ready::backend_url(port, "/api/internal/providers/warm-health");
    let client = match fleetify_core::loopback::http_client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(
                target: "fleet-shell",
                error = %e,
                "warm-health: couldn't build the HTTP client (next manual Test will refresh)"
            );
            return;
        }
    };
    match client
        .post(&url)
        .header("X-Fleet-Internal", secret)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            tracing::info!(target: "fleet-shell", "warm-health: backend acked");
        }
        Ok(r) => {
            tracing::warn!(
                target: "fleet-shell",
                status = %r.status(),
                "warm-health: backend returned non-2xx"
            );
        }
        Err(e) => {
            tracing::warn!(
                target: "fleet-shell",
                error = %e,
                "warm-health: POST failed (next manual Test will refresh)"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A stand-in backend that answers every request with no accounts and
    /// records each request line.
    async fn backend() -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                log.lock().unwrap().push(head);
                let body = r#"{"accounts":[]}"#;
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        (port, seen)
    }

    #[tokio::test]
    async fn the_backend_is_asked_for_the_signed_in_user_with_both_tokens() {
        let (port, seen) = backend().await;
        let client = fleetify_core::loopback::http_client_builder()
            .build()
            .unwrap();
        assert!(touch_backend_user(&client, port, "api-token", "access-token").await);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let head = seen[0].to_ascii_lowercase();
        assert!(head.starts_with("get /api/auth/me "), "{head}");
        assert!(
            head.contains("authorization: bearer access-token"),
            "{head}"
        );
        assert!(head.contains("x-fleetify-token: api-token"), "{head}");
    }

    #[tokio::test]
    async fn signed_out_no_account_keys_are_asked_for_or_sent() {
        let (port, seen) = backend().await;
        let client = fleetify_core::loopback::http_client_builder()
            .build()
            .unwrap();
        assert!(build_account_keys(&client, port, "s", None)
            .await
            .is_empty());
        assert!(seen.lock().unwrap().is_empty(), "asked the backend anyway");
    }

    #[tokio::test]
    async fn the_account_list_asked_for_is_the_signed_in_users() {
        let (port, seen) = backend().await;
        let client = fleetify_core::loopback::http_client_builder()
            .build()
            .unwrap();
        assert!(build_account_keys(&client, port, "s", Some("user 1"))
            .await
            .is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(
            seen[0].starts_with("GET /api/internal/accounts/http?sub=user+1 "),
            "{}",
            seen[0]
        );
        assert!(!seen[0].to_ascii_lowercase().contains("authorization:"));
    }
}
