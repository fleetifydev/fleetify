//! The transport to a backend on this machine: HTTP and a WebSocket on
//! `127.0.0.1`, never through a proxy.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::transport::{
    Body, BoxFuture, ByteStream, Method, OpenAnswer, Request, Response, Socket, Transport,
    TransportError,
};

/// The header that carries the app's own token.
const API_TOKEN_HEADER: &str = "X-Fleetify-Token";
/// How long a connection to this machine may take, the WebSocket's handshake
/// included.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// How long a request may take. A stop waits for the agent to exit.
const REQUEST_WAIT: Duration = Duration::from_secs(120);
/// How long one may take that asks the user something or clones a repository.
/// The backend gives up on it long before.
const SLOW_WAIT: Duration = Duration::from_secs(60 * 60);
/// How long an event stream may be silent. The backend writes a comment every
/// 30 seconds.
const STREAM_SILENCE: Duration = Duration::from_secs(90);

/// Gives the signed-in user's access token, or why there is none:
/// [`TransportError::SignedOut`] or [`TransportError::SignInUnreachable`].
/// Called with `true`, a new one, whatever the age of the last.
pub type AccessTokens =
    Box<dyn Fn(bool) -> BoxFuture<'static, Result<String, TransportError>> + Send + Sync>;

/// The [`Transport`] to a backend in this process or on this machine.
pub struct LoopbackTransport {
    port: Box<dyn Fn() -> Option<u16> + Send + Sync>,
    api_token: String,
    tokens: AccessTokens,
    http: reqwest::Client,
    /// For answers that go on.
    streams: reqwest::Client,
}

impl LoopbackTransport {
    /// `port` gives the backend's port once it is known to be the backend
    /// that listens there, and `None` before: until then nothing is sent, so
    /// no other program on that port sees a token. `api_token` is the one the
    /// backend was started with.
    pub fn new(
        port: impl Fn() -> Option<u16> + Send + Sync + 'static,
        api_token: String,
        tokens: AccessTokens,
    ) -> Result<Self, TransportError> {
        let client = || {
            fleetify_core::loopback::http_client_builder()
                .connect_timeout(CONNECT_WAIT)
                // The backend's API doesn't redirect, and the tokens stay here.
                .redirect(reqwest::redirect::Policy::none())
        };
        let http = client().timeout(REQUEST_WAIT).build().map_err(connection)?;
        let streams = client()
            .read_timeout(STREAM_SILENCE)
            .build()
            .map_err(connection)?;
        Ok(Self {
            port: Box::new(port),
            api_token,
            tokens,
            http,
            streams,
        })
    }

    /// The backend's port and the user's access token, both needed for
    /// anything that is sent.
    async fn access(&self) -> Result<(u16, String), TransportError> {
        let port = (self.port)().ok_or(TransportError::NotUp)?;
        Ok((port, (self.tokens)(false).await?))
    }

    /// `request` as `http` sends it.
    async fn call(
        &self,
        http: &reqwest::Client,
        request: Request,
    ) -> Result<reqwest::RequestBuilder, TransportError> {
        let (port, token) = self.access().await?;
        let url = format!("http://127.0.0.1:{port}{}", request.path);
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut call = http
            .request(method, url)
            .header(API_TOKEN_HEADER, &self.api_token)
            .bearer_auth(token);
        if request.is_slow {
            call = call.timeout(SLOW_WAIT);
        }
        if !request.query.is_empty() {
            call = call.query(&request.query);
        }
        if let Some(body) = &request.body {
            let (kind, body) = match body {
                Body::Json(body) => ("application/json", body.to_string().into_bytes()),
                Body::File(file) => ("application/octet-stream", file.to_vec()),
            };
            call = call.header(reqwest::header::CONTENT_TYPE, kind).body(body);
        }
        Ok(call)
    }

    async fn exchange(&self, request: Request) -> Result<Response, TransportError> {
        let call = self.call(&self.http, request).await?;
        let answer = call.send().await.map_err(connection)?;
        let status = answer.status().as_u16();
        let body = answer.bytes().await.map_err(connection)?.to_vec();
        Ok(Response { status, body })
    }

    async fn stream(&self, request: Request) -> Result<OpenAnswer, TransportError> {
        let call = self.call(&self.streams, request).await?;
        let call = call.header(reqwest::header::ACCEPT, "text/event-stream");
        let answer = call.send().await.map_err(connection)?;
        Ok(OpenAnswer {
            status: answer.status().as_u16(),
            body: Box::new(LoopbackStream(answer)),
        })
    }

    async fn events(&self, path: String) -> Result<Box<dyn ByteStream>, TransportError> {
        let request = Request {
            method: Method::Get,
            path,
            query: vec![],
            body: None,
            is_slow: false,
        };
        let answer = self.stream(request).await?;
        match answer.status {
            200..=299 => Ok(answer.body),
            status => Err(TransportError::Refused { status }),
        }
    }

    async fn upgrade(&self, path: String) -> Result<Box<dyn Socket>, TransportError> {
        let (port, token) = self.access().await?;
        // The routes read the access token from the query only.
        let token = utf8_percent_encode(&token, NON_ALPHANUMERIC);
        let mut request = format!("ws://127.0.0.1:{port}{path}?token={token}")
            .into_client_request()
            .map_err(connection)?;
        let api_token = HeaderValue::from_str(&self.api_token).map_err(connection)?;
        request.headers_mut().insert(API_TOKEN_HEADER, api_token);
        // A tool's output comes in one frame, however long it is.
        let config = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        let opening = async {
            let stream = TcpStream::connect(("127.0.0.1", port))
                .await
                .map_err(connection)?;
            stream.set_nodelay(true).map_err(connection)?;
            tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                .await
                .map_err(connection)
        };
        let (stream, _) = tokio::time::timeout(CONNECT_WAIT, opening)
            .await
            .map_err(connection)??;
        Ok(Box::new(LoopbackSocket(stream)))
    }
}

impl Transport for LoopbackTransport {
    fn request(&self, request: Request) -> BoxFuture<'_, Result<Response, TransportError>> {
        Box::pin(self.exchange(request))
    }

    fn open_answer(&self, request: Request) -> BoxFuture<'_, Result<OpenAnswer, TransportError>> {
        Box::pin(self.stream(request))
    }

    fn open_socket(&self, path: &str) -> BoxFuture<'_, Result<Box<dyn Socket>, TransportError>> {
        Box::pin(self.upgrade(path.to_owned()))
    }

    fn open_events(
        &self,
        path: &str,
    ) -> BoxFuture<'_, Result<Box<dyn ByteStream>, TransportError>> {
        Box::pin(self.events(path.to_owned()))
    }

    fn renew_access(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { (self.tokens)(true).await.is_ok() })
    }
}

struct LoopbackStream(reqwest::Response);

impl ByteStream for LoopbackStream {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Vec<u8>, TransportError>>> {
        Box::pin(async {
            let read = self.0.chunk().await.map_err(connection).transpose()?;
            Some(read.map(|bytes| bytes.to_vec()))
        })
    }
}

struct LoopbackSocket(WebSocketStream<TcpStream>);

impl Socket for LoopbackSocket {
    fn send(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            let message = Message::Text(text.into());
            self.0.send(message).await.map_err(connection)
        })
    }

    fn receive(&mut self) -> BoxFuture<'_, Option<Result<String, TransportError>>> {
        Box::pin(async {
            loop {
                match self.0.next().await? {
                    Ok(Message::Text(text)) => return Some(Ok(text.as_str().to_owned())),
                    Ok(Message::Close(_)) => return None,
                    Ok(_) => {}
                    Err(error) => return Some(Err(connection(error))),
                }
            }
        })
    }
}

/// `error` and what caused it, in one line.
fn connection(error: impl std::error::Error) -> TransportError {
    let mut line = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        line = format!("{line}: {error}");
        cause = error.source();
    }
    TransportError::Connection(line)
}
