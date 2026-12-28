//! What a session has used, for its row in the sidebar and the card beside that
//! (`session-preview-card.tsx`).

use fleetify_client::protocol::Session;

use crate::chat::Transcript;
use crate::usage::Usage;

/// How many replies have a bar.
const BARS: usize = 28;

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "SessionUsed")
)]
pub struct Used {
    /// Its plan's window ("5-hour 42%"), or what it cost on an API key.
    pub line: Option<String>,
    /// The same where it says how much, and not only what the plan is called.
    pub amount: Option<String>,
    /// How many tokens its last replies took, the latest last, as parts of the
    /// most. None while its chat wasn't open.
    pub bars: Vec<f32>,
    /// "12.4k tokens"
    pub tokens: String,
    /// "3 replies"
    pub replies: String,
}

impl Used {
    /// The use of `session` at `now`, in Unix milliseconds. `chat` is what is
    /// known of its messages.
    pub fn of(session: &Session, chat: Option<&Transcript>, usage: &Usage, now: i64) -> Self {
        let line = usage.use_of(session, now, &|_| String::new());
        let line = line.map(|line| line.text);
        let has_number = |line: &String| line.contains(|c: char| c.is_ascii_digit());
        let messages = chat.into_iter().flat_map(|chat| chat.messages.iter());
        let took: Vec<u64> = messages
            .filter_map(|message| {
                let usage = message.usage.as_ref()?;
                let count = |key: &str| usage[key].as_u64().unwrap_or(0);
                let all = ["input_tokens", "output_tokens", "cache_write_tokens"];
                Some(all.into_iter().map(count).sum::<u64>())
            })
            .filter(|tokens| *tokens > 0)
            .collect();
        let shown = &took[took.len().saturating_sub(BARS)..];
        let most = shown.iter().copied().max().unwrap_or(1) as f32;
        Self {
            amount: line.clone().filter(has_number),
            line,
            bars: shown.iter().map(|tokens| *tokens as f32 / most).collect(),
            tokens: format!("{} tokens", short(took.iter().sum())),
            replies: match took.len() {
                1 => "1 reply".to_owned(),
                count => format!("{count} replies"),
            },
        }
    }
}

fn short(count: u64) -> String {
    match count {
        1_000_000.. => format!("{:.1}M", count as f64 / 1e6),
        10_000.. => format!("{}k", (count as f64 / 1e3).round()),
        1000.. => format!("{:.1}k", count as f64 / 1e3),
        _ => count.to_string(),
    }
}
