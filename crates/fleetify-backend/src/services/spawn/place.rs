//! Where a spawn's agent runs, checked: this machine, a saved server (run),
//! or this machine with a server attached (attach). Every spawn passes
//! here, whichever path asked for it, so a spawn onto a server gets the
//! same gates and policy cap as a session moved there.

use super::server::{ambiguous_server, default_mode, expand_home, match_server, server_tool};
use super::server::{unknown_server, ServerMatch};
use super::types::SpawnSpec;
use crate::app_state::AppState;
use crate::intelligence::DEFAULT_TOOL;
use crate::providers::capabilities::{server_tools, ServerTools};
use crate::providers::find_provider;
use crate::services::exec_target::validate_project_path;
use crate::services::remote::model::RemoteConnection;
use crate::services::remote::policy::cap_mode;
use crate::services::remote::profiles::check_tool;
use crate::services::remote::run_target::{resolve_for_write, RunTarget, RunTargetError};
use crate::services::remote::store;

/// Where a prepared spawn's agent runs. Boxed: the server arms are large.
#[derive(Debug)]
pub enum Placement {
    /// This machine (or a container), as every spawn did before servers.
    Host,
    /// On the server, in the target's folder there.
    Run(Box<RunTarget>),
    /// This machine, with the server's tools attached.
    Attach(Box<RemoteConnection>),
}

/// Why a spawn can't go where it asked.
#[derive(Debug, thiserror::Error)]
pub enum SpawnRefusal {
    /// What the user is told.
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// Checks where `spec`'s agent may run, and settles the spec for it. On
/// `Ok`, `spec.tool` is set, `spec.project_path` is the checked folder (the
/// folder on the server for run), and `spec.permission_mode` is within the
/// server's policy. Running it again on its own output changes nothing, so
/// a caller may prepare before its permission clamp and `create` prepares
/// once more.
/// - **This machine:** the folder must be one `validate_project_path` takes.
/// - **Run:** an agent that can run on a server; one of the user's servers,
///   and an absolute folder there (a drive path on a Windows server); no
///   worktree; the mode capped by the server's policy.
/// - **Attach:** an agent that can take server tools, and a folder here.
pub async fn prepare(
    st: &AppState,
    user_id: Option<&str>,
    spec: &mut SpawnSpec,
) -> Result<Placement, SpawnRefusal> {
    let Some(hint) = spec
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        if spec.tool.is_none() {
            spec.tool = Some(st.intelligence.pick_spawn_tool(st).await);
        }
        spec.project_path = Some(local_folder(spec.project_path.as_deref())?);
        return Ok(Placement::Host);
    };

    let pool = &st.auth.pool;
    let connection = match store::get(pool, user_id, &hint).await? {
        Some(c) => c,
        // A card or a spawn may name the server rather than its id.
        None => {
            let connections = store::list(pool, user_id).await?;
            match match_server(&hint, &connections) {
                ServerMatch::One(c) => *c,
                ServerMatch::Many(names) => {
                    return Err(SpawnRefusal::Invalid(ambiguous_server(&hint, &names)));
                }
                ServerMatch::None => {
                    let names: Vec<String> = connections.iter().map(|c| c.name.clone()).collect();
                    return Err(SpawnRefusal::Invalid(unknown_server(&hint, &names)));
                }
            }
        }
    };
    spec.server = Some(connection.id.clone());
    let probe = st.remote.last_probe(&connection.id).await;
    let mode = match spec.mode.as_deref() {
        Some("run") => "run",
        Some("attach") => "attach",
        _ => default_mode(&connection),
    };
    spec.mode = Some(mode.to_string());

    if mode == "run" {
        let tool = match spec.tool.clone() {
            Some(t) => t,
            None => server_tool(st, &connection).await,
        };
        check_tool(&tool).map_err(SpawnRefusal::Invalid)?;
        if connection.policy == crate::services::remote::model::Policy::ReadOnly
            && !crate::services::remote::policy::stays_read_only(&tool)
        {
            return Err(SpawnRefusal::Invalid(
                crate::services::remote::policy::read_only_unverified(
                    &crate::services::remote::profiles::agent_label(&tool),
                    &connection.name,
                ),
            ));
        }
        let Some(folder) = spec
            .project_path
            .as_deref()
            .and_then(|p| expand_home(p, probe.as_ref()))
        else {
            return Err(SpawnRefusal::Invalid(format!(
                "Pick a folder on {} for this agent.",
                connection.name
            )));
        };
        let target = resolve_for_write(pool, user_id, &connection.id, &folder, probe.as_ref())
            .await
            .map_err(|e| match e {
                RunTargetError::Invalid(m) => SpawnRefusal::Invalid(m),
                RunTargetError::Db(e) => SpawnRefusal::Db(e),
            })?;
        let mode_now = spec.permission_mode.as_deref().unwrap_or("default");
        if let Some(capped) = cap_mode(target.connection.policy, &tool, mode_now) {
            spec.permission_mode = Some(capped.to_string());
        }
        spec.tool = Some(tool);
        spec.use_worktree = Some(false);
        spec.project_path = Some(target.workdir.clone());
        return Ok(Placement::Run(Box::new(target)));
    }

    // Attach: the agent runs here, so it must take the server's tools.
    let tool = match spec.tool.clone() {
        Some(t) => {
            if let Some(ServerTools::None { reason }) = find_provider(&t).map(server_tools) {
                return Err(SpawnRefusal::Invalid(reason));
            }
            t
        }
        None => {
            let picked = st.intelligence.pick_spawn_tool(st).await;
            if takes_server_tools(&picked) {
                picked
            } else {
                DEFAULT_TOOL.to_string()
            }
        }
    };
    spec.tool = Some(tool);
    spec.project_path = Some(local_folder(spec.project_path.as_deref())?);
    Ok(Placement::Attach(Box::new(connection)))
}

/// Whether agent `tool`'s sessions can take attached servers' tools: what
/// an attach spawn needs of the agent picked for it.
pub fn takes_server_tools(tool: &str) -> bool {
    find_provider(tool).is_some_and(|p| !matches!(server_tools(p), ServerTools::None { .. }))
}

/// A folder on this machine (or a container marker), checked as
/// `create_session` checks one.
fn local_folder(path: Option<&str>) -> Result<String, SpawnRefusal> {
    let path = path.map(str::trim).unwrap_or("");
    if path.is_empty() {
        return Err(SpawnRefusal::Invalid("project_path is required".into()));
    }
    validate_project_path(path).map_err(SpawnRefusal::Invalid)
}
