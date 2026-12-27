//! The conversations of Claude Code's own command line that a session can go
//! on with (`HistoryChip` in `chat/session-toolbar.tsx`).

use fleetify_client::protocol::KeptConversation;

use super::Draft;
use crate::sessions::list::folder_name;
use crate::{clock, js};

/// The account of the machine itself.
const SYSTEM: &str = "System";

/// A conversation to go on with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub summary: String,
    pub account: Account,
    /// When it was last written to, in Unix milliseconds.
    at: Option<i64>,
    /// The folder it is about.
    pub folder: Option<String>,
}

/// Whose conversation it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account(String);

impl Account {
    /// How it is called.
    pub fn name(&self) -> &str {
        match &*self.0 {
            SYSTEM => "Main",
            label => label.strip_prefix('.').unwrap_or(label),
        }
    }

    /// How strong the tone is that stands for it, from 0 to 1.
    pub fn tone(&self) -> f32 {
        const TONES: [f32; 5] = [0.46, 0.36, 0.50, 0.40, 0.32];
        if self.0 == SYSTEM {
            return 0.55;
        }
        let from = self.0.find(|c: char| c.is_ascii_digit());
        let digits = from.map_or("", |from| &self.0[from..]);
        let digits = digits
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or_default();
        let number = digits.parse::<usize>().unwrap_or(2);
        TONES[number.saturating_sub(2) % TONES.len()]
    }
}

impl Conversation {
    /// How long ago it was written to, `now` being the time in Unix
    /// milliseconds. Empty when it doesn't say.
    pub fn age(&self, now: i64) -> String {
        self.at
            .map_or_else(String::new, |at| clock::ago_long(now - at))
    }

    /// The last part of its folder.
    pub fn folder_name(&self) -> Option<&str> {
        let folder = self.folder.as_deref()?;
        Some(folder_name(folder)).filter(|name| !name.is_empty())
    }
}

/// The conversations that say what they are about.
pub fn read(kept: Vec<KeptConversation>) -> Vec<Conversation> {
    let says = |summary: &str| {
        !js::trim(summary).is_empty()
            && !summary.contains("<local-command-stdout>")
            && !summary.to_lowercase().starts_with("no conversations found")
    };
    let kept = kept.into_iter().filter(|row| says(&row.summary));
    kept.map(|row| Conversation {
        at: clock::parse(&row.updated_at),
        id: row.session_id,
        summary: row.summary,
        account: Account(
            row.account_label
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| SYSTEM.to_owned()),
        ),
        folder: row.project_path,
    })
    .collect()
}

/// The accounts there are conversations of, by their label, each with how
/// many.
pub fn accounts(all: &[Conversation]) -> Vec<(&Account, usize)> {
    let mut accounts: Vec<(&Account, usize)> = Vec::new();
    for conversation in all {
        let account = &conversation.account;
        match accounts.iter_mut().find(|(had, _)| *had == account) {
            Some((_, count)) => *count += 1,
            None => accounts.push((account, 1)),
        }
    }
    accounts.sort_by(|(a, _), (b, _)| a.0.cmp(&b.0));
    accounts
}

/// Those of `account`, or of every one, with `typed` in what they are about.
pub fn matching<'a>(
    all: &'a [Conversation],
    account: Option<&Account>,
    typed: &str,
) -> Vec<&'a Conversation> {
    let typed = typed.to_lowercase();
    let is_wanted = |row: &&Conversation| {
        account.is_none_or(|account| row.account == *account)
            && row.summary.to_lowercase().contains(&typed)
    };
    all.iter().filter(is_wanted).collect()
}

/// Why `draft` can't go on with one, if it can't.
pub fn refusal(draft: &Draft) -> Option<&'static str> {
    if draft.folder().is_none() {
        Some("Pick a folder first to see previous Claude conversations")
    } else if draft.session().tool != "claude-code" {
        Some("History resume currently supports Claude only")
    } else {
        None
    }
}

/// The chip that leads to them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    /// What the conversation is about that the session goes on with.
    pub resumed: Option<String>,
    pub title: String,
    pub is_enabled: bool,
}

/// How the chip of `draft` shows, with the conversations `kept`.
pub fn chip(draft: &Draft, kept: &[Conversation], is_loading: bool) -> Chip {
    let refusal = refusal(draft);
    let resumed = draft.session().claude_session_id.as_deref().map(|id| {
        let row = kept.iter().find(|row| row.id == id);
        let short = || id.get(..8).unwrap_or(id).to_owned();
        row.map_or_else(short, |row| row.summary.clone())
    });
    Chip {
        title: match (refusal, &resumed) {
            (Some(refusal), _) => refusal.to_owned(),
            (None, Some(resumed)) => format!("Resuming \"{resumed}\". Click to change."),
            (None, None) => title(kept.len(), is_loading),
        },
        resumed,
        is_enabled: refusal.is_none(),
    }
}

/// What the chip says of the conversations of a draft's folder, of which
/// there are `count`.
pub fn title(count: usize, is_loading: bool) -> String {
    match count {
        0 if is_loading => "Loading previous conversations…".to_owned(),
        0 => "No previous Claude conversations on this folder".to_owned(),
        1 => "1 previous conversation on this folder".to_owned(),
        count => format!("{count} previous conversations on this folder"),
    }
}
