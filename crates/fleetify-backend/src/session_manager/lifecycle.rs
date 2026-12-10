//! Creating and stopping sessions, and status updates.

use super::*;

impl SessionManager {
    /// Parity with `create_session`: command = `${cmd} ${args…}` from
    /// config.agents, else the raw tool name (custom agent).
    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        pool: &SqlitePool,
        cfg: &AppConfig,
        data: &SessionCreate,
        user_id: Option<&str>,
    ) -> anyhow::Result<Session> {
        let command = match cfg.agents.get(&data.tool) {
            Some(a) => {
                let mut c = a.command.clone();
                if !a.args.is_empty() {
                    c.push(' ');
                    c.push_str(&a.args.join(" "));
                }
                c.trim().to_string()
            }
            None => data.tool.clone(),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let created_at = chrono::Utc::now().to_rfc3339();
        let exec = resolve_exec_columns(data);
        let container_source = data
            .container_source
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "image".to_string());

        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              claude_session_id,model_name,permission_mode,session_mode,\
              agent_template,account_id,origin,user_id,pinned,order_idx,created_at,notes,effort,budget_used,\
              exec_mode,container_id,container_workdir,container_image,container_mount_credentials,\n              container_source,container_file,container_service,remote_connection_id,remote_workdir) \
             VALUES (?,?,?,?,?,?,'stopped',?,?,?,?,?,?,?,?,?,0,0,?,?,?,0.0,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(&data.title)
        .bind(&data.project_path)
        .bind(&data.group_path)
        .bind(&data.tool)
        .bind(&command)
        .bind(data.use_worktree)
        .bind(&data.claude_session_id)
        .bind(&data.model_name)
        .bind(&data.permission_mode)
        .bind(&data.session_mode)
        .bind(&data.agent_template)
        .bind(&data.account_id)
        .bind(&data.origin)
        .bind(user_id)
        .bind(&created_at)
        .bind(&data.notes)
        .bind(&data.effort)
        .bind(&exec.mode)
        .bind(&exec.container_id)
        .bind(&exec.container_workdir)
        .bind(&data.container_image)
        // Compose starts its own services, so no sign-in copy is made there.
        // Forcing the flag off at the source of truth keeps the pre-flight
        // from later reporting "credentials bridged" for a copy that never
        // happened.
        .bind(data.container_mount_credentials.unwrap_or(false) && container_source != "compose")
        .bind(&container_source)
        .bind(&data.container_file)
        .bind(&data.container_service)
        .bind(&exec.remote_connection_id)
        .bind(&exec.remote_workdir)
        .execute(pool)
        .await?;

        let mut session: Session =
            sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
                .bind(&id)
                .fetch_one(pool)
                .await?;

        self.attach_git_setup(pool, &session, data.base_branch.as_deref())
            .await;
        // Persist any worktree fields attach_git_setup set (none in Phase 1c).
        session = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_one(pool)
            .await?;

        tracing::info!(session_id = %id, tool = %session.tool, "session.created");
        // session_start telemetry fires from routers::sessions::create_session
        // where the full row is in scope (title + project_path + …).
        Ok(session)
    }

    /// Parity with `stop_session`: (Phase 1d aborts the live bridge) →
    /// status=stopped + telemetry.
    pub async fn stop_session(&self, pool: &SqlitePool, session_id: &str) -> anyhow::Result<()> {
        // Phase 1d: proc.terminate()/kill + bridge.abort() here.
        sqlx::query("UPDATE sessions SET status = 'stopped' WHERE id = ?")
            .bind(session_id)
            .execute(pool)
            .await?;
        self.emit_status(session_id, "stopped");
        self.report_status_change(pool, session_id, "stopped").await;
        Ok(())
    }

    /// Parity with `update_status`: status + last_accessed + telemetry +
    /// notify (SSE).
    pub async fn update_status(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        status: &str,
    ) -> anyhow::Result<()> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("UPDATE sessions SET status = ?, last_accessed = ? WHERE id = ?")
            .bind(status)
            .bind(&now)
            .bind(session_id)
            .execute(pool)
            .await?;
        self.emit_status(session_id, status);
        self.report_status_change(pool, session_id, status).await;
        Ok(())
    }

    /// Compare-and-set a session's status: `from` becomes `to` only when
    /// the row still holds `from`. A changed row is pushed to the status
    /// SSE, but never reported as `status_change` telemetry: the
    /// `waiting` moves this carries aren't in the documented set.
    /// Returns whether a row changed.
    pub async fn swap_status(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        from: &str,
        to: &str,
    ) -> anyhow::Result<bool> {
        let now = chrono::Utc::now().to_rfc3339();
        let changed = sqlx::query(
            "UPDATE sessions SET status = ?, last_accessed = ? WHERE id = ? AND status = ?",
        )
        .bind(to)
        .bind(&now)
        .bind(session_id)
        .bind(from)
        .execute(pool)
        .await?
        .rows_affected()
            > 0;
        if changed {
            self.emit_status(session_id, to);
        }
        Ok(changed)
    }
}
