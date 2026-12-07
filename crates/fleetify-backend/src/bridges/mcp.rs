//! The MCP servers an ACP bridge hands its agent for a turn: the shape of
//! the list, and what is left of it in a container. Which servers a session
//! gets at all is `services::mcp_dispatch::build_session_map`'s call; the
//! bridges pass its map through here unchanged.

use serde_json::Value;

/// Normalize an ACP `mcpServers` array so every **stdio** entry (one with a
/// `command`) carries an `env` field. ACP agents with a strict
/// `McpServerStdio` schema (OpenCode, Copilot, Kimi) reject an env-less
/// stdio entry with `-32602 Invalid params`, which would take every MCP
/// server, Fleet's built-ins included, down with it, even though the ACP
/// spec marks stdio as the mandatory baseline transport. http/sse entries
/// (no `command`) and a non-array value pass through untouched.
pub(crate) fn ensure_stdio_env(servers: Value) -> Value {
    let Value::Array(arr) = servers else {
        return servers;
    };
    Value::Array(
        arr.into_iter()
            .map(|mut entry| {
                if let Value::Object(ref mut m) = entry {
                    if m.contains_key("command") && !m.contains_key("env") {
                        m.insert("env".to_string(), Value::Array(Vec::new()));
                    }
                }
                entry
            })
            .collect(),
    )
}

/// The turn's `mcpServers`: `servers` on the host, none in a container.
///
/// In a container the fleet sidecars are unavailable: mcp_registry resolves
/// them to an absolute HOST path next to the running exe, which does not
/// exist inside, and mcp_dispatch's FLEETIFY_BACKEND_URL points at
/// 127.0.0.1, the container itself. Advertising servers that cannot start
/// is how the model ends up calling a tool that never answers, so they are
/// dropped and the UI says which are missing instead.
pub(crate) fn host_only(session_id: &str, in_container: bool, servers: Value) -> Value {
    if in_container {
        tracing::info!(
            target: "fleetify::container",
            session_id = %session_id,
            "fleet MCP servers dropped for this container turn (host sidecar paths are unreachable inside)"
        );
        Value::Array(Vec::new())
    } else {
        servers
    }
}

/// The ACP `mcpServers` of an agent that runs on the server of `run`: the
/// servers attached to the session (`servers`), reached through the tunnel
/// when it is open. Nothing of this machine's: the user's registry and the
/// built-in sidecars are commands and loopback URLs here.
pub(crate) fn server_acp_servers(
    servers: &[crate::services::mcp_dispatch::ServerEntry],
    run: &crate::services::remote::run::RunContext,
) -> Value {
    match run.tunnel_base() {
        Some(base) => crate::services::mcp_dispatch::to_acp_servers(
            &crate::services::mcp_dispatch::servers_via(servers, &base),
        ),
        None => Value::Array(Vec::new()),
    }
}

/// Fails the turn of ACP agent `label` when servers are attached
/// (`attached`) but its `initialize` (`mcp_caps`, from `acp_mcp_caps`)
/// takes no http MCP, which is how attached servers are reached: the turn
/// would otherwise run without them and never say so.
pub(crate) fn require_http_mcp(
    label: &str,
    attached: bool,
    mcp_caps: &Value,
) -> anyhow::Result<()> {
    if attached && !crate::services::mcp_dispatch::acp_takes_http(mcp_caps) {
        anyhow::bail!(
            "{label} can't reach servers here: it doesn't take HTTP MCP servers. \
             Detach the server or pick another agent."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn servers() -> Value {
        json!([
            { "name": "fleet_memory", "command": "/x/fleet-memory-mcp", "args": [] },
            { "name": "with_env", "command": "y", "args": [], "env": [{ "name": "K", "value": "v" }] },
            { "type": "http", "name": "remote", "url": "https://h/mcp", "headers": [] },
        ])
    }

    #[test]
    fn stdio_entries_get_an_env_and_the_rest_pass_through() {
        assert_eq!(
            ensure_stdio_env(servers()),
            json!([
                { "name": "fleet_memory", "command": "/x/fleet-memory-mcp", "args": [], "env": [] },
                { "name": "with_env", "command": "y", "args": [], "env": [{ "name": "K", "value": "v" }] },
                { "type": "http", "name": "remote", "url": "https://h/mcp", "headers": [] },
            ])
        );
        assert_eq!(ensure_stdio_env(json!({})), json!({}));
    }

    #[test]
    fn a_container_turn_gets_no_servers_and_a_host_turn_gets_them_all() {
        assert_eq!(host_only("s1", false, servers()), servers());
        assert_eq!(host_only("s1", true, servers()), json!([]));
    }
}
