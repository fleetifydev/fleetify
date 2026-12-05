//! The accounts table: listing, creating, renaming, deleting, the default.

use super::*;

/// The provider's main account id to pin a NEW session to — the non-System
/// default if one is set, else `None` (use System). Called at session creation
/// so the account is fixed for the session's life and its conversation history
/// always lives in the same config dir.
pub async fn default_account_for(
    pool: &SqlitePool,
    provider_id: &str,
    user_id: &str,
) -> Option<String> {
    match default_account_id(pool, provider_id, user_id).await {
        Some(d) if !is_system(Some(&d)) => Some(d),
        _ => None,
    }
}

/// Read the per-provider default-account override (any account id, or `None`
/// ⇒ System is default).
pub(super) async fn default_account_id(
    pool: &SqlitePool,
    provider_id: &str,
    user_id: &str,
) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT account_id FROM provider_default_account \
         WHERE provider_id = ? AND (user_id = ? OR user_id IS NULL) LIMIT 1",
    )
    .bind(provider_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

/// List every account for a provider — the synthetic System account first,
/// then the user's saved accounts (oldest first). `authenticated` is computed
/// for CLI accounts (indicator check vs. each home); HTTP `authenticated` is
/// left `false` here and resolved shell-side from keychain key presence.
pub async fn list(
    pool: &SqlitePool,
    provider_id: &str,
    user_id: &str,
) -> Result<Vec<AccountView>, AccountError> {
    let rows = sqlx::query_as::<_, Account>(
        "SELECT * FROM accounts WHERE provider_id = ? AND (user_id = ? OR user_id IS NULL) \
         ORDER BY created_at ASC",
    )
    .bind(provider_id)
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    let kind = default_kind(provider_id);
    // The default is whatever the override table says, else System.
    let default_id = default_account_id(pool, provider_id, user_id)
        .await
        .unwrap_or_else(|| SYSTEM_ACCOUNT_ID.to_string());

    // Every CLI account is checked at once: Claude Code and Codex answer
    // through their own status commands (~0.2 s each).
    let is_cli = matches!(kind, AccountKind::Cli);
    let discovered = discovered_config_dirs(provider_id);
    let system_check = async { is_cli && cli_authenticated(provider_id, Vec::new()).await };
    let discovered_checks = futures_util::future::join_all(
        discovered
            .iter()
            .map(|(_, dir)| cli_authenticated(provider_id, account_dir_env(provider_id, dir))),
    );
    let row_checks = futures_util::future::join_all(rows.iter().map(|r| async move {
        match (AccountKind::parse_kind(&r.kind), r.home_dir.as_deref()) {
            (AccountKind::Cli, Some(h)) => {
                cli_authenticated(provider_id, account_dir_env(provider_id, Path::new(h))).await
            }
            _ => false,
        }
    }));
    let (system_authed, discovered_authed, rows_authed) =
        tokio::join!(system_check, discovered_checks, row_checks);

    let mut out = Vec::with_capacity(rows.len() + discovered.len() + 1);
    // Synthetic System account. Its friendly label is the signed-in email.
    let system_email = friendly_label(provider_id, None);
    out.push(AccountView {
        id: SYSTEM_ACCOUNT_ID.to_string(),
        provider_id: provider_id.to_string(),
        label: system_email.clone().unwrap_or_else(|| "System".to_string()),
        detail: system_email.as_ref().map(|_| "System".to_string()),
        kind: kind.as_str().to_string(),
        is_default: default_id == SYSTEM_ACCOUNT_ID,
        authenticated: system_authed,
        system: true,
    });

    // Auto-detected sibling config dirs (e.g. ~/.claude-2, ~/.claude-3) the user
    // already created with CLAUDE_CONFIG_DIR. Not DB rows — id is `dir:<name>`.
    // The label is the dir's signed-in email; can be made default via override.
    for ((name, dir), authed) in discovered.into_iter().zip(discovered_authed) {
        let id = format!("{DISCOVERED_PREFIX}{name}");
        let email = friendly_label(provider_id, Some(&dir));
        out.push(AccountView {
            is_default: default_id == id,
            id,
            provider_id: provider_id.to_string(),
            label: email.clone().unwrap_or_else(|| name.clone()),
            detail: Some(name),
            kind: kind.as_str().to_string(),
            authenticated: authed,
            system: false,
        });
    }

    for (r, authenticated) in rows.into_iter().zip(rows_authed) {
        // For CLI accounts, prefer the signed-in email; keep the user's label as
        // the detail line so a renamed account still shows who it is.
        let email = match AccountKind::parse_kind(&r.kind) {
            AccountKind::Cli => r
                .home_dir
                .as_deref()
                .and_then(|h| friendly_label(provider_id, Some(Path::new(h)))),
            AccountKind::Http => None,
        };
        out.push(AccountView {
            is_default: default_id == r.id,
            label: email.clone().unwrap_or_else(|| r.label.clone()),
            detail: email.as_ref().map(|_| r.label.clone()),
            id: r.id,
            provider_id: r.provider_id,
            kind: r.kind,
            authenticated,
            system: false,
        });
    }
    Ok(out)
}

/// Create a new account row. For CLI accounts, also create the isolated HOME
/// dir so the login flow can write into it. Does NOT make it the default.
pub async fn create(
    pool: &SqlitePool,
    provider_id: &str,
    body: &AccountCreate,
    user_id: &str,
) -> Result<Account, AccountError> {
    let kind = body
        .kind
        .as_deref()
        .map(AccountKind::parse_kind)
        .unwrap_or_else(|| default_kind(provider_id));
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = chrono::Utc::now().to_rfc3339();

    let home_dir = match kind {
        AccountKind::Cli => {
            let dir = account_home_dir(provider_id, &id);
            // The home holds the account's sign-in: private, as is the
            // folder of all accounts.
            fleetify_core::private_fs::ensure_private_dir(&dir)?;
            if let Some(accounts) = dir.parent().and_then(Path::parent) {
                let _ = fleetify_core::private_fs::restrict_dir(
                    accounts,
                    fleetify_core::private_fs::Links::Skip,
                );
            }
            Some(dir.to_string_lossy().into_owned())
        }
        AccountKind::Http => None,
    };

    sqlx::query(
        "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
         VALUES (?,?,?,?,?,?,0,?)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(provider_id)
    .bind(body.label.trim())
    .bind(kind.as_str())
    .bind(&home_dir)
    .bind(&created_at)
    .execute(pool)
    .await?;

    Ok(Account {
        id,
        user_id: Some(user_id.to_string()),
        provider_id: provider_id.to_string(),
        label: body.label.trim().to_string(),
        kind: kind.as_str().to_string(),
        home_dir,
        is_default: false,
        created_at,
    })
}

/// Rename `user_id`'s account ([`owned`]). The System account cannot be
/// renamed.
pub async fn rename(
    pool: &SqlitePool,
    account_id: &str,
    label: &str,
    user_id: &str,
) -> Result<(), AccountError> {
    if is_system(Some(account_id)) {
        return Err(AccountError::SystemImmutable);
    }
    owned(pool, account_id, user_id).await?;
    let res = sqlx::query("UPDATE accounts SET label = ? WHERE id = ?")
        .bind(label.trim())
        .bind(account_id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AccountError::NotFound);
    }
    Ok(())
}

/// Count non-archived sessions still bound to an account.
async fn sessions_using(pool: &SqlitePool, account_id: &str) -> Result<usize, AccountError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sessions WHERE account_id = ? AND archived_at IS NULL",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await?;
    Ok(n as usize)
}

/// Delete `user_id`'s account ([`owned`]). Refuses (`InUse`) when a live
/// session references it unless `force`, in which case those sessions fall
/// back to System (`account_id = NULL`). Removes the CLI home dir; the HTTP
/// keychain entry is cleared shell-side by the IPC caller.
pub async fn delete(
    pool: &SqlitePool,
    account_id: &str,
    user_id: &str,
    force: bool,
) -> Result<(), AccountError> {
    if is_system(Some(account_id)) {
        return Err(AccountError::SystemImmutable);
    }
    let acc = owned(pool, account_id, user_id).await?;

    let in_use = sessions_using(pool, account_id).await?;
    if in_use > 0 {
        if !force {
            return Err(AccountError::InUse(in_use));
        }
        sqlx::query("UPDATE sessions SET account_id = NULL WHERE account_id = ?")
            .bind(account_id)
            .execute(pool)
            .await?;
    }

    // The isolated home goes first: it holds the account's sign-in. When it
    // was removed after the row with the error ignored, a locked file (a
    // CLI still running on Windows) left the credentials on disk with no
    // account in the app to delete them through. Now the account stays,
    // and deleting it again finishes the job. A home already gone is fine.
    if let Some(home) = acc.home_dir.clone() {
        let removed = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(home))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)));
        match removed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AccountError::Io(e)),
        }
    }

    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Make `account_id` the provider's default. Works for ANY account the user
/// may use ([`usable_by`]) — System, a discovered `dir:.claude-2`, or one of
/// their managed accounts — by upserting the per-provider override row (one
/// per user+provider).
pub async fn set_default(
    pool: &SqlitePool,
    provider_id: &str,
    account_id: &str,
    user_id: &str,
) -> Result<(), AccountError> {
    usable_by(pool, Some(account_id), user_id).await?;
    sqlx::query(
        "INSERT INTO provider_default_account (user_id, provider_id, account_id) \
         VALUES (?, ?, ?) \
         ON CONFLICT(user_id, provider_id) DO UPDATE SET account_id = excluded.account_id",
    )
    .bind(user_id)
    .bind(provider_id)
    .bind(account_id)
    .execute(pool)
    .await?;
    Ok(())
}
