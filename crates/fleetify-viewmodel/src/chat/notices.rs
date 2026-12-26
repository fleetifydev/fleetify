//! What the cards say that the chat answers a command with
//! (`staff-message-cards.tsx`).

use serde_json::Value;

/// The card of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Info {
        tone: Tone,
        title: String,
        message: String,
    },
    /// The agent works in another mode from now on.
    Mode { mode: String, note: Option<String> },
    /// How full the chat's context is.
    Context {
        /// How much is used, and of how much: "12k / 200k".
        used: String,
        /// Whole, from 0 to 100.
        percent: f64,
        /// What is left, where it is known.
        free: Option<String>,
    },
    /// What the session and the account used.
    Usage(Vec<UsageSection>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "NoticeTone"))]
pub enum Tone {
    Info,
    Warning,
    Error,
}

/// A part of the card on what was used: names with their values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSection {
    pub title: &'static str,
    pub rows: Vec<(&'static str, String)>,
}

impl Notice {
    /// The card of `kind` over `data`. `None` for one that the native apps
    /// don't draw yet.
    pub fn read(kind: &str, data: &Value) -> Option<Self> {
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        Some(match kind {
            "info" => Self::Info {
                tone: match data["tone"].as_str() {
                    Some("error") => Tone::Error,
                    Some("warn") => Tone::Warning,
                    _ => Tone::Info,
                },
                title: text("title"),
                message: text("message"),
            },
            "mode_notice" => Self::Mode {
                mode: text("mode"),
                note: Some(text("note").trim_start().to_owned()).filter(|note| !note.is_empty()),
            },
            "context" => context(data),
            "usage" => Self::Usage(usage(data)),
            _ => return None,
        })
    }
}

fn context(data: &Value) -> Notice {
    let count = |key: &str| data[key].as_f64().unwrap_or_default();
    let (used, most) = (count("used_tokens"), count("max_tokens"));
    let is_known = most > 0.0;
    Notice::Context {
        used: if is_known {
            format!("{} / {}", thousands(used), thousands(most))
        } else {
            thousands(used)
        },
        percent: count("percent").round().clamp(0.0, 100.0),
        free: is_known.then(|| thousands((most - used).max(0.0))),
    }
}

/// A count of tokens as the card writes it.
fn thousands(count: f64) -> String {
    if count >= 10_000.0 {
        format!("{:.0}k", count / 1000.0)
    } else if count >= 1000.0 {
        format!("{:.1}k", count / 1000.0)
    } else {
        count.to_string()
    }
}

fn usage(data: &Value) -> Vec<UsageSection> {
    let cost = |key: &str| {
        data[key]
            .as_f64()
            .map_or_else(|| "—".to_owned(), |cost| format!("${cost:.4}"))
    };
    let mut session = vec![
        ("Cost", cost("session_cost_usd")),
        ("Input tokens", grouped(&data["session_input_tokens"])),
        ("Output tokens", grouped(&data["session_output_tokens"])),
    ];
    if let Some(model) = data["model"].as_str().filter(|model| !model.is_empty()) {
        session.push(("Model", model.to_owned()));
    }
    let account = vec![
        ("Cost", cost("account_cost_usd")),
        ("Messages", grouped(&data["account_messages"])),
        ("Sessions", grouped(&data["account_sessions"])),
    ];
    [("THIS SESSION", session), ("ACCOUNT TOTAL", account)]
        .map(|(title, rows)| UsageSection { title, rows })
        .into()
}

/// A number with its thousands apart, or a dash for one that isn't known.
fn grouped(value: &Value) -> String {
    let Some(count) = value.as_i64() else {
        return "—".to_owned();
    };
    let digits = count.unsigned_abs().to_string();
    let mut all = String::new();
    for (nth, digit) in digits.chars().enumerate() {
        if nth > 0 && (digits.len() - nth).is_multiple_of(3) {
            all.push(',');
        }
        all.push(digit);
    }
    all
}
