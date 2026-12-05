use super::*;

fn tools() -> Value {
    json!([{ "name": "echo" }])
}

const SERVER: Server = Server {
    name: "fleet-test-mcp",
    version: "1.2.3",
    tools,
};

async fn echo(name: String, args: Value) -> Result<Value, String> {
    match name.as_str() {
        "echo" => Ok(args),
        other => Err(format!("unknown tool: {other}")),
    }
}

/// The lines `serve_on` writes for `input`.
async fn served(input: &str) -> Vec<Value> {
    let mut output = Vec::new();
    serve_on(&SERVER, input.as_bytes(), &mut output, echo)
        .await
        .unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn each_request_gets_one_line_and_blank_or_broken_lines_none() {
    let replies = served(concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n",
        "\n",
        "   \n",
        "not json\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"echo\",\"arguments\":{\"a\":1}}}",
    ))
    .await;
    assert_eq!(
        replies,
        [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "fleet-test-mcp", "version": "1.2.3" }
                }
            }),
            json!({ "jsonrpc": "2.0", "id": 2, "result": { "tools": [{ "name": "echo" }] } }),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "result": {
                    "content": [{ "type": "text", "text": "{\"a\":1}" }],
                    "isError": false
                }
            }),
        ]
    );
}

#[tokio::test]
async fn a_tool_error_and_an_unknown_method() {
    let call = json!({ "jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": { "name": "nope" } });
    assert_eq!(
        handle(&SERVER, call, echo).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": "x",
            "result": {
                "content": [{ "type": "text", "text": "unknown tool: nope" }],
                "isError": true
            }
        }))
    );
    let other = json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" });
    assert_eq!(
        handle(&SERVER, other, echo).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "error": { "code": -32601, "message": "method not handled: ping" }
        }))
    );
}

#[test]
fn the_backend_url_defaults_to_the_backends_default_port() {
    assert_eq!(backend_url(|_| None), "http://127.0.0.1:8765");
    assert_eq!(
        backend_url(|name| (name == "FLEETIFY_BACKEND_URL").then(|| "http://127.0.0.1:9".into())),
        "http://127.0.0.1:9"
    );
}
