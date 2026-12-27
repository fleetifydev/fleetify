//! What the user tells the people behind Fleetify (`feedback-modal.tsx`).

use serde_json::Value;

/// How many pictures go with it, and how large each is at most.
pub const MOST_PICTURES: usize = 6;
pub const LARGEST_PICTURE: u64 = 5 * 1024 * 1024;

/// What it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    Love,
    Bug,
    Feature,
    Other,
}

impl About {
    pub const ALL: [Self; 4] = [Self::Love, Self::Bug, Self::Feature, Self::Other];

    pub fn name(self) -> &'static str {
        match self {
            Self::Love => "Love it",
            Self::Bug => "Bug",
            Self::Feature => "Feature",
            Self::Other => "Other",
        }
    }

    /// What is asked while nothing is written.
    pub fn asks(self) -> &'static str {
        match self {
            Self::Love => "What's working well for you?",
            Self::Bug => "What happened? What did you expect?",
            Self::Feature => "What would you like to see?",
            Self::Other => "What's on your mind?",
        }
    }

    /// What is sent for this `text`.
    pub fn comment(self, text: &str) -> String {
        let id = match self {
            Self::Love => "love",
            Self::Bug => "bug",
            Self::Feature => "feature",
            Self::Other => "other",
        };
        format!("[{id}] {}", text.trim())
    }
}

/// What went wrong according to the `answer`, if anything did.
pub fn trouble(answer: &Value) -> Option<String> {
    if answer["ok"] == true {
        return None;
    }
    let is_signed_out = matches!(answer["code"].as_str(), Some("NO_BEARER" | "UNAUTHORIZED"));
    let why = answer["error"].as_str().filter(|why| !why.is_empty());
    Some(match why {
        _ if is_signed_out => "You're signed out. Sign back in to send feedback.".to_owned(),
        Some(why) => why.to_owned(),
        None => "Send failed.".to_owned(),
    })
}
