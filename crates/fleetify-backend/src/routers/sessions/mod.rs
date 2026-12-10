//! Faithful port of `app/routers/sessions.py`. Interactive core
//! (CRUD/lifecycle/fork/clear/drafts/budget/memory/activity/files/detail/
//! stats-bulk) is exact, pure-sqlx. Endpoints needing Phase 2/3 subsystems
//! (worktree/git/gh/provider-inspector/native-history scans) return the
//! faithful JSON *shape* with an explicit Phase marker (the React UI
//! degrades gracefully — empty resume/repo lists, etc.) — honest, not silent.

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::models::memory::MEMORY_KINDS;
use crate::models::message::Message;
use crate::models::session::{Session, SessionCreate, SessionUpdate};
use crate::routers::{ApiError, AppState};
use crate::services::cli_sessions::{self, reconcile, LinkedPatch};
use crate::session_manager::SessionManager;

mod agent_catalog;
mod create;
mod crud;
mod delete;
mod detail_stats;
mod inspect;
mod lifecycle;
mod memory;
mod remote_attachments;
mod repos;
mod rules_budget;
mod spawn_card;

use agent_catalog::*;
use create::*;
use crud::*;
use delete::*;
use detail_stats::*;
use inspect::*;
use lifecycle::*;
pub(crate) use memory::*;
use remote_attachments::*;
use repos::*;
use rules_budget::*;
use spawn_card::*;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/sessions", get(list_sessions).post(create_session))
        .route("/sessions/spawn", post(spawn_session))
        .route("/sessions/empty-drafts", delete(delete_empty_drafts))
        .route("/sessions/stats/overview", get(stats_overview))
        .route("/sessions/stats/bulk", get(stats_bulk))
        .route(
            "/sessions/{id}",
            get(get_session)
                .patch(update_session)
                .delete(delete_session),
        )
        .route("/sessions/{id}/detail", get(session_detail))
        .route("/sessions/{id}/routing", get(get_session_routing))
        .route("/sessions/{id}/claude-history", get(claude_history))
        .route("/sessions/{id}/messages", delete(clear_messages))
        .route("/sessions/{id}/start", post(start_session))
        .route("/sessions/{id}/stop", post(stop_session))
        .route("/sessions/{id}/restart", post(restart_session))
        .route("/sessions/{id}/reset", post(reset_session))
        .route("/sessions/{id}/archive", post(archive_session))
        .route("/sessions/{id}/unarchive", post(unarchive_session))
        .route("/sessions/{id}/fork", post(fork_session))
        .route(
            "/sessions/{id}/worktree/next-round",
            post(next_round_worktree),
        )
        .route("/sessions/{id}/budget", patch(set_budget))
        .route(
            "/sessions/{id}/remote-attachments",
            get(get_remote_attachments).put(put_remote_attachments),
        )
        .route("/sessions/{id}/activity", get(get_activity))
        .route("/sessions/{id}/files", get(get_files))
        .route("/sessions/{id}/diff", get(get_diff))
        .route("/sessions/{id}/memory", get(get_memory).post(create_memory))
        .route("/sessions/{id}/memory-files", get(get_memory_files))
        .route("/sessions/{id}/agent-memory", get(get_agent_memory))
        .route(
            "/sessions/{id}/agent-memory/file",
            get(read_agent_memory_file)
                .put(save_agent_memory_file)
                .delete(delete_agent_memory_file)
                // the same room as the editor's own save (/fs/file): a long
                // MEMORY.md must still save after a note is deleted
                .layer(axum::extract::DefaultBodyLimit::max(
                    crate::routers::workspace::MAX_SAVE_BODY_BYTES,
                )),
        )
        .route(
            "/sessions/{id}/memory/{item}",
            patch(update_memory).delete(delete_memory),
        )
        .route("/sessions/{id}/skills", get(list_skills))
        .route("/sessions/{id}/hooks", get(list_hooks))
        .route("/sessions/{id}/commands", get(list_commands))
        .route(
            "/sessions/{id}/rules",
            get(get_session_rules).put(set_session_rules),
        )
        .route("/claude-sessions", get(list_claude_sessions))
        .route("/codex-sessions", get(list_codex_sessions))
        .route("/git/repos", get(list_user_repos))
        .route("/git/clone", post(clone_repository))
        .route("/git/branches", post(list_remote_branches))
        .route("/git/check", post(check_repo_accessible))
}

/// The session `id`, if `user_id` may act on it: it is theirs, or it has no
/// owner. Not found and not theirs are errors.
pub(crate) async fn owned(st: &AppState, id: &str, user_id: &str) -> Result<Session, ApiError> {
    let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.auth.pool)
        .await?
        .ok_or_else(|| ApiError::NotFound("Session not found".into()))?;
    if let Some(uid) = &s.user_id {
        if uid != user_id {
            return Err(ApiError::Forbidden("Access denied".into()));
        }
    }
    Ok(s)
}

fn dirs_home() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".into())
}

/// UTF-8-safe truncation to `n` chars (Python `[:n]` parity; never splits
/// a multi-byte char like a raw byte slice would).
fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests;
