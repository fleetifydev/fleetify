//! What an agent goes through as it works (`liveOf` in `usage-store.ts`).

use serde_json::Value;

use super::state::Chat;
use crate::fleet::face::short;

/// How long it shows that the chat was made shorter, and that the agent went
/// on with another model. Milliseconds.
const COMPACTED: i64 = 5_000;
const FALLBACK: i64 = 8_000;

/// What an agent goes through at the moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub kind: LiveKind,
    pub text: String,
    pub tone: LiveTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveKind {
    /// It asks its model again: for which time, and of how many, where the
    /// agent says so.
    Retry(Option<(u64, u64)>),
    Compacting,
    Compacted,
    /// It goes on with another model.
    Fallback,
    Thinking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveTone {
    Info,
    Warning,
    Error,
}

impl Live {
    /// What the agent says of itself, and for how long that shows. `None` for
    /// what isn't worth a word: whatever it was is over.
    fn of(kind: &str, detail: &Value) -> Option<(Self, Option<i64>)> {
        let count = |key: &str| detail[key].as_u64().filter(|count| *count > 0);
        let (kind, text, tone, lasts) = match kind {
            "retry" => {
                let attempt = count("attempt").zip(count("max"));
                let which = attempt.map(|(attempt, most)| format!(" {attempt}/{most}"));
                let wait = detail["delay_ms"].as_f64().filter(|wait| *wait > 0.0);
                let wait = wait.map(|ms| format!(" in {}s", (ms / 1000.0).round().max(1.0)));
                let text = format!(
                    "{} · retrying{}{}",
                    reason(detail),
                    which.unwrap_or_default(),
                    wait.unwrap_or_default(),
                );
                let tone = match detail["error"].as_str() {
                    Some("authentication_failed" | "billing_error") => LiveTone::Error,
                    _ => LiveTone::Warning,
                };
                (LiveKind::Retry(attempt), text, tone, None)
            }
            "compacting" => {
                let text = "Compacting the conversation…".to_owned();
                (LiveKind::Compacting, text, LiveTone::Info, None)
            }
            "compacted" => {
                let (text, tone) = match detail["ok"].as_bool() {
                    Some(false) => ("Compacting failed", LiveTone::Error),
                    _ => ("Conversation compacted", LiveTone::Info),
                };
                (LiveKind::Compacted, text.to_owned(), tone, Some(COMPACTED))
            }
            "fallback" => {
                let to = detail["to"].as_str().unwrap_or("another model");
                let text = format!("Switched to {to}");
                (LiveKind::Fallback, text, LiveTone::Warning, Some(FALLBACK))
            }
            "thinking" => {
                let long = count("tokens").map(|count| format!(" · ~{} tokens", short(count)));
                let text = format!("Thinking{}", long.unwrap_or_default());
                (LiveKind::Thinking, text, LiveTone::Info, None)
            }
            _ => return None,
        };
        Some((Self { kind, text, tone }, lasts))
    }
}

/// Why the model didn't answer.
fn reason(detail: &Value) -> String {
    let reason = match detail["error"].as_str() {
        Some("overloaded") => "API overloaded",
        Some("rate_limit") => "Rate limited",
        Some("server_error") => "Server error",
        Some("authentication_failed") => "Sign-in failed",
        Some("oauth_org_not_allowed") => "Organisation not allowed",
        Some("billing_error") => "Billing problem",
        Some("invalid_request") => "Request rejected",
        Some("model_not_found") => "Model not found",
        Some("max_output_tokens") => "Reply too long",
        Some("unknown") => "Connection problem",
        Some(_) => "API error",
        None => match detail["status"].as_u64() {
            Some(status) => return format!("API error {status}"),
            None => "Connection problem",
        },
    };
    reason.to_owned()
}

impl Chat {
    pub fn on_live(&mut self, now: i64, kind: &str, detail: &Value) {
        let live = Live::of(kind, detail);
        self.live_until = live
            .as_ref()
            .and_then(|(_, lasts)| lasts.map(|lasts| now + lasts));
        self.shown.live = live.map(|(live, _)| live);
    }

    /// The model answers, so the agent doesn't try again any more. Unless it
    /// only `thinks`, it has thought enough.
    pub fn answers(&mut self, thinks: bool) {
        self.shown.live.take_if(|live| match live.kind {
            LiveKind::Retry(_) => true,
            LiveKind::Thinking => !thinks,
            _ => false,
        });
    }

    /// Lets go of what has shown for long enough.
    pub fn outlive(&mut self, now: i64) {
        if self.live_until.take_if(|until| *until <= now).is_some() {
            self.shown.live = None;
        }
    }
}
