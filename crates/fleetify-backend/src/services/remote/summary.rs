//! The user's saved servers as an agent that starts other agents is told
//! about them: name, state, default mode, policy, OS and which agents are
//! ready there. No host, user, port, identity file or folder: only what
//! names the server and what runs on it leaves the machine in a prompt.

use serde::Serialize;
use sqlx::SqlitePool;

use super::model::{DefaultMode, Policy, RemoteConnection};
use super::probe::{Platform, ProbeResult};
use super::profiles::{profile_for, RemoteSupport};
use super::state::ConnState;
use super::{store, RemoteManager};
use crate::providers::list_cli_agents;

/// One CLI agent the server's last probe found. `installed`: its binary is
/// there; `signed_in`: none when the agent can't say; `runs_there`: Fleetify
/// can run it on a server.
#[derive(Clone, Debug, Serialize)]
pub struct ServerAgent {
    pub provider_id: String,
    pub label: String,
    pub installed: bool,
    pub signed_in: Option<bool>,
    pub runs_there: bool,
}

/// One saved server, as an agent that starts other agents may know it.
/// `state`: its connection state's `kind`; `os`: what its last probe said,
/// none before one; `windows`: its last probe found Windows.
#[derive(Clone, Debug, Serialize)]
pub struct ServerSummary {
    pub id: String,
    pub name: String,
    pub state: &'static str,
    pub default_mode: DefaultMode,
    pub policy: Policy,
    pub os: Option<String>,
    pub windows: bool,
    pub agents: Vec<ServerAgent>,
}

/// Whether Fleetify can run agent `provider_id` on a server.
fn runs_there(provider_id: &str) -> bool {
    profile_for(provider_id).is_some_and(|p| p.support == RemoteSupport::Supported)
}

/// `connection` as an agent that starts other agents is told about it.
pub fn of(
    connection: &RemoteConnection,
    state: &ConnState,
    probe: Option<&ProbeResult>,
) -> ServerSummary {
    let os = probe.and_then(|p| {
        let os = format!("{} {}", p.os, p.arch).trim().to_string();
        match p.platform {
            Platform::Posix => (!os.is_empty()).then_some(os),
            // A server that told no more than that it's Windows.
            Platform::Windows if os.is_empty() => Some("Windows".to_string()),
            Platform::Windows => Some(os),
            Platform::Unknown => None,
        }
    });
    let agents = probe
        .map(|p| {
            list_cli_agents()
                .into_iter()
                .filter_map(|spec| {
                    let found = p.agents.iter().find(|a| a.provider_id == spec.id)?;
                    Some(ServerAgent {
                        provider_id: spec.id.to_string(),
                        label: spec.display_name.to_string(),
                        installed: found.path.is_some(),
                        signed_in: found.signed_in,
                        runs_there: runs_there(spec.id),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    ServerSummary {
        id: connection.id.clone(),
        name: connection.name.clone(),
        state: state.kind_name(),
        default_mode: connection.default_mode,
        policy: connection.policy,
        os,
        windows: probe.is_some_and(|p| p.platform == Platform::Windows),
        agents,
    }
}

/// The agents that can start on the server now, as its last probe found
/// them: they run there, are installed and are signed in. Catalog order.
pub fn ready_agents(probe: Option<&ProbeResult>) -> Vec<&'static str> {
    let Some(probe) = probe else {
        return Vec::new();
    };
    list_cli_agents()
        .into_iter()
        .filter(|spec| runs_there(spec.id))
        .filter(|spec| {
            probe
                .agents
                .iter()
                .any(|a| a.provider_id == spec.id && a.path.is_some() && a.signed_in == Some(true))
        })
        .map(|spec| spec.id)
        .collect()
}

/// Every saved server of `user_id`'s, summarised. A failed read gives none.
pub async fn list(
    pool: &SqlitePool,
    mgr: &RemoteManager,
    user_id: Option<&str>,
) -> Vec<ServerSummary> {
    let connections = match store::list(pool, user_id).await {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(error = %e, "server summary: reading the saved servers failed");
            return Vec::new();
        }
    };
    let mut out = Vec::with_capacity(connections.len());
    for c in &connections {
        let state = mgr.state(&c.id).await;
        let probe = mgr.last_probe(&c.id).await;
        out.push(of(c, &state, probe.as_ref()));
    }
    out
}
