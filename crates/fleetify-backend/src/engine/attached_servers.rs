//! The servers attached to a turn's session: their MCP entries for the
//! bridges that take MCP, what the agent is told about them, and the
//! one-asker rule (R48) around a bridge's own permission handler.

use super::*;
use crate::bridges::permission::PermissionHandler;
use crate::services::mcp_dispatch::ServerEntry;
use crate::services::remote::attachments::AttachedServer;
use crate::services::remote::context::{
    announcement_marker, attached_servers_block, read_only_block,
};
use crate::services::remote::model::Policy;
use crate::services::remote::probe::ProbeResult;

/// The servers attached to a turn's session, read once per turn.
pub(super) struct TurnServers {
    pub(super) servers: Arc<Vec<AttachedServer>>,
    /// Each server as a `server_<slug>` MCP entry.
    pub(super) entries: Vec<ServerEntry>,
    /// The last probe of each server, by connection id.
    pub(super) probes: HashMap<String, ProbeResult>,
    /// What the agent is told about them: in its system prompt, or in front
    /// of the message for the agents with no slot for one.
    pub(super) block: String,
    /// Whether the session is in plan mode, which makes every server
    /// read-only.
    pub(super) plan_mode: bool,
    /// The read-only server a CLI agent itself runs on this turn, by name.
    pub(super) read_only_on: Option<String>,
}

impl TurnServers {
    /// The servers attached to `session` for a turn run in or out of a
    /// container, told with the probes `remote` has of them; none for the
    /// Fleet session or a container turn.
    pub(super) async fn read(
        pool: &sqlx::SqlitePool,
        remote: Option<&crate::services::remote::RemoteManager>,
        session: &Session,
        in_container: bool,
    ) -> Self {
        let servers = Arc::new(attached_servers_for_turn(pool, session, in_container).await);
        let entries = crate::services::mcp_dispatch::server_entries(&session.id, &servers);
        let probes = match remote {
            Some(remote) => last_probes(remote, &servers).await,
            None => HashMap::new(),
        };
        // A session on a server: the agent's own tools act there.
        let run = crate::services::remote::run::current(&session.id);
        let run_server = run.as_ref().map(|run| run.connection.name.as_str());
        let block = attached_servers_block(&servers, &probes, run_server);
        // Fleetify's own agent isn't offered what it can't use there.
        let read_only_on = run
            .as_ref()
            .filter(|run| run.profile.is_some() && run.connection.policy == Policy::ReadOnly)
            .map(|run| run.connection.name.clone());
        let plan_mode =
            crate::services::remote::policy::plan_mode(Some(session.permission_mode.as_str()));
        Self {
            servers,
            entries,
            probes,
            block,
            plan_mode,
            read_only_on,
        }
    }

    /// `handler` under the one-asker rule (R48) for these servers. Claude's
    /// asks arrive over `fleet_permission`, which applies the rule itself.
    pub(super) fn rule(&self, handler: PermissionHandler) -> PermissionHandler {
        crate::bridges::permission::apply_server_rule(
            handler,
            Arc::clone(&self.servers),
            self.plan_mode,
        )
    }

    /// `text` as the agent of session `sid` running `tool` gets it: with
    /// the servers' block in front when the agent has no system-prompt slot
    /// and hasn't been told about them yet this run. On a read-only server
    /// every message says so, as the user may change that between two.
    pub(super) fn announced(
        &self,
        sm: &crate::session_manager::SessionManager,
        sid: &str,
        tool: &str,
        text: String,
    ) -> String {
        // A slash command must reach the agent as typed.
        let read_only_on = self
            .read_only_on
            .as_ref()
            .filter(|_| !send_flow::is_slash_command(&text));
        let text = if announces_servers_in_message(tool) {
            announce_servers(sm, sid, &self.servers, &self.block, text)
        } else {
            text
        };
        match read_only_on {
            Some(server) => format!("{}\n\n---\n\n{text}", read_only_block(server)),
            None => text,
        }
    }
}

/// The servers attached to `session` that this turn's agent gets tools
/// for, read once per turn: none for the Fleet session, a container turn,
/// or a CLI agent on a server without the tunnel, whose agents get no
/// server tools. A list that can't be read counts as none.
async fn attached_servers_for_turn(
    pool: &sqlx::SqlitePool,
    session: &Session,
    in_container: bool,
) -> Vec<AttachedServer> {
    if in_container || session.is_fleet() {
        return Vec::new();
    }
    // A CLI agent on a server reaches the servers' tools only through the
    // tunnel: without one it gets none, and isn't told about them.
    if crate::services::remote::run::current(&session.id)
        .is_some_and(|run| run.profile.is_some() && run.tunnel_port.is_none())
    {
        return Vec::new();
    }
    match crate::services::remote::attachments::load_for_session(
        pool,
        &session.id,
        session.user_id.as_deref(),
    )
    .await
    {
        Ok(servers) => servers,
        Err(e) => {
            tracing::warn!(
                target: "fleet-backend",
                session_id = %session.id,
                "attached servers unreadable: {e}"
            );
            Vec::new()
        }
    }
}

/// The last probe of each server in `servers`, by connection id, for what
/// the agent is told about them.
async fn last_probes(
    remote: &crate::services::remote::RemoteManager,
    servers: &[AttachedServer],
) -> HashMap<String, ProbeResult> {
    let mut probes = HashMap::new();
    for server in servers {
        if let Some(probe) = remote.last_probe(&server.connection.id).await {
            probes.insert(server.connection.id.clone(), probe);
        }
    }
    probes
}

/// `prompt` followed by `servers_block`, what the agent is told about the
/// attached servers; `prompt` as it is when the block is empty.
pub(super) fn with_servers_block(prompt: Option<String>, servers_block: &str) -> Option<String> {
    if servers_block.is_empty() {
        return prompt;
    }
    Some(match prompt {
        Some(prompt) if !prompt.is_empty() => format!("{prompt}\n\n{servers_block}"),
        _ => servers_block.to_string(),
    })
}

/// Whether the agent `tool` is told about the attached servers in front of
/// a message: it takes their MCP entries but has no system-prompt slot.
fn announces_servers_in_message(tool: &str) -> bool {
    matches!(tool, "grok-build" | "opencode" | "github-copilot")
}

/// `text` with `servers_block` in front when session `sid`'s agent hasn't
/// been told about `servers` yet this run, which it then has; `text` as it
/// is otherwise, and when there is nothing to tell.
fn announce_servers(
    sm: &crate::session_manager::SessionManager,
    sid: &str,
    servers: &[AttachedServer],
    servers_block: &str,
    text: String,
) -> String {
    let marker = announcement_marker(servers);
    if sm.servers_announced(sid) == Some(marker) {
        return text;
    }
    sm.set_servers_announced(sid, marker);
    if servers_block.is_empty() {
        text
    } else {
        format!("{servers_block}\n\n---\n\n{text}")
    }
}
