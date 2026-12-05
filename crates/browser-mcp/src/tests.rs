use super::*;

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
                "serverInfo": { "name": "fleet-browser-mcp", "version": env!("CARGO_PKG_VERSION") }
            }
        }))
    );
}

#[tokio::test]
async fn tools_list_lists_the_browser_actions() {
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
    assert_eq!(
        names,
        [
            "navigate",
            "read_page",
            "click",
            "fill",
            "inspect",
            "back",
            "forward",
            "reload",
            "screenshot",
            "eval"
        ]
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
async fn a_notification_gets_no_reply() {
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(handle(notification).await, None);
}
