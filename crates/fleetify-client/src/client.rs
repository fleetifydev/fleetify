//! The REST calls.

use std::sync::Arc;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::protocol::{Message, NewSession, Session, Stopped};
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
        let path = session_path(session_id, "messages");
        self.call(Method::Get, path, query, None).await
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
        let path = session_path(session_id, "stop");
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

fn session_path(session_id: &str, what: &str) -> String {
    let id = utf8_percent_encode(session_id, PATH_PART);
    format!("/api/sessions/{id}/{what}")
}
