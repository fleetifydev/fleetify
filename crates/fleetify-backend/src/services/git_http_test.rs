//! A git server on `127.0.0.1` for tests: `git http-backend` (smart HTTP)
//! behind a check of the `Authorization` header, so a test can drive the
//! token path of a real clone, fetch or push without reaching GitHub. A
//! request without the expected header gets `401`, as GitHub answers for a
//! private repository; one with it reaches the repositories under the
//! server's root.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

/// A running server. It stops when dropped.
pub struct GitHttpServer {
    base: String,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}

struct ServerState {
    root: PathBuf,
    expected: String,
    refused: AtomicUsize,
    served: AtomicUsize,
}

impl GitHttpServer {
    /// Serve the bare repositories under `root`, to requests that carry
    /// `Authorization: Basic base64(x-access-token:<token>)`.
    pub async fn start(root: &Path, token: &str) -> Self {
        use base64::Engine;
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
        let state = Arc::new(ServerState {
            root: root.to_path_buf(),
            expected: format!("Basic {basic}"),
            refused: AtomicUsize::new(0),
            served: AtomicUsize::new(0),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port");
        let port = listener.local_addr().expect("its address").port();
        let app = axum::Router::new()
            .fallback(handle)
            .layer(DefaultBodyLimit::disable())
            .with_state(state.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            base: format!("http://127.0.0.1:{port}/"),
            state,
            task,
        }
    }

    /// `http://127.0.0.1:<port>/`.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The URL of the repository at `<root>/<path>`.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Requests refused for want of the expected header.
    pub fn refused(&self) -> usize {
        self.state.refused.load(Ordering::SeqCst)
    }

    /// Requests that carried it and reached git.
    pub fn served(&self) -> usize {
        self.state.served.load(Ordering::SeqCst)
    }
}

impl Drop for GitHttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle(
    State(state): State<Arc<ServerState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    if header("authorization") != state.expected {
        state.refused.fetch_add(1, Ordering::SeqCst);
        return (
            StatusCode::UNAUTHORIZED,
            [("WWW-Authenticate", "Basic realm=\"test\"")],
        )
            .into_response();
    }
    state.served.fetch_add(1, Ordering::SeqCst);
    match backend(&state.root, &method, &uri, &header, body).await {
        Ok(response) => response,
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Run `git http-backend` as a CGI program for one request.
async fn backend(
    root: &Path,
    method: &Method,
    uri: &Uri,
    header: &impl Fn(&str) -> String,
    body: Bytes,
) -> std::io::Result<Response> {
    use tokio::io::AsyncWriteExt;
    let mut cmd = fleetify_core::process::tokio_command("git");
    cmd.arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("REQUEST_METHOD", method.as_str())
        .env("PATH_INFO", uri.path())
        .env("QUERY_STRING", uri.query().unwrap_or(""))
        .env("CONTENT_TYPE", header("content-type"))
        .env("CONTENT_LENGTH", body.len().to_string())
        .env("HTTP_CONTENT_ENCODING", header("content-encoding"))
        .env("HTTP_GIT_PROTOCOL", header("git-protocol"))
        .env("REMOTE_USER", "test")
        .env("REMOTE_ADDR", "127.0.0.1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().expect("stdin");
    let writer = tokio::spawn(async move {
        let _ = stdin.write_all(&body).await;
    });
    let out = child.wait_with_output().await?;
    let _ = writer.await;

    // The CGI headers, a blank line, then the body.
    let text = &out.stdout;
    let (head_len, sep) = match find(text, b"\r\n\r\n") {
        Some(i) => (i, 4),
        None => (find(text, b"\n\n").unwrap_or(text.len()), 2),
    };
    let head = String::from_utf8_lossy(&text[..head_len]);
    let rest = text.get(head_len + sep..).unwrap_or(&[]).to_vec();
    let mut status = StatusCode::OK;
    let mut response = Response::builder();
    for line in head.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("status") {
            let code = value.split_whitespace().next().unwrap_or("200");
            status = code
                .parse::<u16>()
                .ok()
                .and_then(|c| StatusCode::from_u16(c).ok())
                .unwrap_or(StatusCode::OK);
        } else {
            response = response.header(name.trim(), value);
        }
    }
    Ok(response
        .status(status)
        .body(axum::body::Body::from(rest))
        .map_err(std::io::Error::other)?)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
