//! Checking a Cloudflare Workers AI token and account.

use super::*;

/// Result of verifying a Cloudflare Workers AI token against an account.
pub(crate) struct CfVerify {
    pub valid: bool,
    pub error: Option<String>,
}

/// Verify a Cloudflare token can run Workers AI on a specific account.
///
/// The token this card mints is scoped to *Workers AI only*, which means it
/// lacks the account-listing permission: `GET /accounts` returns an empty
/// list, so the account can't be auto-discovered. Instead the user copies
/// their Account ID by hand (Cloudflare's own REST API quickstart does the
/// same) and we validate the pair against the native Workers AI model catalog
/// (`GET /accounts/{id}/ai/models/search`). A 200/`success` means the token
/// has Workers AI read on that account; a wrong id or a token missing the
/// permission both 403 with code 10000 ("Authentication error"). No inference
/// is run, so verifying is free.
///
/// `base` is the API root (`https://api.cloudflare.com` in prod; a wiremock
/// URI in tests) so the network calls are injectable.
pub(crate) async fn cf_verify_workers_ai(base: &str, token: &str, account_id: &str) -> CfVerify {
    let token = token.trim();
    let account_id = account_id.trim();
    if token.is_empty() {
        return CfVerify {
            valid: false,
            error: Some("empty token".into()),
        };
    }
    if account_id.is_empty() {
        return CfVerify {
            valid: false,
            error: Some("Account ID is required.".into()),
        };
    }
    let client = match fleetify_core::tls::http_client_builder()
        .timeout(Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return CfVerify {
                valid: false,
                error: Some(e.to_string()),
            }
        }
    };
    let base = base.trim_end_matches('/');
    // 1) Is the token itself active? Surfaces a clear "bad token" message,
    //    distinct from the "bad account / missing permission" case below.
    let active = match client
        .get(format!("{base}/client/v4/user/tokens/verify"))
        .bearer_auth(token)
        .send()
        .await
    {
        Ok(r) => {
            let v: Value = r.json().await.unwrap_or_else(|_| json!({}));
            v.get("result")
                .and_then(|x| x.get("status"))
                .and_then(|s| s.as_str())
                == Some("active")
        }
        Err(e) => {
            return CfVerify {
                valid: false,
                error: Some(format!("verify failed: {e}")),
            }
        }
    };
    if !active {
        return CfVerify {
            valid: false,
            error: Some("Token is not valid or active.".into()),
        };
    }
    // 2) Can the token read Workers AI on this account? Listing the model
    //    catalog is cheap (no inference). A non-success response means a wrong
    //    Account ID or a token without the Workers AI permission.
    match client
        .get(format!(
            "{base}/client/v4/accounts/{account_id}/ai/models/search?per_page=1"
        ))
        .bearer_auth(token)
        .send()
        .await
    {
        Ok(r) => {
            let http_ok = r.status().is_success();
            let v: Value = r.json().await.unwrap_or_else(|_| json!({}));
            let success = http_ok && v.get("success").and_then(|s| s.as_bool()).unwrap_or(false);
            if success {
                CfVerify {
                    valid: true,
                    error: None,
                }
            } else {
                CfVerify {
                    valid: false,
                    error: Some(
                        "Token can't access Workers AI on this account — check the \
                         Account ID and that the token has Workers AI permissions."
                            .into(),
                    ),
                }
            }
        }
        Err(e) => CfVerify {
            valid: false,
            error: Some(format!("Workers AI check failed: {e}")),
        },
    }
}

#[derive(serde::Deserialize)]
pub(super) struct CloudflareVerifyBody {
    token: String,
    #[serde(default)]
    account_id: String,
}

/// `POST /providers/cloudflare/verify` — body `{ "token": "…", "account_id":
/// "…" }`. Local-only (renderer hits 127.0.0.1); the token is verified against
/// the Workers AI catalog for the given account, never persisted here (the
/// renderer stores it via `providers_set_key` + `set_cloudflare_account_id`
/// after a successful verify). Returns `{ valid, error? }`.
pub(super) async fn cloudflare_verify(Json(body): Json<CloudflareVerifyBody>) -> Json<Value> {
    let r = cf_verify_workers_ai("https://api.cloudflare.com", &body.token, &body.account_id).await;
    Json(json!({ "valid": r.valid, "error": r.error }))
}
