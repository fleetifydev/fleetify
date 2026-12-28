//! A session that runs on a server: its chip in the chat's head, and a turn
//! that didn't start there.

use fleetify_viewmodel::chat::RefusalCard;
use fleetify_viewmodel::remote::session::{
    acts, agent_of, fixes, ready, sentence, server_of, Act, Fix, NO_OWN_TOOLS,
};
use fleetify_viewmodel::remote::{standing, Deed};

use crate::{Core, ProviderTone};

/// The server that a session runs on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerChip {
    pub id: String,
    pub name: String,
    pub tone: ProviderTone,
    /// How the connection stands, in a sentence.
    pub sentence: String,
    pub rows: Vec<ServerChipRow>,
    /// What is said under the rows of its menu.
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerChipRow {
    pub name: String,
    pub act: Act,
}

/// A turn on a server that didn't start.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TurnRefusal {
    pub session_id: String,
    /// The message that the card is in.
    pub message_id: String,
    pub reason: String,
    pub message: String,
    pub actions: Vec<String>,
    pub server_id: String,
    pub server: String,
    /// The agent that it is about, unless it is the session's.
    pub agent_id: Option<String>,
    /// It was found fixed since.
    pub is_ready: bool,
}

impl TurnRefusal {
    pub(super) fn of(card: &RefusalCard, message_id: &str) -> Self {
        Self {
            session_id: card.session_id.clone(),
            message_id: message_id.to_owned(),
            reason: card.reason.clone(),
            message: card.message.clone(),
            actions: card.actions.clone(),
            server_id: card.connection_id.clone(),
            server: card.server.clone(),
            agent_id: card.provider_id.clone(),
            is_ready: card.ready,
        }
    }
}

impl From<TurnRefusal> for RefusalCard {
    fn from(refusal: TurnRefusal) -> Self {
        Self {
            reason: refusal.reason,
            message: refusal.message,
            actions: refusal.actions,
            connection_id: refusal.server_id,
            server: refusal.server,
            provider_id: refusal.agent_id,
            session_id: refusal.session_id,
            ready: refusal.is_ready,
        }
    }
}

/// What a card says of a turn that didn't start, and what its buttons do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusalLook {
    /// The agent's name.
    pub agent: String,
    /// What it says once it is fixed.
    pub ready: Option<String>,
    pub fixes: Vec<RefusalFix>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusalFix {
    pub name: String,
    pub fix: Fix,
}

#[uniffi::export]
impl Core {
    /// The server that a session runs on, if it runs on one that is saved. One
    /// that isn't started yet says itself where it is to run
    /// ([`DraftState::server_id`](crate::DraftState)).
    pub fn server_of(&self, session_id: &str) -> Option<String> {
        let sessions = self.view_models.sessions.sessions().snapshot().0;
        let session = sessions.iter().find(|session| session.id == session_id)?;
        let known = self.servers.watch();
        let known = known.borrow();
        server_of(session, &known.servers).map(|server| server.id.clone())
    }

    /// What the chat's head says of the server `id`.
    pub fn server_chip(&self, id: &str) -> Option<ServerChip> {
        let known = self.servers.watch();
        let known = known.borrow();
        let server = known.servers.get(id)?;
        let rows = acts(server).into_iter();
        Some(ServerChip {
            id: server.id.clone(),
            name: server.setup.name.clone(),
            tone: standing(&server.state).tone.into(),
            sentence: sentence(server),
            rows: rows
                .map(|(name, act)| ServerChipRow { name, act })
                .collect(),
            note: NO_OWN_TOOLS.to_owned(),
        })
    }

    pub fn refusal_look(&self, refusal: TurnRefusal) -> RefusalLook {
        let sessions = self.view_models.sessions.sessions().snapshot().0;
        let session = sessions.iter().find(|one| one.id == refusal.session_id);
        let tool = session.map_or("", |session| &*session.tool);
        let card = RefusalCard::from(refusal);
        let agent = agent_of(&card, tool, &self.view_models.agents.lineup().snapshot());
        let fixes = fixes(&card, &agent).into_iter();
        RefusalLook {
            ready: card.ready.then(|| ready(&card, &agent)),
            fixes: fixes.map(|(name, fix)| RefusalFix { name, fix }).collect(),
            agent,
        }
    }

    /// Looks whether it is fixed, which its card says then. Returns why that
    /// can't be found out.
    pub async fn check_refusal(&self, refusal: TurnRefusal) -> Option<String> {
        let sessions = self.view_models.sessions.sessions().snapshot().0;
        let session = sessions.iter().find(|one| one.id == refusal.session_id);
        let folder = session.and_then(|session| session.remote_workdir.clone());
        let (servers, chats) = (self.servers.clone(), self.view_models.chats.clone());
        let checked = self.link.handle().spawn(async move {
            let message = refusal.message_id.clone();
            let card = RefusalCard::from(refusal);
            if servers.is_fixed(&card, folder).await? {
                chats.refusal_fixed(&card.session_id, &message);
            }
            Ok::<_, String>(())
        });
        let checked = checked.await;
        checked.unwrap_or_else(|error| Err(error.to_string())).err()
    }

    /// Shows what ssh asks for the server `id`, or connects to it, which has ssh
    /// ask.
    pub fn sign_in_to_server(&self, id: String) {
        let question = self.servers.watch();
        let question = question
            .borrow()
            .servers
            .question_of(&id)
            .map(str::to_owned);
        if let Some(question) = question {
            return self.servers.open_prompt(&question);
        }
        let servers = self.servers.clone();
        // How it goes comes as the connection's state.
        self.link
            .handle()
            .spawn(async move { servers.run(Deed::Connect, &id).await });
    }
}
