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
                "serverInfo": { "name": "fleet-dispatch-mcp", "version": env!("CARGO_PKG_VERSION") }
            }
        }))
    );
}

#[tokio::test]
async fn tools_list_lists_dispatch_to_agent_and_spawn_agent() {
    let listed = reply("tools/list", json!({})).await.expect("a reply");
    assert_eq!(listed["jsonrpc"], "2.0");
    assert_eq!(listed["id"], 7);
    let tools = listed["result"]["tools"]
        .as_array()
        .expect("a list of tools");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "dispatch_to_agent",
            "spawn_agent",
            "list_agents",
            "send_message"
        ]
    );
    assert_eq!(
        tools[0]["inputSchema"]["required"],
        json!(["agent", "task"])
    );
    assert_eq!(tools[1]["inputSchema"]["required"], json!(["project_path"]));
    let mut spawn_fields: Vec<&String> = tools[1]["inputSchema"]["properties"]
        .as_object()
        .expect("spawn_agent's properties")
        .keys()
        .collect();
    spawn_fields.sort();
    assert_eq!(
        spawn_fields,
        [
            "agent_template",
            "mode",
            "model",
            "permission_mode",
            "project_path",
            "server",
            "task",
            "title",
            "tool",
            "use_worktree"
        ]
    );
}

#[tokio::test]
async fn an_unknown_tool_is_a_tool_error() {
    assert_eq!(
        reply("tools/call", json!({ "name": "recall", "arguments": {} })).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "content": [{ "type": "text", "text": "unknown tool: recall" }],
                "isError": true
            }
        }))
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
