//! A session's memory entries and the agent memory files of its folder.

use super::*;

/// The CLAUDE.md memory files that govern a session: the project CLAUDE.md (in
/// the session cwd) and the user-global ~/.claude/CLAUDE.md. Missing files are
/// omitted. Distinct from `get_memory` (the session_memory notes table).
pub(super) fn collect_claude_memory_files(cwd: &str, home: &str) -> Vec<Value> {
    let mut candidates: Vec<(std::path::PathBuf, &str)> = Vec::new();
    if !cwd.is_empty() {
        candidates.push((std::path::Path::new(cwd).join("CLAUDE.md"), "project"));
    }
    if !home.is_empty() {
        candidates.push((
            std::path::Path::new(home).join(".claude").join("CLAUDE.md"),
            "user",
        ));
    }
    let mut out: Vec<Value> = Vec::new();
    for (path, scope) in candidates {
        if let Ok(content) = std::fs::read_to_string(&path) {
            out.push(json!({
                "path": path.to_string_lossy(),
                "content": trunc(&content, 20_000),
                "scope": scope,
            }));
        }
    }
    out
}

/// `GET /api/sessions/{id}/memory-files` — the CLAUDE.md memory files governing
/// the session (project + user-global). Distinct from `/memory` (session_memory).
pub(super) async fn get_memory_files(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let cwd = s
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| s.project_path.clone());
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let files = collect_claude_memory_files(&cwd, &home);
    Ok(Json(json!({ "files": files })))
}

/// The most notes [`list_session_memory`] returns.
pub(crate) const MEMORY_LIST_MAX: i64 = 200;

/// The memory session `s` sees, newest first: its own notes, and those any
/// session of the same user on the same project saved
/// (`from_other_session`). Another user's sessions on that folder share
/// nothing. At most `limit` notes, `limit` held to 1..=[`MEMORY_LIST_MAX`].
///
/// The window reads it here (`GET /api/sessions/{id}/memory`), the memory
/// sidecar's `recall` through `GET /api/internal/memory`.
pub(crate) async fn list_session_memory(
    pool: &sqlx::SqlitePool,
    s: &Session,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    let rows: Vec<(String, String, String, String, String, String, String)> = sqlx::query_as(
        "SELECT id,session_id,title,content,kind,created_at,created_by \
             FROM session_memory WHERE session_id = ? \
             OR (project_path IS NOT NULL AND project_path = ? \
                 AND session_id IN (SELECT id FROM sessions WHERE user_id IS ?)) \
             ORDER BY created_at DESC LIMIT ?",
    )
    .bind(&s.id)
    .bind(&s.project_path)
    .bind(&s.user_id)
    .bind(limit.clamp(1, MEMORY_LIST_MAX))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(rid, sid, title, content, kind, created_at, by)| {
            json!({"id": rid, "title": title, "content": content, "kind": kind,
                   "created_at": created_at, "created_by": by,
                   "from_other_session": sid != s.id})
        })
        .collect())
}

/// Save a note in session `s`'s memory and return it. `created_by` says who
/// wrote it: `user` from the window (`POST /api/sessions/{id}/memory`),
/// `agent` from the memory sidecar's `remember` (`POST /api/internal/memory`).
///
/// The title and content are trimmed, and either one empty is a 400; they
/// are cut to 300 and 4000 characters. A kind outside [`MEMORY_KINDS`] is
/// saved as `note`. The note carries the session's project, so every
/// session on that project recalls it.
pub(crate) async fn add_session_memory(
    pool: &sqlx::SqlitePool,
    s: &Session,
    title: &str,
    content: &str,
    kind: &str,
    created_by: &str,
) -> Result<Value, ApiError> {
    let title = title.trim();
    let content = content.trim();
    if title.is_empty() || content.is_empty() {
        return Err(ApiError::BadRequest(
            "title and content are required".into(),
        ));
    }
    let mut kind = kind.trim().to_lowercase();
    if !MEMORY_KINDS.contains(&kind.as_str()) {
        kind = "note".into();
    }
    let rid = uuid::Uuid::new_v4().to_string();
    let created = chrono::Utc::now().to_rfc3339();
    let pp: Option<&str> = if s.project_path.is_empty() {
        None
    } else {
        Some(s.project_path.as_str())
    };
    let title_t = trunc(title, 300);
    let content_t = trunc(content, 4000);
    sqlx::query(
        "INSERT INTO session_memory (id,session_id,project_path,title,content,kind,created_at,created_by) \
         VALUES (?,?,?,?,?,?,?,?)",
    )
    .bind(&rid)
    .bind(&s.id)
    .bind(pp)
    .bind(title_t.as_str())
    .bind(content_t.as_str())
    .bind(&kind)
    .bind(&created)
    .bind(created_by)
    .execute(pool)
    .await?;
    Ok(json!({"id": rid, "title": title_t, "content": content_t,
        "kind": kind, "created_at": created, "created_by": created_by}))
}

pub(super) async fn get_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let notes = list_session_memory(&st.auth.pool, &s, MEMORY_LIST_MAX).await?;
    Ok(Json(Value::Array(notes)))
}

#[derive(Deserialize)]
pub(super) struct MemCreate {
    title: String,
    content: String,
    #[serde(default = "note_kind")]
    kind: String,
}

fn note_kind() -> String {
    "note".into()
}

pub(super) async fn create_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(b): Json<MemCreate>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let note = add_session_memory(&st.auth.pool, &s, &b.title, &b.content, &b.kind, "user").await?;
    Ok(Json(note))
}

#[derive(Deserialize)]
pub(super) struct MemUpdate {
    title: Option<String>,
    content: Option<String>,
    kind: Option<String>,
}

pub(super) async fn update_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path((id, item)): Path<(String, String)>,
    Json(b): Json<MemUpdate>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let exists: Option<(String,)> =
        sqlx::query_as("SELECT id FROM session_memory WHERE id = ? AND session_id = ?")
            .bind(&item)
            .bind(&id)
            .fetch_optional(&st.auth.pool)
            .await?;
    if exists.is_none() {
        return Err(ApiError::NotFound("Memory item not found".into()));
    }
    if let Some(t) = b.title.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        sqlx::query("UPDATE session_memory SET title = ? WHERE id = ?")
            .bind(trunc(t, 300))
            .bind(&item)
            .execute(&st.auth.pool)
            .await?;
    }
    if let Some(c) = b
        .content
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        sqlx::query("UPDATE session_memory SET content = ? WHERE id = ?")
            .bind(trunc(c, 4000))
            .bind(&item)
            .execute(&st.auth.pool)
            .await?;
    }
    if let Some(k) = b.kind.as_ref().map(|s| s.trim().to_lowercase()) {
        if MEMORY_KINDS.contains(&k.as_str()) {
            sqlx::query("UPDATE session_memory SET kind = ? WHERE id = ?")
                .bind(&k)
                .bind(&item)
                .execute(&st.auth.pool)
                .await?;
        }
    }
    let r: (String, String, String, String, String, String) = sqlx::query_as(
        "SELECT id,title,content,kind,created_at,created_by FROM session_memory WHERE id = ?",
    )
    .bind(&item)
    .fetch_one(&st.auth.pool)
    .await?;
    Ok(Json(
        json!({"id": r.0, "title": r.1, "content": r.2, "kind": r.3,
        "created_at": r.4, "created_by": r.5}),
    ))
}

pub(super) async fn delete_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path((id, item)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let res = sqlx::query("DELETE FROM session_memory WHERE id = ? AND session_id = ?")
        .bind(&item)
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound("Memory item not found".into()));
    }
    Ok(Json(json!({"ok": true})))
}
