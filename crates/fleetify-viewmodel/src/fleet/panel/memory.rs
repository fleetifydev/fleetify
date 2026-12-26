//! What Fleet keeps about the user, to read and to put right
//! (`FleetMemoryCard`).
//!
//! What the user changes shows at once, and is read again when it couldn't be
//! saved. Whoever holds a [`Memory`] carries out what it returns: a [`Due`] by
//! [`Due::read`], and a [`Change`] by [`Change::carry_out`].

use fleetify_client::protocol::UserMemory;
use fleetify_client::{Client, ClientError};

pub const NAME: &str = "What Fleet knows about you";
/// Said instead of it while there is none, until it was read, and when that
/// failed.
pub const NOTHING: &str = "Nothing yet. Tell Fleet about yourself in chat (\"remember that…\") or \
                           add a note below.";
pub const LOADING: &str = "Loading…";
pub const UNREAD: &str = "Couldn't read what Fleet knows.";
/// What the fields for a new one say while they are empty.
pub const TITLE_HINT: &str = "Title (e.g. Prefers Rust)";
pub const DETAIL_HINT: &str = "Detail (one sentence)";

/// How many are read at most.
const MOST: u32 = 200;

/// What Fleet keeps, as far as it is known.
#[derive(Debug, Default)]
pub struct Memory {
    kept: Option<Vec<UserMemory>>,
    /// The last read failed.
    is_unread: bool,
    /// A new one is being saved.
    is_saving: bool,
    /// The read that goes on, and how many there were.
    reading: Option<usize>,
    reads: usize,
    /// How often this app has changed them, and how many changes are under way.
    changes: usize,
    under_way: usize,
    /// They are read again once no change is under way.
    is_due: bool,
}

/// They have to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct Due {
    nth: usize,
    changes: usize,
}

impl Due {
    pub async fn read(self, client: &Client) -> Result<Vec<UserMemory>, ClientError> {
        client.user_memory(MOST).await
    }
}

/// Something that the user changes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Change {
    Forget { id: String },
    Correct { id: String, content: String },
    Add { title: String, detail: String },
}

impl Change {
    pub async fn carry_out(&self, client: &Client) -> Result<(), ClientError> {
        match self {
            Self::Forget { id } => client.forget_user_memory(id).await,
            Self::Correct { id, content } => {
                client.correct_user_memory(id, content).await.map(|_| ())
            }
            Self::Add { title, detail } => client.add_user_memory(title, detail).await.map(|_| ()),
        }
    }

    /// The title over why it couldn't be carried out.
    pub fn failed(&self) -> &'static str {
        match self {
            Self::Forget { .. } => "Couldn't forget it",
            Self::Correct { .. } => "Couldn't correct it",
            Self::Add { .. } => "Couldn't save it",
        }
    }
}

impl Memory {
    /// What it keeps, once that was read.
    pub fn kept(&self) -> Option<&[UserMemory]> {
        self.kept.as_deref()
    }

    pub fn is_saving(&self) -> bool {
        self.is_saving
    }

    /// What is said instead of what is kept, when there is none to show.
    pub fn instead(&self) -> Option<&'static str> {
        match &self.kept {
            None if self.is_unread => Some(UNREAD),
            None => Some(LOADING),
            Some(kept) => kept.is_empty().then_some(NOTHING),
        }
    }

    /// The user looks at it.
    pub fn open(&mut self) -> Option<Due> {
        if self.kept.is_some() || self.reading.is_some() {
            return None;
        }
        self.is_unread = false;
        self.read()
    }

    fn read(&mut self) -> Option<Due> {
        // What is read during a change may be from before it.
        self.is_due = self.under_way > 0;
        if self.is_due {
            return None;
        }
        self.reads += 1;
        self.reading = Some(self.reads);
        Some(Due {
            nth: self.reads,
            changes: self.changes,
        })
    }

    /// Takes what was read, `None` when that failed. It may have to be read
    /// again.
    pub fn take(&mut self, due: Due, read: Option<Vec<UserMemory>>) -> Option<Due> {
        // Another read took its place.
        if self.reading != Some(due.nth) {
            return None;
        }
        self.reading = None;
        // The list may be from before the change.
        if self.changes != due.changes {
            return self.read();
        }
        self.is_unread = read.is_none();
        if read.is_some() {
            self.kept = read;
        }
        None
    }

    pub fn forget(&mut self, id: &str) -> Change {
        if let Some(kept) = &mut self.kept {
            kept.retain(|one| one.id != id);
        }
        self.start(Change::Forget { id: id.to_owned() })
    }

    /// Has what is kept say what was `written`. Nothing when that is empty.
    pub fn correct(&mut self, id: &str, written: &str) -> Option<Change> {
        let content = Some(written.trim()).filter(|content| !content.is_empty())?;
        let kept = self.kept.iter_mut().flatten().find(|one| one.id == id);
        if let Some(one) = kept {
            content.clone_into(&mut one.content);
        }
        Some(self.start(Change::Correct {
            id: id.to_owned(),
            content: content.to_owned(),
        }))
    }

    /// Adds one that both of its fields say something of. One at a time.
    pub fn add(&mut self, title: &str, detail: &str) -> Option<Change> {
        let (title, detail) = (title.trim(), detail.trim());
        if title.is_empty() || detail.is_empty() || self.is_saving {
            return None;
        }
        self.is_saving = true;
        Some(self.start(Change::Add {
            title: title.to_owned(),
            detail: detail.to_owned(),
        }))
    }

    fn start(&mut self, change: Change) -> Change {
        self.changes += 1;
        self.under_way += 1;
        change
    }

    /// A change was carried out, or couldn't be. What holds may have to be read.
    pub fn end(&mut self, change: &Change, is_made: bool) -> Option<Due> {
        self.under_way = self.under_way.saturating_sub(1);
        // One that was added gets its ID there. The others show already.
        let is_new = match change {
            Change::Add { .. } => {
                self.is_saving = false;
                is_made
            }
            Change::Forget { .. } | Change::Correct { .. } => !is_made,
        };
        if is_new || self.is_due {
            return self.read();
        }
        None
    }
}
