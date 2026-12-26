//! How the user wants to read the chats (`chat-style-picker.tsx`).

use fleetify_viewmodel::chat::turns::{self as vm, Style, View};

use crate::Core;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChatStyle {
    /// A serif text in a narrow column.
    Reading,
    /// Every step shows where it was made.
    Clean,
    /// Each turn's work is in a card.
    Focused,
}

/// What shows of an agent's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChatView {
    Normal,
    /// Its thoughts are open.
    Thinking,
    /// So are its steps.
    Verbose,
    /// Neither is there.
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ChatReads {
    pub style: ChatStyle,
    pub view: ChatView,
}

impl From<vm::Reads> for ChatReads {
    fn from(reads: vm::Reads) -> Self {
        Self {
            style: match reads.style {
                Style::Reading => ChatStyle::Reading,
                Style::Clean => ChatStyle::Clean,
                Style::Focused => ChatStyle::Focused,
            },
            view: match reads.view {
                View::Normal => ChatView::Normal,
                View::Thinking => ChatView::Thinking,
                View::Verbose => ChatView::Verbose,
                View::Summary => ChatView::Summary,
            },
        }
    }
}

impl From<ChatReads> for vm::Reads {
    fn from(reads: ChatReads) -> Self {
        Self {
            style: match reads.style {
                ChatStyle::Reading => Style::Reading,
                ChatStyle::Clean => Style::Clean,
                ChatStyle::Focused => Style::Focused,
            },
            view: match reads.view {
                ChatView::Normal => View::Normal,
                ChatView::Thinking => View::Thinking,
                ChatView::Verbose => View::Verbose,
                ChatView::Summary => View::Summary,
            },
        }
    }
}

#[uniffi::export]
impl Core {
    pub fn chat_reads(&self) -> ChatReads {
        (*self.reads.borrow()).into()
    }

    /// Every chat that is followed comes anew for it.
    pub fn set_chat_reads(&self, reads: ChatReads) {
        let reads = reads.into();
        self.remembered.update(|state| state.set_reads(reads));
        self.reads.send_replace(reads);
    }
}
