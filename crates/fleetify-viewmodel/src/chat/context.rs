//! What a chat knows of the world around it, and what it asks of it.

use std::collections::BTreeMap;

use fleetify_client::protocol::CommandFrame;

use super::message::Attachment;

/// How many messages are asked for at a time.
pub(super) const PAGE: u32 = 50;

/// Something for the driver to do. A chat does no I/O of its own.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Effect {
    Follow(String),
    FollowAfresh(String),
    Unfollow(String),
    Write(CommandFrame),
    /// Don't write a command again.
    Forget(String),
    /// Ask the backend for messages, and give them to the chat with `ask`.
    Fetch {
        session_id: String,
        ask: u64,
        what: Rows,
    },
    /// A session's status, before the backend says it.
    Status(String, &'static str),
    /// The draft of a session, written better, or why it wasn't.
    Enhanced(String, Result<String, EnhanceError>),
}

/// Which messages to ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rows {
    /// The newest [`PAGE`].
    Newest,
    /// The newest [`PAGE`] written before a time.
    Before(String),
    /// What the agent itself kept of the conversation.
    AgentHistory,
}

/// Why a draft wasn't written better.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnhanceError {
    #[error("Enhance already in flight")]
    InFlight,
    #[error("Enhance timed out")]
    TimedOut,
    #[error("{0}")]
    Refused(String),
    #[error("the app is closing")]
    Closed,
}

/// What a chat needs to know of a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Known {
    pub title: String,
    pub project_path: String,
    /// Whether its agent has a conversation of its own.
    pub has_agent_history: bool,
}

/// What every chat may look at.
#[derive(Default)]
pub(super) struct World {
    pub sessions: BTreeMap<String, Known>,
    /// The servers attached to each session.
    pub servers: BTreeMap<String, Vec<Attachment>>,
}

impl World {
    /// The server attached to a session as `slug`.
    pub fn server(&self, session_id: &str, slug: &str) -> Option<&Attachment> {
        let attached = self.servers.get(session_id)?;
        attached.iter().find(|server| server.slug == slug)
    }

    /// The name of the server attached as `slug`, to `session_id` or else to
    /// any session. Without one, as after it was renamed, the slug.
    pub fn server_name(&self, session_id: &str, slug: &str) -> String {
        let any = || self.servers.values().flatten().find(|s| s.slug == slug);
        match self.server(session_id, slug).or_else(any) {
            Some(server) => server.server.name.clone(),
            None => slug.to_owned(),
        }
    }
}

/// Makes the names of what is new.
pub(super) type Ids = Box<dyn FnMut() -> String + Send>;

/// What a chat works with while it takes something in.
pub(super) struct Cx<'a> {
    /// Unix milliseconds.
    pub now: i64,
    pub world: &'a World,
    pub ids: &'a mut Ids,
    pub asks: &'a mut u64,
    pub out: &'a mut Vec<Effect>,
    /// Sessions to follow because this one gave them work.
    pub follow: &'a mut Vec<String>,
}

impl Cx<'_> {
    pub fn id(&mut self) -> String {
        (self.ids)()
    }

    /// A number no other ask has.
    pub fn ask(&mut self) -> u64 {
        *self.asks += 1;
        *self.asks
    }

    pub fn tell(&mut self, effect: Effect) {
        self.out.push(effect);
    }
}
