//! A session's activity, changed files and working diff.

use super::*;

// ── activity / files / memory (pure DB, faithful) ───────────────────
#[derive(Deserialize)]
pub(super) struct ActivityQ {
    kind: Option<String>,
    #[serde(default = "fifty")]
    limit: i64,
}

fn fifty() -> i64 {
    50
}

pub(super) async fn get_activity(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(q): Query<ActivityQ>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let limit = q.limit.clamp(1, 500);
    let rows: Vec<(String, String, String, String, Option<String>)> = if let Some(k) = &q.kind {
        sqlx::query_as(
            "SELECT id,kind,summary,ts,payload_json FROM session_activity \
             WHERE session_id = ? AND kind = ? ORDER BY ts DESC LIMIT ?",
        )
        .bind(&id)
        .bind(k)
        .bind(limit)
        .fetch_all(&st.auth.pool)
        .await?
    } else {
        sqlx::query_as(
            "SELECT id,kind,summary,ts,payload_json FROM session_activity \
             WHERE session_id = ? ORDER BY ts DESC LIMIT ?",
        )
        .bind(&id)
        .bind(limit)
        .fetch_all(&st.auth.pool)
        .await?
    };
    let out: Vec<Value> = rows
        .into_iter()
        .map(|(rid, kind, summary, ts, payload)| {
            let mut o = json!({"id": rid, "kind": kind, "summary": summary, "ts": ts});
            if let Some(p) = payload {
                if let Ok(v) = serde_json::from_str::<Value>(&p) {
                    o["payload"] = v;
                }
            }
            o
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

pub(super) async fn get_files(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT kind, summary FROM session_activity WHERE session_id = ? \
         AND kind IN ('file_edit','file_read') ORDER BY ts DESC LIMIT 2000",
    )
    .bind(&id)
    .fetch_all(&st.auth.pool)
    .await?;
    use std::collections::HashMap;
    let mut agg: HashMap<String, (i64, i64)> = HashMap::new();
    for (kind, path) in rows {
        if path.is_empty() {
            continue;
        }
        let e = agg.entry(path).or_insert((0, 0));
        if kind == "file_edit" {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
    }
    let mut files: Vec<Value> = agg
        .into_iter()
        .map(|(p, (ed, rd))| json!({"path": p, "edits": ed, "reads": rd}))
        .collect();
    files.truncate(50);
    Ok(Json(Value::Array(files)))
}

pub(super) struct WorkingDiff {
    pub(super) diff: String,
    pub(super) file_count: usize,
    pub(super) is_repo: bool,
}

/// Working-tree (uncommitted, tracked) diff via the `git` CLI. Empty cwd or a
/// non-repo returns `is_repo: false`; diff text is capped so the card stays sane.
pub(super) async fn git_working_diff(cwd: &str) -> WorkingDiff {
    if cwd.is_empty() {
        return WorkingDiff {
            diff: String::new(),
            file_count: 0,
            is_repo: false,
        };
    }
    let dir = Some(std::path::Path::new(cwd));
    let git = |args: &'static [&'static str]| async move {
        fleetify_core::git::tokio_command(dir, args)
            .await?
            .output()
            .await
    };
    let inside = git(&["rev-parse", "--is-inside-work-tree"])
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !inside {
        return WorkingDiff {
            diff: String::new(),
            file_count: 0,
            is_repo: false,
        };
    }
    let mut diff = git(&["diff"])
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    const CAP: usize = 100_000;
    if diff.len() > CAP {
        diff = format!("{}\n… (diff truncated)", trunc(&diff, CAP));
    }
    let file_count = git(&["diff", "--name-only"])
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0);
    WorkingDiff {
        diff,
        file_count,
        is_repo: true,
    }
}

/// `GET /api/sessions/{id}/diff` — the session's working-tree git diff, rendered
/// as a card. Worktree-aware (uses `worktree_path` when set, else `project_path`).
pub(super) async fn get_diff(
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
    let r = git_working_diff(&cwd).await;
    Ok(Json(json!({
        "diff": r.diff,
        "file_count": r.file_count,
        "is_repo": r.is_repo,
        "cwd": cwd,
    })))
}
