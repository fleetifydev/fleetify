//! The named actions the agent's browser tool sends.

use super::*;

/// Dispatch one named action (agent tool path → `/api/internal/browser/action`).
pub async fn action(name: &str, args: &Value) -> Result<Value> {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match name {
        "navigate" => navigate(s("url")).await,
        "read_page" => {
            read(if s("format").is_empty() {
                "text"
            } else {
                s("format")
            })
            .await
        }
        "click" => click_selector(s("selector")).await,
        "fill" => fill_selector(s("selector"), s("value")).await,
        "inspect" => inspect_selector(s("selector")).await,
        "back" => back().await,
        "forward" => forward().await,
        "reload" => reload().await,
        "eval" => eval(s("script")).await,
        "screenshot" => Ok(json!({ "format": "png", "image_base64": screenshot_b64().await? })),
        other => Err(anyhow!("unknown action: {other}")),
    }
}
