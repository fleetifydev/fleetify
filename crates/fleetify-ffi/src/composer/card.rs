//! What opens from the mark next to the field: what the agent does and did.

use std::sync::Arc;

use fleetify_desktop::system::local_offset;
use fleetify_viewmodel::chat::about::{says, About, Lately, Work};
use fleetify_viewmodel::chat::Message;
use fleetify_viewmodel::sessions::list::folder_name;

use super::{Composer, Now};
use crate::routines::now;

/// The agent's card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PresenceCard {
    /// What it is at.
    pub says: String,
    /// The name of the folder it works in.
    pub folder: Option<String>,
    pub milestone: String,
    pub work: Work,
}

#[uniffi::export]
impl Composer {
    /// How often the user was here lately: what the card shows from when it
    /// opens.
    pub fn lately(&self) -> Lately {
        let sessions = {
            let mut now = self.now();
            // Its times are of when it opens.
            now.counted = None;
            now.sessions.clone()
        };
        let prompted = self.links.chats.prompted();
        let sessions = sessions.0.iter().map(|session| &**session);
        Lately::of(sessions, &prompted, now(), local_offset)
    }

    /// The card as it is now, with what `lately` said when it opened.
    pub fn card(&self, lately: &Lately) -> PresenceCard {
        self.now().card(lately)
    }
}

/// What the agent did, as it was counted last, and from what.
pub(super) struct Counted {
    messages: Arc<Vec<Arc<Message>>>,
    context: u64,
    work: Work,
}

impl Now {
    fn card(&mut self, lately: &Lately) -> PresenceCard {
        let work = self.work();
        let folder = self.session().filter(|_| self.links.map.is_none());
        let folder = folder.map(|session| folder_name(&session.project_path));
        PresenceCard {
            says: says(&self.seen, &self.voice().1).to_owned(),
            folder: folder
                .filter(|folder| !folder.is_empty())
                .map(str::to_owned),
            milestone: work.milestone(lately),
            work,
        }
    }

    /// What the agent did. While an answer is written only that changes, so
    /// nothing is counted anew then.
    fn work(&mut self) -> Work {
        let context = self.context().percent();
        let messages = self.seen.messages.clone();
        if let Some(had) = &self.counted {
            if had.context == context && Arc::ptr_eq(&had.messages, &messages) {
                return had.work.clone();
            }
        }
        let work = self.count(context);
        self.counted = Some(Counted {
            messages,
            context,
            work: work.clone(),
        });
        work
    }

    fn count(&self, context: u64) -> Work {
        let id = self.links.chat.session_id();
        let sessions = &self.sessions.0;
        let made = sessions.iter().find(|session| session.id == id);
        // What the app wrote in a new session of itself is nothing the agent
        // did.
        let messages = match self.is_draft() {
            true => &[][..],
            false => &self.seen.messages[..],
        };
        self.with_names(|names| {
            let about = About {
                context,
                created_at: made.map(|session| &*session.created_at),
                now: now(),
                names,
            };
            Work::of(messages, about)
        })
    }
}
