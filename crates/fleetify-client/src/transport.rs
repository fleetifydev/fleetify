//! How the client reaches a backend.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

/// A future a [`Transport`] answers with.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The way to one backend: its requests, and its sockets. It adds
/// what the backend asks of a caller (the user's access token, the app's own
/// token), so nothing above it handles either.
pub trait Transport: Send + Sync {
    /// Sends `request` and reads the whole answer, whatever its status.
    fn request(&self, request: Request) -> BoxFuture<'_, Result<Response, TransportError>>;

    /// Sends `request` and gives the answer as it comes, whatever its status.
    fn open_answer(&self, request: Request) -> BoxFuture<'_, Result<OpenAnswer, TransportError>>;

    /// Opens the socket at `path`.
    fn open_socket(&self, path: &str) -> BoxFuture<'_, Result<Box<dyn Socket>, TransportError>>;

    /// Opens the stream of server-sent events at `path`.
    fn open_events(&self, path: &str)
        -> BoxFuture<'_, Result<Box<dyn ByteStream>, TransportError>>;

    /// Gets a new access token after the backend refused the one it was
    /// sent. Whether there is one to try again with.
    fn renew_access(&self) -> BoxFuture<'_, bool>;
}

/// An open socket. Dropping it closes it.
pub trait Socket: Send {
    /// Writes one text frame.
    fn send(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>>;

    /// The next text frame, or `None` once the socket is closed. A future
    /// dropped before it is done loses no frame.
    fn receive(&mut self) -> BoxFuture<'_, Option<Result<String, TransportError>>>;
}

/// An answer that goes on, read as it comes. Dropping it closes it.
pub trait ByteStream: Send {
    /// The next bytes, or `None` at the end.
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, TransportError>>>;
}

/// The methods the backend's routes use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

/// A request to one of the backend's routes.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    /// The path from the root (`/api/sessions`), its parts percent-encoded.
    pub path: String,
    /// The query's names and values, not encoded yet.
    pub query: Vec<(&'static str, String)>,
    pub body: Option<Body>,
    /// The answer can take many minutes: the user is asked something first, or
    /// a repository is cloned.
    pub is_slow: bool,
}

/// What a request carries.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Json(Value),
    /// A file, as it is.
    File(Arc<[u8]>),
}

/// What a route answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// What a route answers, read as it comes.
pub struct OpenAnswer {
    pub status: u16,
    pub body: Box<dyn ByteStream>,
}

/// Why nothing came back from the backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    /// It hasn't started, or its start failed.
    #[error("the backend isn't up")]
    NotUp,
    /// There is no access token to send.
    #[error("nobody is signed in")]
    SignedOut,
    /// The user's access token ran out, and the sign-in server can't be
    /// reached for a new one. They are still signed in.
    #[error("the sign-in server can't be reached")]
    SignInUnreachable,
    /// The backend refused to open the stream.
    #[error("the backend answered {status}")]
    Refused { status: u16 },
    /// The connection failed or broke.
    #[error("{0}")]
    Connection(String),
}
