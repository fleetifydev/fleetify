use super::*;

const SECRET: &str = "test-secret";

/// The environment the backend starts this server with
/// (`mcp_dispatch::builtin_mcp_config`), and nothing else.
fn sidecar_env(name: &str) -> Option<String> {
    match name {
        "FLEETIFY_SESSION_ID" => Some("caller-session".into()),
        "FLEETIFY_INTERNAL_SECRET" => Some(SECRET.into()),
        "FLEETIFY_BACKEND_URL" => Some("http://127.0.0.1:9".into()),
        _ => None,
    }
}

/// [`sidecar_env`] without `missing`.
fn sidecar_env_without(missing: &'static str) -> impl Fn(&str) -> Option<String> {
    move |name| (name != missing).then(|| sidecar_env(name)).flatten()
}

fn backend() -> Backend {
    Backend::from_vars(sidecar_env).expect("the backend from the sidecar's environment")
}

fn client() -> reqwest::Client {
    backend_client().unwrap()
}

fn json_body(request: &reqwest::Request) -> Value {
    let body = request
        .body()
        .and_then(|body| body.as_bytes())
        .expect("a JSON body");
    serde_json::from_slice(body).unwrap()
}

/// `request` carries the internal secret, marked sensitive so no debug
/// output shows it, and no bearer.
fn assert_sends_the_secret(request: &reqwest::Request) {
    let secret = request
        .headers()
        .get("x-fleet-internal")
        .expect("an X-Fleet-Internal header");
    assert_eq!(secret, SECRET);
    assert!(secret.is_sensitive(), "the secret isn't marked sensitive");
    assert!(
        request
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .is_none(),
        "an Authorization header"
    );
}

#[test]
fn the_backend_is_read_from_the_environment_the_backend_gives_its_sidecars() {
    let backend = backend();
    assert_eq!(backend.url, "http://127.0.0.1:9");
    assert_eq!(backend.session_id, "caller-session");

    let default = Backend::from_vars(sidecar_env_without("FLEETIFY_BACKEND_URL"))
        .expect("the backend without FLEETIFY_BACKEND_URL");
    assert_eq!(default.url, "http://127.0.0.1:8765");
}

#[test]
fn the_session_id_and_the_secret_are_required() {
    for missing in ["FLEETIFY_SESSION_ID", "FLEETIFY_INTERNAL_SECRET"] {
        let refused = Backend::from_vars(sidecar_env_without(missing)).err();
        assert_eq!(
            refused,
            Some(format!("{missing} env var missing")),
            "without {missing}"
        );
    }
}

#[test]
fn remember_posts_the_note_for_the_caller_to_the_internal_route() {
    let args = json!({
        "title": "Use sqlx",
        "content": "The session store is SQLite.",
        "kind": "decision",
    });
    let request = remember_request(&client(), &backend(), &args).unwrap();
    assert_eq!(request.method(), reqwest::Method::POST);
    assert_eq!(
        request.url().as_str(),
        "http://127.0.0.1:9/api/internal/memory"
    );
    assert_sends_the_secret(&request);
    assert_eq!(
        json_body(&request),
        json!({
            "caller_session_id": "caller-session",
            "title": "Use sqlx",
            "content": "The session store is SQLite.",
            "kind": "decision",
        })
    );
}

#[test]
fn remember_without_a_kind_saves_a_note() {
    let args = json!({ "title": "t", "content": "c" });
    let request = remember_request(&client(), &backend(), &args).unwrap();
    assert_eq!(json_body(&request)["kind"], "note");
}

#[test]
fn remember_needs_a_title_and_content() {
    for args in [
        json!({ "content": "c" }),
        json!({ "title": "t", "content": "" }),
    ] {
        let refused = remember_request(&client(), &backend(), &args).err();
        assert_eq!(
            refused.as_deref(),
            Some("title and content are required"),
            "{args}"
        );
    }
}

#[test]
fn recall_gets_the_callers_newest_notes_from_the_internal_route() {
    let request = recall_request(&client(), &backend(), Some(7)).unwrap();
    assert_eq!(request.method(), reqwest::Method::GET);
    assert_eq!(
        request.url().as_str(),
        "http://127.0.0.1:9/api/internal/memory?caller_session_id=caller-session&limit=7"
    );
    assert_sends_the_secret(&request);
    assert!(request.body().is_none(), "a GET with a body");
}

#[test]
fn recall_without_a_limit_asks_for_every_note_the_backend_returns() {
    let request = recall_request(&client(), &backend(), None).unwrap();
    assert_eq!(
        request.url().query(),
        Some("caller_session_id=caller-session")
    );
}

#[test]
fn recall_returns_ten_notes_unless_asked_for_one_to_fifty() {
    assert_eq!(recall_args(&json!({})), (String::new(), 10));
    assert_eq!(recall_args(&json!({ "limit": 0 })).1, 1);
    assert_eq!(recall_args(&json!({ "limit": 500 })).1, 50);
    assert_eq!(
        recall_args(&json!({ "query": "SQLite", "limit": 3 })),
        ("sqlite".to_string(), 3)
    );
}

#[test]
fn recall_with_a_query_keeps_the_newest_matching_notes_up_to_the_limit() {
    let notes = json!([
        { "title": "Use SQLite", "content": "for the session store", "kind": "decision" },
        { "title": "Lint", "content": "clippy denies warnings", "kind": "gotcha" },
        { "title": "Store", "content": "sqlite runs in WAL mode", "kind": "learning" },
        { "title": "Old store", "content": "sqlite before the move", "kind": "note" },
    ]);
    let kept = matching_notes(notes, "sqlite", 2);
    let titles: Vec<&str> = kept
        .as_array()
        .expect("an array of notes")
        .iter()
        .map(|note| note["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Use SQLite", "Store"]);
}

/// What the server answers a request for `method` with, under id 7.
async fn reply(method: &str, params: Value) -> Option<Value> {
    handle(json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })).await
}

#[tokio::test]
async fn initialize_names_the_server_and_its_tools_capability() {
    assert_eq!(
        reply("initialize", json!({})).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "fleet-memory-mcp", "version": env!("CARGO_PKG_VERSION") }
            }
        }))
    );
}

#[tokio::test]
async fn tools_list_lists_remember_and_recall() {
    let listed = reply("tools/list", json!({})).await.expect("a reply");
    assert_eq!(
        listed,
        json!({ "jsonrpc": "2.0", "id": 7, "result": { "tools": tools_list() } })
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("a list of tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["remember", "recall"]);
}

#[tokio::test]
async fn an_unknown_tool_is_a_tool_error() {
    assert_eq!(
        reply("tools/call", json!({ "name": "forget", "arguments": {} })).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "content": [{ "type": "text", "text": "unknown tool: forget" }],
                "isError": true
            }
        }))
    );
    // No params at all: no name.
    let bare = handle(json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call" })).await;
    assert_eq!(
        bare.expect("a reply")["result"]["content"][0]["text"],
        "unknown tool: "
    );
}

#[tokio::test]
async fn an_unknown_method_is_a_json_rpc_error() {
    assert_eq!(
        reply("resources/list", json!({})).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "error": { "code": -32601, "message": "method not handled: resources/list" }
        }))
    );
}

#[tokio::test]
async fn a_notification_gets_no_reply_and_a_null_id_gets_one() {
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(handle(notification).await, None);
    let null_id = handle(json!({ "jsonrpc": "2.0", "id": null, "method": "ping" })).await;
    assert_eq!(
        null_id,
        Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32601, "message": "method not handled: ping" }
        }))
    );
}
