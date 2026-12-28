//! What a chat's messages name that isn't in the chat.

use std::collections::HashMap;

use fleetify_client::protocol::{Attachment, Session};
use fleetify_viewmodel::chat::turns::Reads;
use fleetify_viewmodel::chat::Transcript;
use fleetify_viewmodel::mentions::Mentions;
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::sessions::Sessions;

use super::messages::AgentRun;

/// Who the messages name. They are read again when it changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Known {
    /// By their IDs.
    pub sessions: HashMap<String, KnownSession>,
    pub mentions: Mentions,
    /// The agents that the chat's own started.
    pub agents: Vec<KnownAgent>,
    /// The names of the attached servers, by their slugs.
    servers: Vec<(String, String)>,
    /// How the user wants to read them.
    pub reads: Reads,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownSession {
    pub title: String,
    pub folder: String,
    /// Its agent.
    pub tool: String,
    /// The whole path of its folder.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownAgent {
    /// The call that started it.
    pub call: String,
    pub id: String,
    pub description: String,
    pub status: AgentRun,
}

impl Known {
    pub fn of(
        transcript: &Transcript,
        sessions: &Sessions,
        servers: &[Attachment],
        reads: Reads,
    ) -> Self {
        let folder = |session: &Session| folder_name(&session.project_path).to_owned();
        let names = sessions
            .0
            .iter()
            .flat_map(|session| [&*session.title, folder_name(&session.project_path)]);
        Self {
            mentions: Mentions::new(names),
            sessions: sessions
                .0
                .iter()
                .map(|session| {
                    let known = KnownSession {
                        title: session.title.clone(),
                        folder: folder(session),
                        tool: session.tool.clone(),
                        path: session.project_path.clone(),
                    };
                    (session.id.clone(), known)
                })
                .collect(),
            agents: transcript
                .subagents
                .iter()
                .filter_map(|agent| {
                    Some(KnownAgent {
                        call: agent.tool_use_id.clone()?,
                        id: agent.id.clone(),
                        description: agent.description.clone(),
                        status: agent.status.into(),
                    })
                })
                .collect(),
            reads,
            servers: servers
                .iter()
                .map(|server| (server.slug.clone(), server.server.name.clone()))
                .collect(),
        }
    }

    /// The name of the server that the session's tools call `slug`.
    pub fn server_name(&self, slug: &str) -> String {
        let server = self.servers.iter().find(|(known, _)| known == slug);
        server.map_or(slug, |(_, name)| name).to_owned()
    }
}
