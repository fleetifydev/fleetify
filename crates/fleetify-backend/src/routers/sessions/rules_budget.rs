//! A session's budget and its rules file.

use super::*;

#[derive(Deserialize)]
pub(super) struct BudgetBody {
    budget_limit: Option<f64>,
}

pub(super) async fn set_budget(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(b): Json<BudgetBody>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    sqlx::query("UPDATE sessions SET budget_limit = ? WHERE id = ?")
        .bind(b.budget_limit)
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&id)
        .fetch_one(&st.auth.pool)
        .await?;
    Ok(Json(
        json!({"ok": true, "budget_limit": s.budget_limit, "budget_used": s.budget_used}),
    ))
}

// ── per-session rules ────────────────────────────────────────────────
#[derive(Deserialize)]
pub(super) struct RulesBody {
    #[serde(default)]
    rules: String,
}

/// `GET /api/sessions/{id}/rules` — the session's current rule text (or "").
pub(super) async fn get_session_rules(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    Ok(Json(
        json!({ "rules": s.session_rules.unwrap_or_default() }),
    ))
}

/// `PUT /api/sessions/{id}/rules` — persist the session's rule text and
/// materialize it (or strip it, when empty) into the session's working-dir
/// rule file for its provider, so the CLI reads it automatically on next spawn.
pub(super) async fn set_session_rules(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(b): Json<RulesBody>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let rules = b.rules.trim().to_string();
    apply_session_rules(&s, &rules);
    let stored: Option<String> = (!rules.is_empty()).then(|| rules.clone());
    sqlx::query("UPDATE sessions SET session_rules = ? WHERE id = ?")
        .bind(&stored)
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    Ok(Json(
        json!({ "ok": true, "rules": stored.unwrap_or_default() }),
    ))
}

/// The working directory a session's provider spawns in (mirrors chat.rs:
/// worktree checkout when present, else the in-place project path).
fn session_workdir(s: &Session) -> Option<std::path::PathBuf> {
    // A `docker-attach` session's files live inside a container, so a host
    // `std::fs::write` against `docker://abc/work/CLAUDE.md` creates a literal
    // `docker:` directory on Windows and silently no-ops elsewhere — the rule
    // never applies and nothing says so. `docker-run` keeps a host workspace
    // (it bind-mounts one), so rule files land correctly there and the
    // container sees them through the mount.
    if !s.has_host_workspace() {
        return None;
    }
    let dir = s
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| s.project_path.clone());
    (!dir.trim().is_empty()).then(|| std::path::PathBuf::from(dir))
}

/// Materialize (or strip, when `rules` is empty) the session rule into its
/// working-dir rule file for the session's provider. Best-effort: filesystem
/// errors are swallowed — the DB row is the source of truth and the next spawn
/// re-applies. The block is keyed by session id so it coexists with the user's
/// own project rule file and any sibling session in the same in-place dir.
pub(super) fn apply_session_rules(s: &Session, rules: &str) {
    use crate::services::plugins::rule_merge::{self, RuleMergeRecord};

    let Some(dir) = session_workdir(s) else {
        return;
    };
    // `s.tool` is already the canonical provider id (migrations keep it current).
    let provider = s.tool.clone();
    let slug = format!("session-{}", s.id);

    // Cursor: a project-scoped standalone `.cursor/rules/<slug>.mdc`.
    if provider == "cursor-cli" {
        let mdc = dir
            .join(".cursor")
            .join("rules")
            .join(format!("{slug}.mdc"));
        if rules.is_empty() {
            let _ = std::fs::remove_file(&mdc);
        } else if mdc
            .parent()
            .is_some_and(|p| std::fs::create_dir_all(p).is_ok())
        {
            let body = format!(
                "---\ndescription: Session rule\nalwaysApply: true\n---\n\n{}\n",
                rules.trim_end()
            );
            let _ = std::fs::write(&mdc, body);
        }
        return;
    }

    // Everything else: a slug-fenced block merged into the project rule file.
    let Some(file) = rule_merge::project_rule_file(&provider, &dir) else {
        return;
    };
    if rules.is_empty() {
        rule_merge::unmaterialize_rule(&RuleMergeRecord {
            provider,
            file: file.to_string_lossy().into_owned(),
            slug,
        });
    } else {
        let _ = rule_merge::write_block(&provider, &slug, rules, &file);
    }
}
