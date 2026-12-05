//! A session's per-tool allow/deny overrides.

use serde_json::Value;

/// Parse a session's `tool_overrides` JSON string into a normalized
/// tool-name → decision map (keys + values lowercased). Returns an empty
/// map on absent/invalid input — a bad override must never break dispatch.
pub fn parse_tool_overrides(raw: Option<&str>) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Some(s) = raw else { return map };
    if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(s) {
        for (k, v) in obj {
            if let Some(decision) = v.as_str() {
                map.insert(k.to_lowercase(), decision.to_lowercase());
            }
        }
    }
    map
}

/// The ACP tool kind an override key stands for: the key itself when it is
/// a kind, else the kind of the agent tool it names (the matrix vocabulary in
/// `capabilities::tool_matrix`). MCP keys name no kind.
pub(super) fn override_kind(key: &str) -> Option<&'static str> {
    Some(match key {
        "read" => "read",
        "edit" | "write" => "edit",
        "delete" => "delete",
        "move" => "move",
        "search" | "glob" | "grep" => "search",
        "execute" | "bash" | "shell" => "execute",
        "fetch" | "webfetch" | "websearch" => "fetch",
        _ => return None,
    })
}

/// Decision for an ACP permission request (`tool_call` is its `toolCall`)
/// under an overrides map: `Some(true)` forces allow, `Some(false)` forces
/// deny, `None` leaves it to the mode.
///
/// An allow applies through the request's `kind` only. The title and name
/// are the agent's own words, so matching them would let the agent pick which
/// allow applies. A deny applies through the kind or a title or name equal to
/// the denied tool, since refusing is always safe, and wins over an allow.
pub fn acp_override_decision(
    overrides: &std::collections::HashMap<String, String>,
    tool_call: Option<&Value>,
) -> Option<bool> {
    let field = |k: &str| {
        tool_call
            .and_then(|c| c.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    };
    let kind = field("kind");
    let names = [field("title"), field("name")];
    let by_kind = |key: &str| !kind.is_empty() && override_kind(key) == Some(kind.as_str());
    let by_name = |key: &str| names.iter().any(|n| !n.is_empty() && n == key);
    let decided = |want: &str, matches: &dyn Fn(&str) -> bool| {
        overrides
            .iter()
            .any(|(key, decision)| decision == want && matches(key))
    };
    if decided("deny", &|key| by_kind(key) || by_name(key)) {
        return Some(false);
    }
    if decided("allow", &by_kind) {
        return Some(true);
    }
    None
}
