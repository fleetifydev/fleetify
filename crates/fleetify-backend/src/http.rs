use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::DefaultBodyLimit;
use axum::http::{Method, Uri};
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::access::{self, AccessPolicy};
use crate::log_budget::LogBudget;
use crate::routers::{
    accounts, auth as auth_router, browser, chat, cli_sessions, docker, events, features, fleet,
    fs, groups, internal, library, marketplace, mcp, messages, metrics, plugins, prompt, prompts,
    providers, remote, routing, runtime, session_backends, sessions, side_question, usage, user,
    workspace, AppState,
};
use crate::ui::{self, UiAssets, UiFiles};

/// The health route. It answers `{"status":"ok","version":…}`, with the
/// version the backend was built as, and the shell polls it at startup
/// before its warm-up talks to the backend.
pub const HEALTH_PATH: &str = "/healthz";

/// Build the axum app. Single origin: `/healthz`, `/api/*` (auth'd),
/// `/events/status` SSE, the CSP report route, and, with `ui`, the release
/// UI's files as the fallback ([`crate::ui`]). No CORS: the app's pages come
/// from this origin (or, in dev, through the Vite proxy). [`access::guard`]
/// wraps all of it, the UI files and the 404s included.
pub fn app(state: AppState, ui: Option<UiAssets>, policy: AccessPolicy) -> Router {
    // The routes this build's intelligence adds (none in the basic build,
    // where their paths answer 404 like any other unknown one). Nothing of a
    // session another backend holds reaches them, nor the sessions open in
    // other apps while the user doesn't let Fleet see them.
    let extra = state
        .intelligence
        .routes()
        .layer(from_fn_with_state(
            state.auth.pool.clone(),
            crate::services::cli_sessions::settings::withhold_elsewhere_requests,
        ))
        .layer(from_fn_with_state(
            crate::session_backends::Sink::Intelligence,
            crate::session_backends::refuse_display_only_requests,
        ));
    let api = sessions::router()
        .merge(cli_sessions::router())
        .merge(messages::router())
        .merge(groups::router())
        .merge(fs::router())
        .merge(remote::router())
        .merge(docker::router())
        .merge(providers::router())
        .merge(accounts::router())
        .merge(usage::router())
        .merge(metrics::router())
        .merge(plugins::router())
        .merge(marketplace::router())
        .merge(library::router())
        .merge(prompts::router())
        .merge(routing::router())
        .merge(runtime::router())
        .merge(features::router())
        .merge(mcp::router())
        .merge(auth_router::router())
        .merge(fleet::router())
        .merge(user::router())
        .merge(workspace::router())
        .merge(prompt::router())
        .merge(session_backends::router())
        .merge(side_question::router())
        .merge(extra)
        // A backend session's ID reaches no `/sessions/{id}/…` handler but
        // its history's (`crate::session_backends`). Last, so it covers every
        // route above.
        .layer(axum::middleware::from_fn(
            crate::session_backends::local_session_routes_only,
        ));

    // Loopback-gated internal endpoints (no JWT auth): each handler checks
    // the internal secret, sent as `X-Fleet-Internal: <secret>` or, on the
    // MCP permission route, `Authorization: Bearer <secret>`; the remote
    // askpass route checks its ssh run's one-shot token instead. Mounted at
    // `/api/internal`, which the access guard asks for no API token: the
    // shell and the agents' helper processes call them with the secret.
    let internal_api = internal::router()
        .merge(browser::internal_router())
        .merge(remote::internal_router());

    // The report route's log lines have a budget of their own.
    let csp_log = Arc::new(LogBudget::default());
    let routed = Router::new()
        .route(HEALTH_PATH, get(healthz))
        .route(
            ui::CSP_REPORT_PATH,
            post(move |body: Bytes| ui::csp_report(Arc::clone(&csp_log), body))
                .layer(DefaultBodyLimit::max(ui::CSP_REPORT_MAX_BYTES)),
        )
        .nest("/api", api)
        .nest("/api/internal", internal_api)
        .merge(events::router())
        .merge(chat::router())
        .merge(browser::ws_router())
        .merge(remote::ws_router())
        .with_state(state);

    // The nested routers have no fallback of their own, so a path under
    // `/api` that no route matches ends here too: an empty 404.
    let routed = match ui {
        Some(assets) => {
            let files = UiFiles::new(assets, policy.port);
            routed.fallback(move |method: Method, uri: Uri| {
                let files = files.clone();
                async move { files.respond(&method, uri.path()) }
            })
        }
        None => routed,
    };
    // Last, so it is the outermost layer: axum applies a layer only to the
    // routes and fallback added before it.
    routed.layer(from_fn_with_state(policy, access::guard))
}

/// The crate's version is the workspace's, which each release bumps along
/// with the app's other version files.
async fn healthz() -> Json<Value> {
    Json(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

/// How long a client has to send a request's headers: on a new connection,
/// and on a kept-alive one from the end of the last response. axum's `serve`
/// sets no timer, so a connection that never finished its headers (or sat
/// idle) stayed open for good. A response being streamed (SSE) and an
/// upgraded WebSocket aren't reading headers, so it never cuts them off.
pub(crate) const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves `router` on `listener` over HTTP/1.1 (with upgrades, for the
/// WebSockets) until `shutdown` resolves, as axum's `serve` with graceful
/// shutdown did, but with `header_read_timeout` ([`HEADER_READ_TIMEOUT`]).
/// Once `shutdown` resolves it stops accepting, lets each connection finish
/// what it's doing, and returns when they have all closed.
pub(crate) async fn serve_connections(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
    header_read_timeout: Duration,
) {
    use hyper_util::rt::{TokioIo, TokioTimer};
    use hyper_util::service::TowerToHyperService;

    // Connections watch `signal` close to start shutting down; the loop
    // waits for `closed` to have no receivers left.
    let (signal_tx, signal_rx) = tokio::sync::watch::channel(());
    let (closed_tx, closed_rx) = tokio::sync::watch::channel(());
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let stream = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(e) => {
                    // Out of file descriptors, say: back off, as axum does.
                    tracing::debug!(error = %e, "accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let service = TowerToHyperService::new(router.clone());
        let signal_tx = signal_tx.clone();
        let closed_rx = closed_rx.clone();
        tokio::spawn(async move {
            let mut builder = hyper::server::conn::http1::Builder::new();
            builder
                .timer(TokioTimer::new())
                .header_read_timeout(header_read_timeout);
            let conn = builder
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades();
            let mut conn = std::pin::pin!(conn);
            tokio::select! {
                result = conn.as_mut() => {
                    if let Err(e) = result {
                        tracing::trace!(error = %e, "connection ended with an error");
                    }
                }
                () = signal_tx.closed() => {
                    conn.as_mut().graceful_shutdown();
                    let _ = conn.as_mut().await;
                }
            }
            drop(closed_rx);
        });
    }
    // No new connections from here: the socket closes now, not once the
    // open connections have finished.
    drop(listener);
    drop(signal_rx);
    drop(closed_rx);
    closed_tx.closed().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server with one route, `GET /ok`, and the timeout given; and a
    /// sender that shuts it down.
    async fn server(timeout: Duration) -> (std::net::SocketAddr, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new().route("/ok", get(|| async { "ok" }));
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(serve_connections(
            listener,
            router,
            async {
                let _ = rx.await;
            },
            timeout,
        ));
        (addr, tx)
    }

    /// Reads until the server closes the connection; panics if it hasn't
    /// within 5 s.
    async fn until_closed(stream: &mut tokio::net::TcpStream) -> String {
        let mut out = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut out))
            .await
            .expect("the server kept the connection open")
            .unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Whether a listening socket is still open at `addr` with nobody
    /// accepting on it: a connection goes through, and a request on it gets
    /// no answer at all. Tests run in parallel, so once the server's socket
    /// is closed another test may bind the same port; that server answers
    /// (or closes), which this tells apart.
    async fn left_listening(addr: std::net::SocketAddr) -> bool {
        let Ok(mut s) = tokio::net::TcpStream::connect(addr).await else {
            return false;
        };
        let _ = s
            .write_all(b"GET /probe HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await;
        let mut buf = [0u8; 1];
        tokio::time::timeout(Duration::from_secs(1), s.read(&mut buf))
            .await
            .is_err()
    }

    #[tokio::test]
    async fn a_request_is_answered() {
        let (addr, _stop) = server(Duration::from_secs(5)).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /ok HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let answer = until_closed(&mut s).await;
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("ok"), "{answer}");
    }

    #[tokio::test]
    async fn a_connection_that_never_finishes_its_headers_is_closed() {
        let (addr, _stop) = server(Duration::from_millis(300)).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /ok HTTP/1.1\r\nHost: x\r\n")
            .await
            .unwrap();
        let answer = until_closed(&mut s).await;
        assert!(!answer.contains("200 OK"), "{answer}");
    }

    #[tokio::test]
    async fn an_idle_kept_alive_connection_is_closed() {
        let (addr, _stop) = server(Duration::from_millis(300)).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /ok HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        // The answer, then nothing more: the server closes it.
        let answer = until_closed(&mut s).await;
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    }

    #[tokio::test]
    async fn shutting_down_refuses_new_connections_while_open_ones_finish() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                "slow"
            }),
        );
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(serve_connections(
            listener,
            router,
            async {
                let _ = stopped.await;
            },
            Duration::from_secs(30),
        ));
        // A request still being answered keeps the server draining.
        let mut open = tokio::net::TcpStream::connect(addr).await.unwrap();
        open.write_all(b"GET /slow HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.send(()).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !left_listening(addr).await,
            "the server kept its socket open while it shut down"
        );
        let answer = until_closed(&mut open).await;
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("slow"), "{answer}");
    }

    #[tokio::test]
    async fn shutting_down_stops_accepting_and_returns() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new().route("/ok", get(|| async { "ok" }));
        let served = tokio::spawn(serve_connections(
            listener,
            router,
            async {},
            Duration::from_secs(5),
        ));
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .expect("serve_connections didn't return after the shutdown")
            .unwrap();
        assert!(!left_listening(addr).await);
    }
}
