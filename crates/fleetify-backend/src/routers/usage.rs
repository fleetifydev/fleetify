//! What each agent account is, before any session runs on it: signed in or not, billed on a
//! subscription or per use, and its plan. Read from each account's own CLI, run with that
//! account's environment (`CLAUDE_CONFIG_DIR` / `CODEX_HOME`), so the renderer knows how to show an
//! agent's use from the start instead of waiting for it to run (`bridges/usage.rs` has the parsers).
//! Mounted under `/api`: `GET /api/usage/accounts`.

use std::time::Duration;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::bridges::usage::{parse_claude_auth_status, parse_codex_login_status, AccountAuth};
use crate::routers::{ApiError, AppState};
use crate::services::agents::accounts;

pub fn router() -> Router<AppState> {
    Router::new().route("/usage/accounts", get(list_account_auth))
}

/// The CLIs this reads, as (catalog id, the id usage events name it by, binary, arguments).
const AGENTS: [(&str, &str, &str, &[&str]); 2] = [
    (
        "claude-code",
        "claude",
        "claude",
        &["auth", "status", "--json"],
    ),
    ("codex-cli", "codex", "codex", &["login", "status"]),
];

/// One account's sign-in, from its CLI. Bounded: a CLI that hangs or fails only means "not known".
async fn read_auth(
    provider: &str,
    bin: &str,
    args: &[&str],
    env: &[(String, String)],
) -> Option<AccountAuth> {
    // no console window on Windows
    let mut cmd = fleetify_core::process::tokio_command(bin);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    crate::bridges::apply_clean_path(&mut cmd);
    crate::bridges::account_env::apply_to_command(&mut cmd, env);
    let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
        .await
        .ok()?
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    match provider {
        "claude" => {
            let v: Value =
                serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
            Some(parse_claude_auth_status(&v))
        }
        _ => Some(parse_codex_login_status(&text)),
    }
}

async fn list_account_auth(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>, ApiError> {
    let mut jobs = Vec::new();
    for (catalog, provider, bin, args) in AGENTS {
        // an agent that is not installed has no accounts to read
        let Ok(path) = which::which(bin) else {
            continue;
        };
        let bin_path = path.to_string_lossy().to_string();
        let list = accounts::list(&st.auth.pool, catalog, &user.id)
            .await
            .unwrap_or_default();
        for acc in list {
            let env = accounts::resolve_env(&st.auth.pool, catalog, Some(&acc.id), &user.id).await;
            let bin_path = bin_path.clone();
            jobs.push(async move {
                let auth = read_auth(provider, &bin_path, args, &env).await;
                json!({
                    "provider": provider,
                    "provider_id": catalog,
                    "account": acc.id,
                    "label": acc.label,
                    "is_default": acc.is_default,
                    "known": auth.is_some(),
                    "auth": auth,
                })
            });
        }
    }
    let accounts = futures_util::future::join_all(jobs).await;
    Ok(Json(json!({ "accounts": accounts })))
}
