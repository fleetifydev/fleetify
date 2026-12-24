//! The REST calls.

use std::sync::Arc;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::Value;

use crate::protocol::{AgentMessage, Message, NewSession, Session, SessionChange, Stopped};
use crate::transport::{Method, Request, Transport, TransportError};

/// What a path's part keeps as it is: RFC 3986's unreserved characters.
const PATH_PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Why a call didn't give its answer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// The backend refused the access token, and a new one too.
    #[error("the backend refused the sign-in")]
    Unauthorized,
    /// The backend refused the call, and said why.
    #[error("the backend answered {status}: {message}")]
    Refused { status: u16, message: String },
    /// The answer isn't what the route promises.
    #[error("the backend's answer can't be read: {0}")]
    Unreadable(#[from] serde_json::Error),
}

/// The backend's routes, over a [`Transport`]. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self { transport }
    }

    /// The transport the calls go over, for `live::connect`.
    pub fn transport(&self) -> Arc<dyn Transport> {
        self.transport.clone()
    }

    /// The user's sessions, pinned ones first, then by group and place.
    pub async fn sessions(&self, include_archived: bool) -> Result<Vec<Session>, ClientError> {
        let query = vec![("include_archived", include_archived.to_string())];
        self.call(Method::Get, "/api/sessions".into(), query, None)
            .await
    }

    /// Creates a session. No agent starts until something is sent to it.
    pub async fn create_session(&self, session: &NewSession) -> Result<Session, ClientError> {
        let body = serde_json::to_value(session)?;
        self.call(Method::Post, "/api/sessions".into(), vec![], Some(body))
            .await
    }

    /// Changes `session_id`, and gives it as it is now.
    pub async fn update_session(
        &self,
        session_id: &str,
        change: &SessionChange,
    ) -> Result<Session, ClientError> {
        let body = serde_json::to_value(change)?;
        let path = session_path(session_id);
        self.call(Method::Patch, path, vec![], Some(body)).await
    }

    /// Makes a session with a copy of `session_id`'s messages.
    pub async fn fork_session(&self, session_id: &str) -> Result<Session, ClientError> {
        self.act_on(session_id, "fork").await
    }

    /// Ends `session_id`'s turn and its agent's process, for a new one with
    /// the next message.
    pub async fn restart_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "restart").await.map(done)
    }

    /// As [`restart_session`](Self::restart_session), and its agent starts a
    /// new conversation. The messages stay.
    pub async fn reset_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "reset").await.map(done)
    }

    /// Stops `session_id` and takes it off the list. It is kept.
    pub async fn archive_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "archive").await.map(done)
    }

    /// Removes `session_id` for good: its messages, and the worktree the app
    /// made for it, with what is uncommitted there.
    pub async fn delete_session(&self, session_id: &str) -> Result<(), ClientError> {
        let path = session_path(session_id);
        self.call(Method::Delete, path, vec![], None)
            .await
            .map(done)
    }

    async fn act_on<T: DeserializeOwned>(
        &self,
        session_id: &str,
        what: &str,
    ) -> Result<T, ClientError> {
        let path = format!("{}/{what}", session_path(session_id));
        self.call(Method::Post, path, vec![], None).await
    }

    /// The newest messages of `session_id`, oldest first: at most `limit`
    /// (the backend gives 1 to 200), written before `before` when given, a
    /// message's [`timestamp`](Message::timestamp).
    pub async fn messages(
        &self,
        session_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ClientError> {
        let mut query = vec![("limit", limit.to_string())];
        query.extend(before.map(|at| ("before", at.to_owned())));
        let path = format!("{}/messages", session_path(session_id));
        self.call(Method::Get, path, query, None).await
    }

    /// What `session_id`'s agent itself kept of its conversation, oldest
    /// first, for a session the backend stored no messages of.
    /// Rows that can't be read are left out.
    pub async fn agent_history(&self, session_id: &str) -> Result<Vec<AgentMessage>, ClientError> {
        let path = format!("{}/claude-history", session_path(session_id));
        let rows: Vec<Value> = self.call(Method::Get, path, vec![], None).await?;
        let read = |row| serde_json::from_value(row).ok();
        Ok(rows.into_iter().filter_map(read).collect())
    }

    /// Empties `session_id`'s conversation. Its agent starts a new one with
    /// the next message.
    pub async fn clear_messages(&self, session_id: &str) -> Result<(), ClientError> {
        let path = format!("{}/messages", session_path(session_id));
        self.call(Method::Delete, path, vec![], None)
            .await
            .map(done)
    }

    /// Stops `session_id`: ends its turn and its agent's process.
    /// `command_id` makes the call safe to repeat for a session another
    /// backend runs.
    pub async fn stop(
        &self,
        session_id: &str,
        command_id: Option<&str>,
    ) -> Result<Stopped, ClientError> {
        let query = command_id.map(|id| ("command_id", id.to_owned()));
        let path = format!("{}/stop", session_path(session_id));
        self.call(Method::Post, path, query.into_iter().collect(), None)
            .await
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: String,
        query: Vec<(&'static str, String)>,
        body: Option<Value>,
    ) -> Result<T, ClientError> {
        let request = Request {
            method,
            path,
            query,
            body,
        };
        let mut response = self.transport.request(request.clone()).await?;
        // The token expired, or was signed out elsewhere: a refused call did
        // nothing, so it can be made again.
        if response.status == 401 && self.transport.renew_access().await {
            response = self.transport.request(request).await?;
        }
        match response.status {
            200..=299 => Ok(serde_json::from_slice(&response.body)?),
            401 => Err(ClientError::Unauthorized),
            status => Err(ClientError::Refused {
                status,
                message: String::from_utf8_lossy(&response.body).into_owned(),
            }),
        }
    }
}

fn session_path(session_id: &str) -> String {
    let id = utf8_percent_encode(session_id, PATH_PART);
    format!("/api/sessions/{id}")
}

/// Takes an answer that says no more than that it was done.
fn done(_: IgnoredAny) {}
