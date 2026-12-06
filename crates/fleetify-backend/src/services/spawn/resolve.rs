//! A raw spawn request resolved into a spec, and the defaults it falls
//! back on.

use sqlx::SqlitePool;

use super::hints::{
    resolve_effort, resolve_mode, resolve_model, resolve_project, resolve_template, resolve_tool,
    ModelResolution, ProjectResolution,
};
use super::perm::resolve_permission;
use super::types::{Gap, GapReason, RawSpawn, ResolvedSpawn, SpawnSpec};

/// Resolve a raw spawn request into a canonical spec + the unresolved gaps.
/// `known_project_paths` are the caller's existing session folders (used to
/// resolve a bare project name like "xyz-backend").
///
/// Gap policy: only `project_path` gaps here. A spawn that names a server
/// gaps in `resolve_for`, which knows the user's servers. Every other field
/// falls back to an auto-pick/default (tool → best active provider, model →
/// provider default, perm → ask, task → kickoff message) so spawning never
/// blocks on a form.
pub fn resolve(raw: &RawSpawn, known_project_paths: &[String]) -> ResolvedSpawn {
    let mut gaps = Vec::new();

    // tool — an unresolvable hint falls back to the auto-pick (never a gap).
    let tool: Option<String> = raw
        .tool
        .as_deref()
        .filter(|h| !h.trim().is_empty())
        .and_then(resolve_tool)
        .map(str::to_string);

    // model (scoped to tool when known) — ambiguous/unknown hints fall back
    // to the provider's default model (never a gap).
    let model_name: Option<String> = match raw.model.as_deref() {
        Some(h) if !h.trim().is_empty() => match resolve_model(tool.as_deref(), h) {
            ModelResolution::One(id) => Some(id.to_string()),
            _ => None,
        },
        _ => None,
    };

    // permission — validated against the tool surface; an unrecognised hint
    // falls back to "default" (ask) at create time (never a gap).
    let permission_mode: Option<String> = raw.perm.as_deref().and_then(|h| {
        let pid = tool.as_deref().unwrap_or("claude-code");
        resolve_permission(pid, h).map(str::to_string)
    });

    let agent_template = raw
        .template
        .as_deref()
        .and_then(resolve_template)
        .map(str::to_string);
    let effort = raw
        .effort
        .as_deref()
        .and_then(resolve_effort)
        .map(str::to_string);

    // A spawn that names a server keeps its folder as given: whether it is
    // a folder on the server or here depends on the mode, which
    // `resolve_for` settles once it knows the server.
    let server = raw
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (project_path, mode) = match server {
        Some(_) => (
            raw.project
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string),
            raw.mode
                .as_deref()
                .and_then(resolve_mode)
                .map(str::to_string),
        ),
        // project_path — REQUIRED
        None => (
            local_project(raw.project.as_deref(), known_project_paths, &mut gaps),
            None,
        ),
    };

    // first_task — optional at the resolve layer; the user-facing spawn
    // paths (staff directive + folder-picker Create) substitute
    // DEFAULT_KICKOFF_TASK when absent so the agent always starts.
    let first_task = raw.task.clone().filter(|s| !s.trim().is_empty());

    ResolvedSpawn {
        spec: SpawnSpec {
            title: raw.title.clone().filter(|s| !s.trim().is_empty()),
            project_path,
            tool,
            model_name,
            permission_mode,
            agent_template,
            effort,
            first_task,
            use_worktree: raw.worktree,
            requested_by: None,
            override_clamp: false,
            server,
            mode,
        },
        gaps,
    }
}

/// The folder on this machine (or a container marker) that `hint` names,
/// matched against `known`. Pushes a `Missing` `project_path` gap when there
/// is no hint or no match, and an `Ambiguous` one with the candidates when
/// several match.
pub(super) fn local_project(
    hint: Option<&str>,
    known: &[String],
    gaps: &mut Vec<Gap>,
) -> Option<String> {
    match hint {
        Some(h) if !h.trim().is_empty() => match resolve_project(h, known) {
            ProjectResolution::One(p) => Some(p),
            ProjectResolution::Many(ps) => {
                gaps.push(Gap {
                    field: "project_path".into(),
                    reason: GapReason::Ambiguous,
                    candidates: ps,
                });
                None
            }
            ProjectResolution::None => {
                gaps.push(Gap {
                    field: "project_path".into(),
                    reason: GapReason::Missing,
                    candidates: vec![],
                });
                None
            }
        },
        _ => {
            gaps.push(Gap {
                field: "project_path".into(),
                reason: GapReason::Missing,
                candidates: vec![],
            });
            None
        }
    }
}

/// The 400 a spawn with gaps gets: "spawn spec incomplete; unresolved
/// fields: " and each gap's field. Only a server spawn's gaps say more: the
/// saved servers for a `server` gap, and that a run spawn's `project_path`
/// is a folder on the server. A local spawn's message is unchanged.
pub fn gaps_message(r: &ResolvedSpawn) -> String {
    let on_server = r.spec.server.is_some() && r.spec.mode.as_deref() == Some("run");
    let fields: Vec<String> = r
        .gaps
        .iter()
        .map(|g| match g.field.as_str() {
            "server" if g.candidates.is_empty() => "server (no saved servers)".to_string(),
            "server" => format!("server (saved servers: {})", g.candidates.join(", ")),
            "project_path" if on_server => {
                "project_path (an absolute folder on the server)".to_string()
            }
            _ => g.field.clone(),
        })
        .collect();
    format!(
        "spawn spec incomplete; unresolved fields: {}",
        fields.join(", ")
    )
}

/// Fallback first task when neither the user nor the staff model supplied
/// one — a cheap activation turn so the new agent comes alive, introduces
/// itself, and is ready for follow-up dispatches. Applied by the
/// user-facing spawn paths only (staff directive + folder-picker Create);
/// the worker MCP path keeps spawn-idle semantics for its
/// spawn-then-dispatch flow.
pub const DEFAULT_KICKOFF_TASK: &str = "Briefly introduce yourself and give a short overview of \
     this project's structure, then wait for further instructions.";

/// Distinct, non-empty project folders the user already has sessions in —
/// the candidate pool for resolving a bare project name. Folders on this
/// machine or in a container; a server session's marker isn't one.
pub async fn known_project_paths(pool: &SqlitePool, user_id: Option<&str>) -> Vec<String> {
    let rows: Vec<(String,)> = match user_id {
        Some(uid) => sqlx::query_as(
            "SELECT DISTINCT project_path FROM sessions \
             WHERE user_id = ? AND project_path <> '' AND archived_at IS NULL \
             AND project_path NOT LIKE 'ssh://%' AND project_path NOT LIKE 'sshrun://%' \
             AND remote_connection_id IS NULL",
        )
        .bind(uid)
        .fetch_all(pool)
        .await
        .unwrap_or_default(),
        None => sqlx::query_as(
            "SELECT DISTINCT project_path FROM sessions \
             WHERE project_path <> '' AND archived_at IS NULL \
             AND project_path NOT LIKE 'ssh://%' AND project_path NOT LIKE 'sshrun://%' \
             AND remote_connection_id IS NULL",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default(),
    };
    rows.into_iter().map(|(p,)| p).collect()
}

/// Distinct folders on server `connection_id` that the user's sessions run
/// in — the candidate pool for resolving a bare folder name on that server.
pub async fn known_server_folders(
    pool: &SqlitePool,
    user_id: Option<&str>,
    connection_id: &str,
) -> Vec<String> {
    let rows: Vec<(String,)> = match user_id {
        Some(uid) => sqlx::query_as(
            "SELECT DISTINCT remote_workdir FROM sessions \
             WHERE remote_connection_id = ? AND remote_workdir IS NOT NULL \
             AND archived_at IS NULL AND user_id = ?",
        )
        .bind(connection_id)
        .bind(uid)
        .fetch_all(pool)
        .await
        .unwrap_or_default(),
        None => sqlx::query_as(
            "SELECT DISTINCT remote_workdir FROM sessions \
             WHERE remote_connection_id = ? AND remote_workdir IS NOT NULL \
             AND archived_at IS NULL",
        )
        .bind(connection_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default(),
    };
    rows.into_iter().map(|(p,)| p).collect()
}
