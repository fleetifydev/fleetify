//! What Swift sees of a session that isn't started yet.

use fleetify_viewmodel::container::Chip;
use fleetify_viewmodel::draft::{MoveQuestion, Source};

/// A session that isn't started yet, at one moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftState {
    pub title: String,
    pub folder: Option<DraftFolder>,
    /// The kind of place it works in, or is likely to.
    pub source: Source,
    /// The one the user looks at in the menu.
    pub tab: Source,
    /// What it works in, once that is picked.
    pub place: Option<String>,
    /// The container that it is to run in.
    pub container: Option<Chip>,
    /// The server that its agent runs on. Nothing of git shows then.
    pub server_id: Option<String>,
    /// The folder the user worked in last.
    pub last_folder: Option<DraftFolder>,
    pub branch: DraftChip,
    /// Whether it gets a worktree of its own.
    pub has_worktree: bool,
    pub worktree: DraftChip,
    pub history: DraftChip,
    /// What the conversation is about that it goes on with.
    pub resumed: Option<String>,
    /// How many conversations there are to go on with.
    pub conversations: usize,
    /// The address of a repository is being checked.
    pub is_checking: bool,
    pub start: DraftStart,
    /// What was picked for a session that is there already.
    pub picked: Option<DraftPicked>,
}

/// What the user picked for a session that is there already.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DraftPicked {
    /// Another place to work, which the user is asked about first.
    Place { question: MoveQuestion },
    /// The tools of a server, from this folder there.
    Tools { server_id: String, folder: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftFolder {
    pub path: String,
    pub name: String,
    /// It is on this Mac.
    pub is_here: bool,
}

/// A chip of the row over the composer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftChip {
    pub name: String,
    /// What it says of itself.
    pub title: String,
    pub is_enabled: bool,
}

/// How far its start is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DraftStart {
    /// Nothing was sent yet.
    No,
    Underway,
    /// It is this session now, which the list has.
    Started {
        session_id: String,
    },
    /// It couldn't be, and this is why. Its message waits for
    /// `Composer::take_back`, or for `Core::reopen`.
    Failed {
        why: String,
    },
}

/// What became of an address the user typed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AddressCheck {
    /// The session works in a clone of it.
    Used,
    Refused {
        why: String,
    },
    /// Something else was picked meanwhile, or there was none.
    Dropped,
}

/// Something to tell the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftNotice {
    pub title: String,
    pub why: String,
}

/// The user's repositories on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RepositoryList {
    Loading,
    Listed {
        repositories: Vec<Repository>,
    },
    /// The user isn't signed in there.
    NotConnected,
    Failed {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Repository {
    /// With its owner's.
    pub name: String,
    pub about: Option<String>,
    pub url: String,
    pub is_private: bool,
}

/// The branches to pick from.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct BranchList {
    pub is_loading: bool,
    /// Why they couldn't be read.
    pub failed: Option<String>,
    /// They are those of a repository that isn't cloned yet, all of them in
    /// `local`.
    pub is_clone: bool,
    pub local: Vec<BranchRow>,
    pub remote: Vec<BranchRow>,
    /// They were read, and none has what was typed in its name.
    pub is_nothing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchRow {
    pub name: String,
    pub is_on: bool,
    /// It is the repository's usual one.
    pub is_usual: bool,
}

/// The conversations to go on with.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct ConversationList {
    pub is_loading: bool,
    /// Only those about the draft's folder.
    pub here_only: bool,
    /// How many there are of all accounts.
    pub count: usize,
    pub accounts: Vec<ConversationAccount>,
    pub rows: Vec<ConversationRow>,
    /// What is said in place of rows.
    pub says: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConversationAccount {
    pub name: String,
    /// How strong the tone is that stands for it, in percent.
    pub tone: u8,
    pub count: usize,
    pub is_on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConversationRow {
    pub id: String,
    pub summary: String,
    /// How long ago it was written to.
    pub age: String,
    /// Whose it is, and how strong the tone is that stands for them, in percent.
    pub account: String,
    pub tone: u8,
    /// The folder it is about.
    pub folder: Option<DraftFolder>,
    /// The session goes on with it.
    pub is_on: bool,
}
