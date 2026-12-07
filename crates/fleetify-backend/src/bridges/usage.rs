//! How an agent's account is billed, and how much of its plan's limits it has used.
//!
//! Most people run Claude Code and Codex on a subscription (Claude Pro/Max, ChatGPT), where the
//! price is flat and what runs out is the plan's usage windows (five hours, a week). A dollar
//! figure priced at API rates means nothing there; the windows do. On an API key the dollars are
//! real. Each bridge reads what its agent reports and turns it into one `BridgeEvent::Usage`:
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

#[cfg(test)]
use serde_json::json;
use serde_json::Value;

// What Claude Code and Codex report about billing and plan windows is read
// by their drivers, in the drivers' crate.
pub use fleetify_agents::usage::{
    claude_billing, claude_window, codex_billing, codex_plan, codex_windows,
};

/// What an account's own CLI says about its sign-in, read before any session runs: whether it is
/// signed in, how it is billed, its plan and organisation when the CLI tells.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct AccountAuth {
    pub logged_in: bool,
    pub billing: Option<String>,
    pub plan: Option<String>,
    pub method: Option<String>,
    pub org: Option<String>,
}

/// `claude auth status --json` → the account's sign-in. `authMethod` is `claude.ai` for a
/// subscription login; anything else (an API key, a cloud provider) is paid per use.
pub fn parse_claude_auth_status(v: &Value) -> AccountAuth {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let logged_in = v.get("loggedIn").and_then(|x| x.as_bool()).unwrap_or(false);
    let method = s("authMethod");
    let billing = if !logged_in {
        None
    } else if method.as_deref() == Some("claude.ai") || s("subscriptionType").is_some() {
        Some("subscription".to_string())
    } else {
        Some("api".to_string())
    };
    AccountAuth {
        logged_in,
        billing,
        plan: s("subscriptionType"),
        method,
        org: s("orgName"),
    }
}

/// `codex login status` (it writes to stderr) → the account's sign-in. A ChatGPT login or its
/// access token is a subscription; an API key or Bedrock is paid per use.
pub fn parse_codex_login_status(text: &str) -> AccountAuth {
    let t = text.to_lowercase();
    let (logged_in, billing, method) = if t.contains("not logged in") {
        (false, None, None)
    } else if t.contains("logged in using chatgpt") || t.contains("access token") {
        (true, Some("subscription"), Some("chatgpt"))
    } else if t.contains("api key") || t.contains("bedrock") {
        (true, Some("api"), Some("api_key"))
    } else if t.contains("logged in") {
        (true, None, None)
    } else {
        (false, None, None)
    };
    AccountAuth {
        logged_in,
        billing: billing.map(str::to_string),
        plan: None,
        method: method.map(str::to_string),
        org: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_auth_status_says_billing_and_plan() {
        let a = parse_claude_auth_status(
            &json!({"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "subscriptionType": "max", "orgName": "Acme"}),
        );
        assert_eq!(a.billing.as_deref(), Some("subscription"));
        assert_eq!(a.plan.as_deref(), Some("max"));
        assert_eq!(a.org.as_deref(), Some("Acme"));
        let a = parse_claude_auth_status(&json!({"loggedIn": true, "authMethod": "api_key"}));
        assert_eq!(a.billing.as_deref(), Some("api"));
        let a = parse_claude_auth_status(&json!({"loggedIn": false}));
        assert!(!a.logged_in && a.billing.is_none());
    }

    #[test]
    fn codex_login_status_says_billing() {
        assert_eq!(
            parse_codex_login_status("Logged in using ChatGPT\n")
                .billing
                .as_deref(),
            Some("subscription")
        );
        assert_eq!(
            parse_codex_login_status("API key configured - sk-…abcd\n")
                .billing
                .as_deref(),
            Some("api")
        );
        assert_eq!(
            parse_codex_login_status("Logged in using Amazon Bedrock API key")
                .billing
                .as_deref(),
            Some("api")
        );
        assert!(!parse_codex_login_status("Not logged in").logged_in);
    }

    #[test]
    fn claude_api_key_source_says_how_it_is_billed() {
        assert_eq!(claude_billing(Some("none")), Some("subscription"));
        assert_eq!(claude_billing(Some("ANTHROPIC_API_KEY")), Some("api"));
        assert_eq!(claude_billing(Some("apiKeyHelper")), Some("api"));
        assert_eq!(claude_billing(None), None);
    }

    #[test]
    fn claude_rate_limit_info_becomes_a_window() {
        let w = claude_window(
            &json!({"status": "allowed_warning", "rateLimitType": "five_hour", "utilization": 0.82, "resetsAt": 1_764_400_000}),
        );
        assert_eq!(w["id"], "five_hour");
        assert_eq!(w["status"], "warning");
        assert_eq!(w["used"], 0.82);
        assert_eq!(w["resets_at"], 1_764_400_000_000i64);
        assert_eq!(w["minutes"], 300);
        // allowed with no utilization: the share is unknown, not zero
        let w = claude_window(&json!({"status": "allowed", "rateLimitType": "seven_day"}));
        assert_eq!(w["status"], "ok");
        assert!(w["used"].is_null());
        assert_eq!(w["minutes"], 10080);
        // rejected is limited
        assert_eq!(
            claude_window(&json!({"status": "rejected"}))["status"],
            "limited"
        );
    }

    #[test]
    fn codex_rate_limits_become_windows() {
        let ws = codex_windows(&json!({
            "primary": {"usedPercent": 42.0, "windowDurationMins": 300, "resetsAt": 1_764_400_000},
            "secondary": {"usedPercent": 91.0, "windowDurationMins": 10080, "resetsAt": null},
            "planType": "plus"
        }));
        assert_eq!(ws.len(), 2);
        assert_eq!(ws[0]["id"], "five_hour");
        assert_eq!(ws[0]["used"], 0.42);
        assert_eq!(ws[0]["status"], "ok");
        assert_eq!(ws[1]["id"], "seven_day");
        assert_eq!(ws[1]["status"], "warning");
        assert!(ws[1]["resets_at"].is_null());
        assert!(codex_windows(&json!({"primary": null})).is_empty());
    }

    #[test]
    fn codex_account_says_how_it_is_billed() {
        assert_eq!(
            codex_billing(
                &json!({"account": {"type": "chatgpt", "planType": "pro", "email": null}})
            ),
            (Some("subscription".into()), Some("pro".into()))
        );
        assert_eq!(
            codex_billing(&json!({"account": {"type": "apiKey"}})),
            (Some("api".into()), None)
        );
        assert_eq!(codex_billing(&json!({"account": null})), (None, None));
    }
}
