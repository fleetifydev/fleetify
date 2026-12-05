//! What the session's agent has on disk: history, hooks, commands,
//! skills, and its earlier sessions.

use super::*;

// ── Phase 2/3 subsystems — faithful shape, explicit deferral ─────────
pub(super) async fn claude_history(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    // Two required fields. When either is missing the renderer's
    // resume picker silently falls back to the DB messages endpoint.
    let (Some(claude_sid), false) = (s.claude_session_id.as_deref(), s.project_path.is_empty())
    else {
        return Ok(Json(json!([])));
    };
    let project_path = s.project_path.clone();
    let claude_sid_owned = claude_sid.to_string();
    // Parsing JSONL can blow past several MB on long sessions — read
    // + decode runs on a blocking pool so the axum task keeps serving
    // other requests. Faithful with the Python `asyncio.to_thread`.
    let messages = tokio::task::spawn_blocking(move || {
        // Two-stage lookup so a resume from ANY account's history works:
        //  1) Same-project, primary `~/.claude` (legacy fast path).
        //  2) Global walk across `~/.claude*/projects/*/<id>.jsonl` —
        //     the picker now surfaces transcripts from sibling accounts
        //     (".claude-2", ".claude-3"), and the original path-scoped
        //     lookup couldn't find them.
        if let Some(project_dir) =
            crate::services::claude_history::find_claude_project_dir(&project_path)
        {
            let jsonl = project_dir.join(format!("{claude_sid_owned}.jsonl"));
            if jsonl.exists() {
                return crate::services::claude_history::parse_jsonl(&jsonl);
            }
        }
        if let Some(jsonl) = crate::services::claude_history::find_jsonl_anywhere(&claude_sid_owned)
        {
            return crate::services::claude_history::parse_jsonl(&jsonl);
        }
        Vec::new()
    })
    .await
    .unwrap_or_default();
    let v: Vec<Value> = messages
        .into_iter()
        .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
        .collect();
    Ok(Json(Value::Array(v)))
}

pub(super) async fn list_hooks(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let provider = s.tool.as_str();
    if !matches!(provider, "claude-code" | "codex-cli") {
        return Ok(Json(json!({ "items": [] })));
    }
    let home = std::path::PathBuf::from(
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into()),
    );
    let project = if s.project_path.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(&s.project_path))
    };
    let items = crate::services::provider_inspector::list_hooks_for_provider(
        provider,
        &home,
        project.as_deref(),
    );
    let v: Vec<Value> = items
        .into_iter()
        .map(|x| serde_json::to_value(x).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "items": v })))
}

pub(super) async fn list_commands(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let provider = s.tool.as_str();
    if !matches!(provider, "claude-code" | "codex-cli") {
        return Ok(Json(json!({ "items": [] })));
    }
    let home = std::path::PathBuf::from(
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into()),
    );
    let project = if s.project_path.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(&s.project_path))
    };
    let items = crate::services::provider_inspector::list_commands_for_provider(
        provider,
        &home,
        project.as_deref(),
    );
    let v: Vec<Value> = items
        .into_iter()
        .map(|x| serde_json::to_value(x).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "items": v })))
}

/// `/sessions/{id}/skills` — provider-aware skill scan via
/// services::provider_inspector. Claude / Codex each have
/// their own directory matrix (user, project, system tiers); unknown
/// tools return `{items: []}`.
pub(super) async fn list_skills(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let provider = s.tool.as_str();
    if !matches!(provider, "claude-code" | "codex-cli") {
        return Ok(Json(json!({ "items": [] })));
    }
    let home = std::path::PathBuf::from(
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into()),
    );
    let project = if s.project_path.is_empty() {
        None
    } else {
        Some(std::path::PathBuf::from(&s.project_path))
    };
    let items = crate::services::provider_inspector::list_skills_for_provider(
        provider,
        &home,
        project.as_deref(),
    );
    let v: Vec<Value> = items
        .into_iter()
        .map(|x| serde_json::to_value(x).unwrap_or(Value::Null))
        .collect();
    Ok(Json(json!({ "items": v })))
}

#[derive(Deserialize)]
pub(super) struct PathQ {
    path: String,
}

#[derive(Deserialize)]
pub(super) struct OptionalPathQ {
    #[serde(default)]
    path: Option<String>,
}

pub(super) async fn list_claude_sessions(
    AuthUser(_u): AuthUser,
    Query(q): Query<OptionalPathQ>,
) -> Json<Value> {
    // Multi-account, multi-project: walk every `~/.claude*` config dir AND
    // every project inside it so the resume picker shows the user's full
    // Claude conversation history across accounts. Pass a non-empty `path`
    // query param to filter to a single project (legacy back-compat).
    let project_path = q.path.and_then(|p| {
        let t = p.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    });
    let rows = tokio::task::spawn_blocking(move || {
        crate::services::claude_history::scan_sessions_all_accounts(project_path.as_deref())
    })
    .await
    .unwrap_or_default();
    let v: Vec<Value> = rows
        .into_iter()
        .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
        .collect();
    Json(Value::Array(v))
}

pub(super) async fn list_codex_sessions(
    AuthUser(_u): AuthUser,
    Query(q): Query<PathQ>,
) -> Json<Value> {
    if q.path.trim().is_empty() {
        return Json(json!([]));
    }
    let path = q.path.clone();
    let rows = tokio::task::spawn_blocking(move || {
        crate::services::provider_sessions::list_codex_sessions(&path)
    })
    .await
    .unwrap_or_default();
    let v: Vec<Value> = rows
        .into_iter()
        .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
        .collect();
    Json(Value::Array(v))
}
