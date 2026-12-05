//! A JSON object out of a CLI answer.

use serde_json::Value;

/// Extract a `{...}` JSON object from a CLI response that may be
/// wrapped in ```json … ``` fences or have leading/trailing chatter.
/// Returns None when no balanced object can be located.
pub fn extract_json_object(text: &str) -> Option<Value> {
    let mut s = text.to_string();
    if let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let mut inner = &s[start + 3..start + 3 + rel_end];
            for tag in ["json", "JSON"] {
                if let Some(stripped) = inner.strip_prefix(tag) {
                    inner = stripped.trim_start_matches(['\n', '\r', ' ']);
                    break;
                }
            }
            s = inner.trim().to_string();
        }
    }
    if let (Some(o), Some(c)) = (s.find('{'), s.rfind('}')) {
        if c > o {
            return serde_json::from_str::<Value>(&s[o..=c]).ok();
        }
    }
    None
}
