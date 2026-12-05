//! How an agent's account is billed, and how much of its plan's limits it has used.
//!
//! Most people run Claude Code and Codex on a subscription (Claude Pro/Max, ChatGPT), where the
//! price is flat and what runs out is the plan's usage windows (five hours, a week). A dollar
//! figure priced at API rates means nothing there; the windows do. On an API key the dollars are
//! real. Each driver reads what its agent reports and turns it into one `BridgeEvent::Usage`:
//!
//! - `billing`: `"subscription"` or `"api"`, when the agent says which;
//! - `plan`: the subscription's name, when known (Codex reports it);
//! - `windows`: `[{id, used, resets_at, status, minutes}]`, `used` a 0–1 share (absent when the
//!   agent did not say), `resets_at` epoch milliseconds, `status` `ok` / `warning` / `limited`.
//!
//! Sources, read from the agents themselves:
//! - Claude Code: `apiKeySource` on the `system/init` message (`"none"` means a subscription
//!   login), and `rate_limit_event` messages carrying `rate_limit_info {status, rateLimitType,
//!   utilization?, resetsAt?, isUsingOverage?}`.
//! - Codex app-server: `account/read` (`account.type` is `apiKey` or `chatgpt`, with `planType`),
//!   and `account/rateLimits/read` / the `account/rateLimits/updated` notification, whose
//!   `rateLimits.primary` / `.secondary` windows are `{usedPercent, windowDurationMins, resetsAt}`.

use serde_json::{json, Value};

/// Epoch seconds or milliseconds → milliseconds (agents report either).
fn to_ms(v: f64) -> i64 {
    if v < 1e12 {
        (v * 1000.0) as i64
    } else {
        v as i64
    }
}

/// Claude Code's `apiKeySource` → how the account is billed. `"none"` is a claude.ai login (a
/// subscription); any key source is an API key. Absent: unknown.
pub fn claude_billing(api_key_source: Option<&str>) -> Option<&'static str> {
    match api_key_source {
        None => None,
        Some("none") => Some("subscription"),
        Some(_) => Some("api"),
    }
}

/// One Claude Code `rate_limit_info` → a window. `utilization` is a 0–1 share when given (some
/// versions only send it near the limit); a share above 1 is taken as a percentage.
pub fn claude_window(info: &Value) -> Value {
    let id = info
        .get("rateLimitType")
        .and_then(|x| x.as_str())
        .unwrap_or("current");
    let status = match info.get("status").and_then(|x| x.as_str()) {
        Some("rejected") => "limited",
        Some("allowed_warning") => "warning",
        Some(_) => "ok",
        None => "ok",
    };
    let used = info
        .get("utilization")
        .and_then(|x| x.as_f64())
        .map(|u| if u > 1.0 { u / 100.0 } else { u })
        .map(|u| u.clamp(0.0, 1.0));
    let resets_at = info.get("resetsAt").and_then(|x| x.as_f64()).map(to_ms);
    let minutes = match id {
        "five_hour" => Some(300),
        "seven_day" | "seven_day_opus" | "seven_day_sonnet" => Some(10080),
        _ => None,
    };
    json!({
        "id": id,
        "used": used,
        "resets_at": resets_at,
        "status": status,
        "minutes": minutes,
        "overage": info.get("isUsingOverage").and_then(|x| x.as_bool()).unwrap_or(false),
    })
}

/// A Codex window's id, from its length: five hours, a week, else its minutes.
fn codex_window_id(minutes: Option<i64>, fallback: &str) -> String {
    match minutes {
        Some(300) => "five_hour".into(),
        Some(10080) => "seven_day".into(),
        Some(m) => format!("{m}m"),
        None => fallback.into(),
    }
}

/// Codex's `rateLimits` snapshot → windows (primary, then secondary; a missing one is left out).
pub fn codex_windows(rate_limits: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for key in ["primary", "secondary"] {
        let Some(w) = rate_limits.get(key).filter(|w| w.is_object()) else {
            continue;
        };
        let pct = w.get("usedPercent").and_then(|x| x.as_f64());
        let minutes = w.get("windowDurationMins").and_then(|x| x.as_i64());
        let used = pct.map(|p| (p / 100.0).clamp(0.0, 1.0));
        let status = match pct {
            Some(p) if p >= 100.0 => "limited",
            Some(p) if p >= 80.0 => "warning",
            _ => "ok",
        };
        out.push(json!({
            "id": codex_window_id(minutes, key),
            "used": used,
            "resets_at": w.get("resetsAt").and_then(|x| x.as_f64()).map(to_ms),
            "status": status,
            "minutes": minutes,
            "overage": false,
        }));
    }
    out
}

/// Codex's `rateLimits.planType`, when it says.
pub fn codex_plan(rate_limits: &Value) -> Option<String> {
    rate_limits
        .get("planType")
        .and_then(|x| x.as_str())
        .map(str::to_string)
}

/// Codex's `account/read` response → (billing, plan). A ChatGPT login is a subscription; an API
/// key, Bedrock or GCP is paid per use.
pub fn codex_billing(resp: &Value) -> (Option<String>, Option<String>) {
    let acc = resp.get("account").unwrap_or(&Value::Null);
    match acc.get("type").and_then(|x| x.as_str()) {
        Some("chatgpt") => (
            Some("subscription".into()),
            acc.get("planType")
                .and_then(|x| x.as_str())
                .map(str::to_string),
        ),
        Some(_) => (Some("api".into()), None),
        None => (None, None),
    }
}
