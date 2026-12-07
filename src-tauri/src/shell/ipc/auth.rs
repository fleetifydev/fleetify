//! Sign-in commands behind `window.fleetify`, and the backend API token.

use crate::shell::{auth, github_link};

#[tauri::command]
pub async fn auth_sign_in(app: tauri::AppHandle) -> serde_json::Value {
    match auth::sign_in().await {
        Ok(t) => {
            let user = auth::userinfo().await.ok();
            // In the background: the keychain reads shouldn't hold up the
            // window's answer.
            tauri::async_runtime::spawn(async move { identity_changed(&app).await });
            serde_json::json!({ "ok": true, "user": user, "expiresAt": t.expires_at })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e.message, "kind": e.kind }),
    }
}

#[tauri::command]
pub async fn auth_sign_out(app: tauri::AppHandle) -> serde_json::Value {
    auth::sign_out().await;
    identity_changed(&app).await;
    serde_json::json!({ "ok": true })
}

/// After a sign-in or a sign-out: the backend still holds the previous
/// user's provider keys, router keys, GitHub clone token and connections to
/// their servers. Clears the token, closes those connections, then pushes
/// the keys and routers of whoever is signed in now, which is none after a
/// sign-out, and the new user's clone token.
pub(crate) async fn identity_changed(app: &tauri::AppHandle) {
    fleetify_backend::services::clone::set_github_token(None);
    fleetify_backend::services::mcp::github::clear();
    // On a first sign-in the backend has no row for the user until it sees
    // their token; the account keys pushed next are looked up by that row.
    crate::shell::providers_setup::ensure_backend_user(app).await;
    // After the user's row exists: the backend keeps that user's servers.
    crate::shell::ipc::remote::close_other_accounts_servers().await;
    crate::shell::providers_setup::reload_backend(app).await;
    crate::shell::routing_setup::reload_backend(app).await;
    if auth::get_user_id().await.is_some() {
        github_link::push_clone_token().await;
    }
}

#[tauri::command]
pub async fn auth_userinfo() -> serde_json::Value {
    auth::userinfo().await.unwrap_or(serde_json::Value::Null)
}

#[tauri::command]
pub async fn auth_get_access_token(force: Option<bool>) -> serde_json::Value {
    match auth::get_access_token(force.unwrap_or(false)).await {
        Some(v) => v,
        None => serde_json::Value::Null,
    }
}

#[tauri::command]
pub async fn auth_get_state(app: tauri::AppHandle) -> serde_json::Value {
    let check = auth::get_state().await;
    if check.signed_out {
        // The sign-in server refused the saved sign-in: as for a sign-out,
        // the backend lets go of that user's keys and clone token.
        identity_changed(&app).await;
    }
    check.state
}

// ── window.fleetify.getApiToken ───────────────────────────────────
// This run's backend API token: setup (lib.rs) generates it, manages it and
// passes it to the embedded backend. The renderer asks for it here.

#[tauri::command]
pub fn backend_api_token(token: tauri::State<'_, fleetify_backend::access::ApiToken>) -> String {
    token.as_str().to_owned()
}

#[cfg(test)]
mod tests {
    /// The body of `fn <name>` in this file, whitespace removed: from its
    /// signature to the next top-level item.
    fn fn_body(name: &str) -> String {
        let source: String = include_str!("auth.rs").split_whitespace().collect();
        let start = source
            .find(&format!("pubasyncfn{name}("))
            .or_else(|| source.find(&format!("asyncfn{name}(")))
            .unwrap_or_else(|| panic!("no fn {name}"));
        let rest = &source[start..];
        let end = rest[1..]
            .find("#[tauri::command]")
            .or_else(|| rest[1..].find("///"))
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        rest[..end].to_string()
    }

    #[test]
    fn a_sign_out_after_a_failed_refresh_also_replaces_what_the_backend_holds() {
        let call = format!("{}(&app).await", "identity_changed");
        assert!(
            fn_body("auth_get_state").contains(&call),
            "auth_get_state must run identity_changed when it signs out"
        );
    }

    #[test]
    fn a_sign_in_makes_the_backend_know_the_user_before_the_key_push() {
        let effects = fn_body("identity_changed");
        let ensure = effects
            .find(&format!("providers_setup::{}(app)", "ensure_backend_user"))
            .expect("identity_changed makes the backend resolve the user");
        let push = effects
            .find(&format!("providers_setup::{}(app)", "reload_backend"))
            .unwrap();
        assert!(
            ensure < push,
            "the user must exist before the account keys are asked for"
        );
    }

    #[test]
    fn signing_in_or_out_replaces_what_the_backend_holds_for_the_previous_user() {
        // Built at run time, so this test never matches itself.
        let call = format!("{}(&app).await", "identity_changed");
        assert!(fn_body("auth_sign_out").contains(&call), "sign-out");
        assert!(fn_body("auth_sign_in").contains(&call), "sign-in");
        let effects = fn_body("identity_changed");
        for step in [
            format!("clone::{}(None)", "set_github_token"),
            format!("providers_setup::{}(app)", "reload_backend"),
            format!("routing_setup::{}(app)", "reload_backend"),
        ] {
            assert!(effects.contains(&step), "identity_changed must run {step}");
        }
    }
}
