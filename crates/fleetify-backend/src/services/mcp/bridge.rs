//! Bridges from the gateway to remote MCP servers on the older transports:
//! the HTTP+SSE transport (`type: "sse"`) and WebSocket (`type: "ws"`).
//!
//! An agent always speaks Streamable HTTP to the gateway. For an `sse` or
//! `ws` server the gateway can't just pass requests through, so each agent
//! MCP session gets a [`Bridge`]: one upstream connection, its requests'
//! answers matched back by JSON-RPC id, the server's own requests offered to
//! a hook (the gateway answers elicitation with a Fleet card) and everything
//! else streamed to the agent's `GET`. A bridge closes on `DELETE`, when the
//! server ends the connection, or after half an hour unused.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};

use super::elicitation::SseSplitter;
use super::gateway;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Called with a request the server sends the client; the result to answer
/// it with, or `None` to pass it on to the agent.
pub type RequestHook =
    Arc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = Option<Value>> + Send>> + Send + Sync>;

enum Upstream {
    /// HTTP+SSE: messages are POSTed to the endpoint the stream named.
    Sse {
        post_url: String,
        server: String,
        cfg: Value,
    },
    /// WebSocket: text frames.
    Ws { tx: mpsc::Sender<String> },
}

/// One agent MCP session's connection to an `sse` or `ws` server.
pub struct Bridge {
    upstream: Upstream,
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    events: broadcast::Sender<Value>,
    last_used: Mutex<Instant>,
    closed: AtomicBool,
}

fn bridges() -> &'static Mutex<HashMap<String, Arc<Bridge>>> {
    static B: OnceLock<Mutex<HashMap<String, Arc<Bridge>>>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The open bridge `id` (the gateway's `Mcp-Session-Id` for the agent).
pub fn get(id: &str) -> Option<Arc<Bridge>> {
    let bridge = lock(bridges()).get(id).cloned()?;
    if bridge.closed.load(Ordering::SeqCst) {
        lock(bridges()).remove(id);
        return None;
    }
    *lock(&bridge.last_used) = Instant::now();
    Some(bridge)
}

/// Close the bridge `id`.
pub fn remove(id: &str) {
    if let Some(bridge) = lock(bridges()).remove(id) {
        bridge.closed.store(true, Ordering::SeqCst);
    }
}

/// Open a bridge to `server` (an `sse` or `ws` config): its id and the
/// bridge.
pub async fn open(server: &str, cfg: &Value, hook: RequestHook) -> Result<(String, Arc<Bridge>)> {
    start_reaper();
    let url = cfg
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("{server} has no url"))?
        .to_string();
    let headers = credential_headers(server, cfg).await;
    let (upstream, incoming) = match cfg.get("type").and_then(Value::as_str) {
        Some("sse") => {
            let (post_url, incoming) = sse_connect(&url, headers).await?;
            (
                Upstream::Sse {
                    post_url,
                    server: server.to_string(),
                    cfg: cfg.clone(),
                },
                incoming,
            )
        }
        Some("ws") => {
            let (tx, incoming) = ws_connect(&url, &headers).await?;
            (Upstream::Ws { tx }, incoming)
        }
        other => bail!("{server}: no bridge for type {other:?}"),
    };
    let (events, _) = broadcast::channel(256);
    let bridge = Arc::new(Bridge {
        upstream,
        pending: Mutex::new(HashMap::new()),
        events,
        last_used: Mutex::new(Instant::now()),
        closed: AtomicBool::new(false),
    });
    let id = uuid::Uuid::new_v4().to_string();
    lock(bridges()).insert(id.clone(), Arc::clone(&bridge));
    tokio::spawn(read_loop(Arc::clone(&bridge), id.clone(), incoming, hook));
    Ok((id, bridge))
}

/// The server's current credential as headers ([`gateway::credential_cfg`]).
async fn credential_headers(server: &str, cfg: &Value) -> HeaderMap {
    let cred = gateway::credential_cfg(server, cfg).await;
    let mut out = HeaderMap::new();
    if let Some(own) = cred.get("headers").and_then(Value::as_object) {
        for (k, v) in own {
            if let (Ok(name), Some(Ok(value))) = (
                HeaderName::from_bytes(k.as_bytes()),
                v.as_str().map(HeaderValue::from_str),
            ) {
                out.insert(name, value);
            }
        }
    }
    out
}

/// Route what the server sends: answers to their waiting requests, its own
/// requests to the hook (or the agent), the rest to the agent's stream.
async fn read_loop(
    bridge: Arc<Bridge>,
    id: String,
    mut incoming: mpsc::Receiver<Value>,
    hook: RequestHook,
) {
    while let Some(msg) = incoming.recv().await {
        if bridge.closed.load(Ordering::SeqCst) {
            break;
        }
        let is_answer = msg.get("method").is_none()
            && (msg.get("result").is_some() || msg.get("error").is_some());
        if is_answer {
            let key = msg.get("id").map(Value::to_string).unwrap_or_default();
            if let Some(waiter) = lock(&bridge.pending).remove(&key) {
                let _ = waiter.send(msg);
            }
            continue;
        }
        if msg.get("method").is_some() && msg.get("id").is_some() {
            let bridge = Arc::clone(&bridge);
            let hook = Arc::clone(&hook);
            tokio::spawn(async move {
                let request_id = msg.get("id").cloned().unwrap_or(Value::Null);
                match hook(msg.clone()).await {
                    Some(result) => {
                        let reply = json!({ "jsonrpc": "2.0", "id": request_id, "result": result });
                        if let Err(e) = bridge.send(&reply).await {
                            tracing::warn!(target: "mcp_bridge", error = %e, "couldn't answer the server's request");
                        }
                    }
                    None => {
                        let _ = bridge.events.send(msg);
                    }
                }
            });
            continue;
        }
        let _ = bridge.events.send(msg);
    }
    // The server ended the connection: whoever still waits gets an error.
    bridge.closed.store(true, Ordering::SeqCst);
    lock(&bridge.pending).clear();
    lock(bridges()).remove(&id);
}

impl Bridge {
    /// Send the request `msg` (it has an `id`) and wait for its answer.
    pub async fn request(&self, msg: &Value, timeout: Duration) -> Result<Value> {
        let key = msg
            .get("id")
            .map(Value::to_string)
            .ok_or_else(|| anyhow!("a request needs an id"))?;
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(key.clone(), tx);
        if let Err(e) = self.send(msg).await {
            lock(&self.pending).remove(&key);
            return Err(e);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => bail!("the server closed the connection"),
            Err(_) => {
                lock(&self.pending).remove(&key);
                bail!("the server didn't answer in time")
            }
        }
    }

    /// Send a message that needs no answer (a notification, or an answer to
    /// the server's request).
    pub async fn send(&self, msg: &Value) -> Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            bail!("the connection to the server is closed");
        }
        match &self.upstream {
            Upstream::Sse {
                post_url,
                server,
                cfg,
            } => {
                let headers = credential_headers(server, cfg).await;
                let resp = http()
                    .post(post_url)
                    .headers(headers)
                    .json(msg)
                    .timeout(CONNECT_TIMEOUT)
                    .send()
                    .await
                    .map_err(|e| anyhow!("couldn't reach the server: {}", e.without_url()))?;
                if !resp.status().is_success() {
                    bail!("the server answered HTTP {}", resp.status().as_u16());
                }
                Ok(())
            }
            Upstream::Ws { tx } => tx
                .send(msg.to_string())
                .await
                .map_err(|_| anyhow!("the connection to the server is closed")),
        }
    }

    /// The server's messages for the agent's `GET` stream.
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }
}

fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        fleetify_core::tls::credential_client_builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .expect("a client with prebuilt TLS settings builds")
    })
}

/// Close bridges unused for [`IDLE_LIMIT`] (started once).
fn start_reaper() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        tokio::spawn(async {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                let stale: Vec<String> = lock(bridges())
                    .iter()
                    .filter(|(_, b)| {
                        b.closed.load(Ordering::SeqCst) || lock(&b.last_used).elapsed() > IDLE_LIMIT
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in stale {
                    remove(&id);
                }
            }
        });
    });
}

/// Open an HTTP+SSE connection: the endpoint to POST to (from the stream's
/// `endpoint` event, on the server's own origin) and the server's messages.
async fn sse_connect(url: &str, headers: HeaderMap) -> Result<(String, mpsc::Receiver<Value>)> {
    let resp = http()
        .get(url)
        .headers(headers)
        .header(ACCEPT, "text/event-stream")
        .send()
        .await
        .map_err(|e| anyhow!("couldn't open the server's stream: {}", e.without_url()))?;
    if !resp.status().is_success() {
        bail!(
            "the server's stream answered HTTP {}",
            resp.status().as_u16()
        );
    }
    let (endpoint_tx, endpoint_rx) = oneshot::channel::<String>();
    let (tx, rx) = mpsc::channel::<Value>(256);
    tokio::spawn(async move {
        let mut endpoint_tx = Some(endpoint_tx);
        let mut stream = resp.bytes_stream();
        let mut splitter = SseSplitter::new();
        while let Some(Ok(chunk)) = stream.next().await {
            for block in splitter.push(&chunk) {
                let (event, data) = sse_event(&block);
                match event.as_deref() {
                    Some("endpoint") => {
                        if let Some(t) = endpoint_tx.take() {
                            let _ = t.send(data);
                        }
                    }
                    None | Some("message") => {
                        if let Ok(msg) = serde_json::from_str::<Value>(&data) {
                            if tx.send(msg).await.is_err() {
                                return;
                            }
                        }
                    }
                    Some(_) => {}
                }
            }
        }
    });
    let endpoint = tokio::time::timeout(CONNECT_TIMEOUT, endpoint_rx)
        .await
        .map_err(|_| anyhow!("the server's stream named no endpoint"))?
        .map_err(|_| anyhow!("the server's stream ended before naming an endpoint"))?;
    let base = url::Url::parse(url)?;
    let post = base.join(endpoint.trim())?;
    if post.origin() != base.origin() {
        bail!("the server named an endpoint on another origin");
    }
    Ok((post.to_string(), rx))
}

/// An SSE event's name and its data lines joined.
fn sse_event(block: &[u8]) -> (Option<String>, String) {
    let text = String::from_utf8_lossy(block);
    let mut event = None;
    let mut data = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("event:") {
            event = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }
    (event, data.join("\n"))
}

/// Open a WebSocket (`mcp` subprotocol) with the server's headers: a sender
/// for messages and the server's messages.
async fn ws_connect(
    url: &str,
    headers: &HeaderMap,
) -> Result<(mpsc::Sender<String>, mpsc::Receiver<Value>)> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message;

    let mut req = url
        .into_client_request()
        .map_err(|e| anyhow!("not a WebSocket URL: {e}"))?;
    for (name, value) in headers {
        req.headers_mut().insert(name.clone(), value.clone());
    }
    req.headers_mut()
        .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("mcp"));
    let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, crate::websocket::connect(req))
        .await
        .map_err(|_| anyhow!("the WebSocket didn't open in time"))?
        .map_err(|e| anyhow!("the WebSocket didn't open: {e}"))?;
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::channel::<String>(64);
    let (in_tx, in_rx) = mpsc::channel::<Value>(256);
    tokio::spawn(async move {
        while let Some(text) = out_rx.recv().await {
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    tokio::spawn(async move {
        while let Some(Ok(frame)) = stream.next().await {
            match frame {
                Message::Text(text) => {
                    if let Ok(msg) = serde_json::from_str::<Value>(text.as_str()) {
                        if in_tx.send(msg).await.is_err() {
                            break;
                        }
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    Ok((out_tx, in_rx))
}
