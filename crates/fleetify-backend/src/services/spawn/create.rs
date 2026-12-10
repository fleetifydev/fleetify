//! The session a resolved spawn creates, and its first task.

use super::hints::default_model_for;
use super::place::{prepare, Placement, SpawnRefusal};
use super::types::SpawnSpec;
use crate::app_state::AppState;
use crate::models::session::{Session, SessionCreate};
use crate::services::remote::attachments::{self, AttachError, AttachmentInput};
use crate::services::remote::run_target::display_marker;

/// Create a session from a fully-resolved spec, reusing
/// `session_manager::create_session`. When `spec.first_task` is set, seed it
/// as the agent's first user message and kick its first turn in the
/// background (reusing the dispatch run machinery). `kick_result_sid` is the
/// session that receives the completion card — the staff session for the
/// staff path, the caller for the MCP path; falls back to the new session
/// itself. `requester` says who asked for the spawn: the first turn of an
/// agent's spawn is clamped again when it is admitted. Every spawn passes
/// `prepare` here, so none skips a server's gates or its policy cap,
/// whichever path asked for it.
pub async fn create(
    st: &AppState,
    user_id: Option<&str>,
    spec: &SpawnSpec,
    kick_result_sid: Option<&str>,
    requester: crate::services::dispatch_exec::Requester,
) -> anyhow::Result<Session> {
    // An agent names the sessions it spawns, and titles go into the Staff
    // Agent's prompts: every directive is framed in double brackets, and the
    // staff session's own output is read for directives, so a spawned title
    // can hold neither those brackets nor the staff session's name.
    if let Some(title) = spec.title.as_deref() {
        if crate::services::brackets::has_double_brackets(title) {
            anyhow::bail!("a session title can't contain [[ or ]]");
        }
        if title.trim().eq_ignore_ascii_case("Staff Agent") {
            anyhow::bail!("\"Staff Agent\" is reserved for the Fleet hub's own session");
        }
    }
    // Where the agent runs, checked. No provider named → `prepare` picks
    // one: the best active one here (scan-cache preference order), or the
    // first one ready on the server for run.
    let mut spec = spec.clone();
    let placement = prepare(st, user_id, &mut spec).await.map_err(|e| match e {
        SpawnRefusal::Invalid(m) => anyhow::anyhow!(m),
        SpawnRefusal::Db(e) => {
            tracing::debug!(error = %e, "spawn: reading the saved servers failed");
            anyhow::anyhow!("Fleetify couldn't read your saved servers.")
        }
    })?;
    let tool = spec
        .tool
        .clone()
        .unwrap_or_else(|| crate::intelligence::DEFAULT_TOOL.to_string());
    // No explicit model → pin the agent's concrete default when one is
    // configured; agents without a pin keep their own built-in default. An
    // explicit model is always honoured.
    let model_name = spec
        .model_name
        .clone()
        .or_else(|| default_model_for(&tool).map(str::to_string));
    let mut data = SessionCreate {
        title: spec.title.clone().unwrap_or_else(|| "Agent".into()),
        project_path: spec.project_path.clone().unwrap_or_default(),
        tool,
        group_path: String::new(),
        notes: None,
        model_name,
        permission_mode: spec
            .permission_mode
            .clone()
            .unwrap_or_else(|| "default".into()),
        session_mode: "new".into(),
        claude_session_id: None,
        // Worktree isolation is opt-in: spawned agents work directly in the
        // project folder unless the user explicitly asked for a worktree
        // (form toggle or "worktree":true in the spawn directive).
        use_worktree: spec.use_worktree.unwrap_or(false),
        agent_template: spec.agent_template.clone(),
        account_id: None,
        origin: None,
        effort: None,
        base_branch: None,
        // A spawn runs here (on the host, or in a container its folder
        // marker names), on a server (run, set below), or here with a server
        // attached (attach, attached once the row exists).
        exec_mode: None,
        container_id: None,
        container_workdir: None,
        container_image: None,
        container_mount_credentials: None,
        container_source: None,
        container_file: None,
        container_service: None,
        remote_connection_id: None,
        remote_workdir: None,
    };
    if let Placement::Run(target) = &placement {
        // The folder lives on the server: `project_path` holds the display
        // marker, as `create_session` stores it, and no worktree.
        data.exec_mode = Some("ssh".into());
        data.project_path = display_marker(&target.connection.name, &target.workdir);
        data.use_worktree = false;
        data.remote_connection_id = Some(target.connection.id.clone());
        data.remote_workdir = Some(target.workdir.clone());
    }

    let session = st
        .sm
        .create_session(&st.auth.pool, st.app_cfg.as_ref(), &data, user_id)
        .await?;

    // Seed the routing pin so the first turn respects the chosen (tool, model)
    // — mirrors routers::sessions::create_session.
    if let Some(model) = session.model_name.as_deref() {
        let _ = sqlx::query(
            "UPDATE sessions SET pinned_agent = ?, pinned_model = ?, routing_decision_id = NULL WHERE id = ?",
        )
        .bind(&session.tool)
        .bind(model)
        .bind(&session.id)
        .execute(&st.auth.pool)
        .await;
    }

    // Attach: the server is attached before the first task starts, so no
    // agent starts without the server it was spawned for. A failure archives
    // the new row.
    if let Placement::Attach(connection) = &placement {
        let attached = attachments::replace(
            &st.auth.pool,
            &session.id,
            user_id,
            &[AttachmentInput {
                connection_id: connection.id.clone(),
                workdir: connection.default_path.clone(),
            }],
        )
        .await;
        if let Err(e) = attached {
            let _ = sqlx::query("UPDATE sessions SET archived_at = ? WHERE id = ?")
                .bind(chrono::Utc::now().to_rfc3339())
                .bind(&session.id)
                .execute(&st.auth.pool)
                .await;
            return Err(match e {
                AttachError::Invalid(m) => anyhow::anyhow!(m),
                AttachError::Db(e) => {
                    tracing::debug!(error = %e, session_id = %session.id, "spawn: attaching the server failed");
                    anyhow::anyhow!(
                        "Fleetify couldn't attach {} to the new agent.",
                        connection.name
                    )
                }
            });
        }
    }

    // First task → start the agent immediately.
    if let Some(task) = spec.first_task.as_deref().filter(|t| !t.trim().is_empty()) {
        // The message's id goes along with the run, which takes the message
        // back if the session gets no turn.
        let task_message_id = uuid::Uuid::new_v4().to_string();
        let _ = sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES (?,?,?,?,0.0,?)",
        )
        .bind(&task_message_id)
        .bind(&session.id)
        .bind("user")
        .bind(serde_json::json!([{"type":"text","text":task}]).to_string())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&st.auth.pool)
        .await;

        // `FLEETIFY_SPAWN_NO_KICK=1` is a test seam (mirrors FLEETIFY_NOAUTH):
        // integration tests exercise the full create+seed path without
        // launching a real CLI bridge turn.
        if std::env::var("FLEETIFY_SPAWN_NO_KICK").is_ok_and(|v| v == "1") {
            return Ok(session);
        }

        let routing_res = crate::services::routing::persist::resolve_routing_for_dispatch(
            &st.auth.pool,
            &st.routing,
            &session.id,
            &session.id,
            &session.tool,
            session.model_name.as_deref(),
            task,
        )
        .await;

        let pool = st.auth.pool.clone();
        let sm = st.sm;
        let rt = st.session_rt.clone();
        let run = crate::engine::DispatchRun {
            caller_sid: kick_result_sid.unwrap_or(&session.id).to_string(),
            target: session.clone(),
            task: task.to_string(),
            task_for_card: task.to_string(),
            task_message_id,
            routing: routing_res,
            requester,
        };
        tokio::spawn(async move {
            crate::engine::run_dispatched_task_internal(pool, sm, rt, run).await;
        });
    }

    Ok(session)
}
