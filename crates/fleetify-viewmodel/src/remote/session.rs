//! A session that runs on a server: its chip in the chat's head
//! (`remote/run-indicator.tsx`), and what can be done about a turn that didn't
//! start there (`remote/remote-refusal-card.tsx`).

use fleetify_client::protocol::{Platform, Probe, Server, ServerState, Session};

use super::{run, Servers};
use crate::agents::Lineup;
use crate::chat::RefusalCard;

/// What is said under the chip's menu.
pub const NO_OWN_TOOLS: &str =
    "On a server, agents don't get Fleetify's memory, dispatch or browser tools.";

/// The server that `session` runs on. None once it is removed: the next turn
/// says so, with a way out.
pub fn server_of<'a>(session: &Session, servers: &'a Servers) -> Option<&'a Server> {
    if session.exec_mode != "ssh" {
        return None;
    }
    servers.get(session.remote_connection_id.as_deref()?)
}

/// How the connection stands, in a sentence.
pub fn sentence(server: &Server) -> String {
    let name = &server.setup.name;
    match &server.state {
        ServerState::Connected {
            latency_ms: Some(ms),
        } => format!("Connected to {name} · {ms} ms"),
        ServerState::Connected { latency_ms: None } => format!("Connected to {name}"),
        ServerState::Connecting => format!("Connecting to {name}…"),
        ServerState::NeedsYou { .. } => format!("{name} needs you"),
        ServerState::Error { why, .. } => why.message.clone(),
        ServerState::Disconnected => {
            "Not connected. Fleetify connects when you send a message.".to_owned()
        }
    }
}

/// What a row of the chip's menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "ServerChipAct")
)]
pub enum Act {
    Connect,
    /// Shows ssh's question that has this ID.
    Ask {
        question: String,
    },
    Terminal,
    Settings,
}

/// The rows of the chip's menu.
pub fn acts(server: &Server) -> Vec<(String, Act)> {
    let first = match &server.state {
        ServerState::Disconnected => Some(("Connect", Act::Connect)),
        ServerState::Error { .. } => Some(("Reconnect", Act::Connect)),
        ServerState::NeedsYou { prompt_id } => {
            let question = prompt_id.clone();
            Some(("Sign in", Act::Ask { question }))
        }
        ServerState::Connected { .. } | ServerState::Connecting => None,
    };
    let terminal = format!("Open terminal on {}", server.setup.name);
    first
        .map(|(name, act)| (name.to_owned(), act))
        .into_iter()
        .chain([
            (terminal, Act::Terminal),
            ("Server settings".to_owned(), Act::Settings),
        ])
        .collect()
}

/// What can be done about a turn that didn't start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "ServerFix"))]
pub enum Fix {
    /// The agent's sign-in, in a terminal there.
    SignIn,
    /// Its install, the same way.
    Install,
    Terminal,
    Settings,
    PickFolder,
    /// ssh's own sign-in.
    ServerSignIn,
    CheckAgain,
}

/// The fixes that a card offers, with what their buttons say. `agent` is the
/// agent's name. One that this app doesn't know is left out.
pub fn fixes(card: &RefusalCard, agent: &str) -> Vec<(String, Fix)> {
    let server = &card.server;
    let known = |action: &String| {
        Some(match action.as_str() {
            "sign_in" => (format!("Sign in on {server}"), Fix::SignIn),
            "install" => (format!("Install {agent} on {server}"), Fix::Install),
            "terminal" => (format!("Open terminal on {server}"), Fix::Terminal),
            "settings" => ("Server settings".to_owned(), Fix::Settings),
            "pick_folder" => ("Pick another folder".to_owned(), Fix::PickFolder),
            "server_sign_in" => ("Sign in".to_owned(), Fix::ServerSignIn),
            "check_again" => ("Check again".to_owned(), Fix::CheckAgain),
            _ => return None,
        })
    };
    card.actions.iter().filter_map(known).collect()
}

/// What a card says once it is found fixed.
pub fn ready(card: &RefusalCard, agent: &str) -> String {
    format!(
        "{agent} is ready on {}. Send your message again.",
        card.server
    )
}

/// What the agent of a card is called: `tool`, the session's, where the card
/// names none.
pub fn agent_of(card: &RefusalCard, tool: &str, lineup: &Lineup) -> String {
    let id = card.provider_id.as_deref().unwrap_or(tool);
    if let Some(name) = run::name_there(id) {
        return name.to_owned();
    }
    let agent = lineup.agents.iter().find(|agent| agent.spec.id == id);
    agent.map_or_else(|| id.to_owned(), |agent| agent.spec.display_name.clone())
}

/// What `card` was refused for is fixed, by what was found on the server: the
/// agent is there, and isn't known to be signed out.
pub fn is_fixed(card: &RefusalCard, found: &Probe) -> bool {
    if found.platform != Platform::Posix || found.login_noise {
        return false;
    }
    let Some(id) = &card.provider_id else {
        return true;
    };
    let agent = found.agents.iter().find(|agent| agent.provider_id == *id);
    agent.is_some_and(|agent| agent.path.is_some() && agent.signed_in != Some(false))
}
