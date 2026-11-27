//! Auto-surface backgrounded Claude Code CLI sessions as Fleetify rows.
//!
//! When a user runs `/background` (alias `/bg`) inside the Claude Code CLI, the
//! session detaches to run under Claude's supervisor daemon and the terminal is
//! freed. Claude exposes the live roster with `claude agents --json` (verified
//! against Claude Code 2.1.150): a JSON array of `{ pid, cwd, kind, sessionId,
//! status, startedAt }` where `kind` is `"interactive"` or `"background"`.
//!
//! This module polls that roster, filters to `kind == "background"`, and
//! reconciles each into the `sessions` table as a real row tagged
//! `origin = 'claude-bg'`. Because the renderer already polls `GET /api/sessions`
//! every ~5 s, no broadcast is needed — the rows simply appear in the Fleet
//! panel. Reconciliation keys on `(origin='claude-bg', claude_session_id)`, so
//! re-polling never duplicates a row, and adopting one reuses the existing
//! `--resume <claude_session_id>` wiring in `bridges::claude`.
//!
//! Scope (v1): the default Claude config dir / account. Multi-account daemons
//! (`~/.claude-2`, …) are not yet polled — noted in the PR.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::Deserialize;
use sqlx::SqlitePool;

use crate::config::AppConfig;
use crate::models::session::{Session, SessionCreate};
use crate::session_manager::SessionManager;

/// One entry from `claude agents --json`. Unknown fields are ignored; every
/// field is optional-friendly because the shape varies by session state
/// (e.g. a working session omits `status`, a blocked one carries `waitingFor`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAgent {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    /// "interactive" | "background".
    #[serde(default)]
    pub kind: Option<String>,
    /// Present when idle/blocked/done; absent while actively working.
    #[serde(default)]
    pub status: Option<String>,
    /// Some Claude builds report `state` instead of `status`.
    #[serde(default)]
    pub state: Option<String>,
    /// Human-friendly session name Claude assigns when backgrounding
    /// (e.g. "Check bounty work files"). Preferred over the cwd basename
    /// for the surfaced row's title when present.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub pid: Option<i64>,
}

impl LiveAgent {
    fn is_background(&self) -> bool {
        self.kind.as_deref() == Some("background")
    }

    /// Map the live roster state to the Fleetify `sessions.status` column.
    /// Anything that isn't an explicit terminal/idle token is treated as
    /// actively working ("running") so the panel shows a live indicator.
    fn fleet_status(&self) -> &'static str {
        let s = self.status.as_deref().or(self.state.as_deref());
        match s {
            Some("idle") | Some("done") | Some("stopped") | Some("failed") | Some("blocked")
            | Some("completed") | Some("error") => "idle",
            _ => "running",
        }
    }
}

/// Run `claude agents --json` and return the **backgrounded** sessions only.
///
/// Returns `Some(list)` ONLY on an authoritative success (the command ran, exited
/// 0, and parsed). A missing `claude` binary, non-zero exit, timeout, or parse
/// failure returns `None` — the caller MUST treat `None` as "unknown" and skip
/// reconciliation, never as "no background sessions". Conflating the two would
/// let a transient hiccup archive every live row.
pub async fn list_background_agents() -> Option<Vec<LiveAgent>> {
    let fut = fleetify_core::process::tokio_command("claude")
        .args(["agents", "--json"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();

    let out = match tokio::time::timeout(Duration::from_secs(8), fut).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            tracing::debug!("claude agents --json failed to spawn: {e}");
            return None;
        }
        Err(_) => {
            tracing::debug!("claude agents --json timed out");
            return None;
        }
    };
    if !out.status.success() {
        tracing::debug!("claude agents --json exited {:?}", out.status.code());
        return None;
    }

    match serde_json::from_slice::<Vec<LiveAgent>>(&out.stdout) {
        Ok(list) => Some(
            list.into_iter()
                .filter(|a| a.is_background() && a.session_id.is_some() && a.cwd.is_some())
                .collect(),
        ),
        Err(e) => {
            tracing::debug!("claude agents --json parse error: {e}");
            None
        }
    }
}

/// A readable title for an auto-created row: the project folder's basename
/// (e.g. `/Users/me/projects/app` → "app"), falling back to a generic label.
fn title_for(cwd: &str) -> String {
    std::path::Path::new(cwd)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Background session".to_string())
}

/// One reconciliation pass. For each ORIGINAL conversation that has a live
/// background fork, ensure exactly one row exists (keyed on the conversation id,
/// not the throwaway fork id) so the Fleet row loads the real transcript and
/// resumes where the user left off. Rows whose conversation no longer has a
/// live fork are archived. Returns the number of rows created. Per-row errors
/// are swallowed so one bad row never aborts the pass.
pub async fn reconcile_once(
    pool: &SqlitePool,
    sm: &'static SessionManager,
    cfg: &AppConfig,
) -> anyhow::Result<usize> {
    // `None` ⇒ the listing failed (timeout, no binary, parse error). Skip the
    // whole pass — never archive live rows on a transient hiccup. Only an
    // authoritative `Some` (possibly empty) drives reconciliation.
    let Some(agents) = list_background_agents().await else {
        return Ok(0);
    };
    // The default account's roster; `cli_sessions::claude` reads it now.
    let claude_dir = fleetify_core::user_home().join(".claude");
    let origins = crate::services::cli_sessions::claude::origin_conversation_map(&claude_dir);
    let spares = crate::services::cli_sessions::claude::spare_session_ids(&claude_dir);

    // Resolve every live fork to the conversation it detached from (fork id →
    // origin id; bare fork id when unlinked, e.g. a fresh `claude --bg "task"`).
    // Keying on the origin collapses multiple `/bg` forks of one conversation
    // into a single row and points it at the real, resumable transcript. When
    // more than one fork maps to the same conversation, a working fork's status
    // wins so the row reflects live activity.
    let mut desired: HashMap<String, &LiveAgent> = HashMap::new();
    for a in &agents {
        let Some(sid) = a.session_id.as_deref() else {
            continue;
        };
        // Skip daemon spare workers — pre-warmed pool processes, not real
        // conversations. Surfacing them looks like sessions spawning on their own.
        if spares.contains(sid) {
            continue;
        }
        let cwd = a.cwd.as_deref().unwrap_or_default();
        if cwd.is_empty() {
            continue;
        }
        let key = origins.get(sid).cloned().unwrap_or_else(|| sid.to_string());
        desired
            .entry(key)
            .and_modify(|cur| {
                if cur.fleet_status() != "running" && a.fleet_status() == "running" {
                    *cur = a;
                }
            })
            .or_insert(a);
    }

    // Every row this module owns, INCLUDING archived ones, so a conversation
    // that's backgrounded again is REVIVED (un-archived) rather than blocked by
    // a stale archived row or duplicated. (user_id is NULL — visible to every
    // local profile on a desktop install.)
    let all_bg: Vec<Session> =
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE origin = 'claude-bg'")
            .fetch_all(pool)
            .await?;

    let mut created = 0usize;

    for (conv_id, a) in &desired {
        let cwd = a.cwd.as_deref().unwrap_or_default();
        let status = a.fleet_status();

        // An ACTIVE row already mirrors this conversation → just refresh status.
        if let Some(row) = all_bg.iter().find(|r| {
            r.archived_at.is_none() && r.claude_session_id.as_deref() == Some(conv_id.as_str())
        }) {
            // Never clobber a 'running' row: when the user adopts a surfaced
            // session and dispatches a turn, Fleetify's own dispatch lifecycle
            // owns that status (it sets 'running' on start, 'idle' on finish).
            // The daemon fork being idle doesn't mean the conversation is idle,
            // so syncing the daemon's status here would kill the sidebar's
            // working animation mid-turn. Only sync away from non-running states.
            if row.status != status && row.status != "running" {
                let _ = sqlx::query("UPDATE sessions SET status = ? WHERE id = ?")
                    .bind(status)
                    .bind(&row.id)
                    .execute(pool)
                    .await;
            }
            continue;
        }

        // An ARCHIVED row for this conversation means it was DISMISSED — the
        // user deleted it (delete archives bg rows) or a prior pass retired it.
        // Respect that: never resurface a conversation the user closed, even
        // while its background agent is still alive. (This is the fix for "it
        // keeps respawning as I delete it".)
        if all_bg.iter().any(|r| {
            r.archived_at.is_some() && r.claude_session_id.as_deref() == Some(conv_id.as_str())
        }) {
            continue;
        }

        // Don't shadow a NON-bg session the user already owns for this
        // conversation (e.g. one resumed manually via "Resume from Claude CLI").
        // Scoped to non-bg rows so our own archived rows never block creation —
        // those are handled by the revive branch above.
        let dup: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM sessions \
             WHERE claude_session_id = ? AND (origin IS NULL OR origin <> 'claude-bg') LIMIT 1",
        )
        .bind(conv_id)
        .fetch_optional(pool)
        .await?;
        if dup.is_some() {
            continue;
        }

        let data = SessionCreate {
            // Prefer Claude's own session name; fall back to the folder basename.
            title: a
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| title_for(cwd)),
            project_path: cwd.to_string(),
            tool: "claude-code".to_string(),
            group_path: String::new(),
            notes: None,
            model_name: None,
            permission_mode: "default".to_string(),
            session_mode: "new".to_string(),
            // The ORIGINAL conversation id — its transcript has the full history
            // and `--resume`ing it continues where the user left off.
            claude_session_id: Some(conv_id.clone()),
            // Never spin up a worktree — this mirrors a session already running
            // in the user's real working directory.
            use_worktree: false,
            agent_template: None,
            account_id: None,
            origin: Some("claude-bg".to_string()),
            effort: None,
            base_branch: None,
            // Auto-surfaced background Claude sessions mirror a CLI
            // conversation that is already running on the host.
            exec_mode: None,
            container_id: None,
            container_workdir: None,
            container_image: None,
            container_mount_credentials: None,
            container_source: None,
            container_file: None,
            container_service: None,
        };

        match sm.create_session(pool, cfg, &data, None).await {
            Ok(s) => {
                // create_session hard-codes status='stopped'; reflect live state.
                let _ = sqlx::query("UPDATE sessions SET status = ? WHERE id = ?")
                    .bind(status)
                    .bind(&s.id)
                    .execute(pool)
                    .await;
                created += 1;
                tracing::info!(conversation = %conv_id, cwd = %cwd, "surfaced backgrounded Claude CLI conversation");
            }
            Err(e) => {
                tracing::warn!("failed to surface background conversation {conv_id}: {e}")
            }
        }
    }

    // Archive ACTIVE rows that should no longer be shown (the listing succeeded,
    // so `desired` is authoritative). Two cases collapse here:
    //   1. No live fork maps to this conversation any more (it was foregrounded,
    //      stopped, or finished) — includes legacy rows keyed on a throwaway
    //      fork id from before origin resolution landed.
    //   2. It's a DUPLICATE — another active row already owns this conversation
    //      id. Keep the first, retire the rest (one row per conversation).
    // The transcript stays on disk, so the user can re-open it via "Resume from
    // Claude CLI"; a re-backgrounded conversation is brought back by the revive
    // branch above.
    let now = chrono::Utc::now().to_rfc3339();
    let mut kept_cids: HashSet<String> = HashSet::new();
    for row in all_bg.iter().filter(|r| r.archived_at.is_none()) {
        let cid = row.claude_session_id.as_deref().unwrap_or_default();
        // Keep only the first active row for a conversation that still has a
        // live fork; everything else is archived.
        let keep = desired.contains_key(cid) && kept_cids.insert(cid.to_string());
        if !keep {
            let _ =
                sqlx::query("UPDATE sessions SET archived_at = ?, status = 'idle' WHERE id = ?")
                    .bind(&now)
                    .bind(&row.id)
                    .execute(pool)
                    .await;
        }
    }

    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_to_background_with_ids() {
        let json = r#"[
            {"pid":1,"cwd":"/a","kind":"interactive","sessionId":"i1","status":"idle"},
            {"pid":2,"cwd":"/b","kind":"background","sessionId":"b1"},
            {"pid":3,"cwd":"/c","kind":"background","sessionId":"b2","status":"idle"},
            {"pid":4,"kind":"background","sessionId":"nocwd"},
            {"pid":5,"cwd":"/d","kind":"background"}
        ]"#;
        let all: Vec<LiveAgent> = serde_json::from_str(json).unwrap();
        let bg: Vec<_> = all
            .into_iter()
            .filter(|a| a.is_background() && a.session_id.is_some() && a.cwd.is_some())
            .collect();
        assert_eq!(bg.len(), 2);
        assert_eq!(bg[0].session_id.as_deref(), Some("b1"));
        assert_eq!(bg[1].session_id.as_deref(), Some("b2"));
    }

    #[test]
    fn working_session_maps_to_running() {
        // No status field ⇒ actively working ⇒ "running".
        let a: LiveAgent =
            serde_json::from_str(r#"{"cwd":"/a","kind":"background","sessionId":"x"}"#).unwrap();
        assert_eq!(a.fleet_status(), "running");
        let idle: LiveAgent = serde_json::from_str(
            r#"{"cwd":"/a","kind":"background","sessionId":"x","status":"idle"}"#,
        )
        .unwrap();
        assert_eq!(idle.fleet_status(), "idle");
    }

    #[test]
    fn title_is_basename() {
        assert_eq!(title_for("/Users/me/projects/app"), "app");
        assert_eq!(title_for(""), "Background session");
    }
}
