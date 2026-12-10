//! Building the agent's bridge for a session's turn, and the system prompt
//! it starts with.

use super::*;

mod dispatched_turn;
mod user_turn;

pub(super) use dispatched_turn::dispatched_turn_bridge;
pub(super) use user_turn::user_turn_bridge;

/// Why a session's bridge could not be built: the error the turn's windows
/// are sent and the reason its end records.
pub(super) struct BridgeRefusal {
    pub(super) error: String,
    pub(super) reason: String,
}

/// The server an API agent's turn works on, when `agent_cwd` is the turn's
/// `sshrun://` marker: from the context the turn's check registered, which
/// has to name the marker's server and folder. A marker alone runs nothing,
/// so one without a matching context fails with `NOT_READY`.
pub(super) fn run_server_of(
    sid: &str,
    agent_cwd: &str,
) -> Result<Option<crate::services::remote::attachments::AttachedServer>, String> {
    use crate::services::exec_target::{parse, ExecTarget};
    use crate::services::remote::run;
    let ExecTarget::Ssh {
        connection_id,
        workdir,
    } = parse(agent_cwd)
    else {
        return Ok(None);
    };
    let ctx = run::current(sid).filter(|ctx| {
        ctx.connection.id == connection_id && ctx.workdir == workdir && ctx.profile.is_none()
    });
    let Some(ctx) = ctx else {
        return Err(run::NOT_READY.to_owned());
    };
    Ok(Some(crate::services::remote::attachments::AttachedServer {
        connection: ctx.connection.clone(),
        workdir: Some(ctx.workdir.clone()),
        slug: crate::services::remote::attachments::slugify(&ctx.connection.name),
    }))
}

/// `error` as a refusal of the turn's bridge.
fn refusal(error: String) -> BridgeRefusal {
    BridgeRefusal {
        reason: error.clone(),
        error,
    }
}

/// Fleet's orchestrator prompt for the Fleet session; `None` for any other.
pub async fn fleet_prompt(st: &AppState, session: &Session) -> Option<String> {
    if !session.is_fleet() {
        return None;
    }
    // A build without one gives none.
    Some(st.intelligence.fleet_prompt(st, session).await).filter(|p| !p.is_empty())
}

/// The prompt a session's bridge starts with: Fleet's orchestrator prompt for
/// the Fleet session, otherwise its template's prompt, if it has one.
pub async fn system_prompt_for(st: &AppState, session: &Session) -> Option<String> {
    if session.is_fleet() {
        return fleet_prompt(st, session).await;
    }
    crate::services::templates::resolve(session.agent_template.as_deref())
        .map(|tpl| tpl.system_prompt.to_string())
}

#[cfg(test)]
mod tests;
