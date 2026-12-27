//! What a chat keeps when its messages are fetched again.

use std::collections::HashSet;
use std::sync::Arc;

use super::message::Message;
use crate::clock;

pub(super) type Messages = Vec<Arc<Message>>;

pub(super) fn ids(messages: &[Arc<Message>]) -> HashSet<String> {
    messages.iter().map(|message| message.id.clone()).collect()
}

/// `page`, the newest messages the backend holds, below the older ones a chat
/// has.
///
/// What was above the page's first message stays above it. From that message
/// on the page is taken as it is, so what was taken back is gone. A page that
/// doesn't start at a message the chat has replaces all of it.
pub(super) fn keep_older(shown: &[Arc<Message>], page: Messages) -> Messages {
    let first = page.first().map(|message| &message.id);
    let at = shown.iter().position(|m| Some(&m.id) == first).unwrap_or(0);
    if at == 0 {
        return page;
    }
    shown[..at].iter().cloned().chain(page).collect()
}

/// `fetched` with the messages only the app has put back, each after the last
/// one that isn't later than it. The backend holds none of them, so the reason
/// a message was refused would go with the next page.
pub(super) fn keep_own(shown: &[Arc<Message>], fetched: Messages) -> Messages {
    let have = ids(&fetched);
    let mut merged = fetched;
    for own in shown {
        if !own.is_own() || have.contains(&own.id) {
            continue;
        }
        let time = clock::parse(&own.timestamp);
        let later = |other: &Arc<Message>| matches!((clock::parse(&other.timestamp), time), (Some(a), Some(b)) if a > b);
        let after = merged.iter().rposition(|other| !later(other));
        merged.insert(after.map_or(0, |at| at + 1), own.clone());
    }
    merged
}
