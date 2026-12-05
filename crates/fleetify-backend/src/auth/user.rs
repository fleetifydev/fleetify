//! The Fleetify user a validated token belongs to, created on first sign-in.

use super::*;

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
