//! A side chat (`lib/side-chat.ts`, `workspace/panes/side-chat-view.tsx`):
//! questions about a session beside its chat, each answered once by the
//! session's own agent from what the session has done so far.

use fleetify_client::protocol::{SideAnswered, SideEvent};

/// What people ask most, one press each.
pub const SUGGESTIONS: [&str; 4] = [
    "What is the agent doing right now?",
    "Summarize what has been done so far",
    "Which files has it changed, and why?",
    "What is left to do?",
];

/// A question and its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SideTurn {
    pub id: u32,
    pub question: String,
    /// So far.
    pub answer: String,
    pub state: SideState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SideState {
    Asking,
    Done,
    Stopped,
    Failed { why: String },
}

/// The side chat of a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideChat {
    turns: Vec<SideTurn>,
    /// How many there have been.
    made: u32,
}

/// What is asked.
pub struct Asked {
    pub id: u32,
    pub question: String,
    /// What was asked before and answered, oldest first.
    pub earlier: Vec<SideAnswered>,
}

impl SideChat {
    pub fn turns(&self) -> &[SideTurn] {
        &self.turns
    }

    pub fn is_asking(&self) -> bool {
        self.turns
            .iter()
            .any(|turn| turn.state == SideState::Asking)
    }

    /// Asks `question`, unless there is nothing in it or another one still waits
    /// for its answer.
    pub fn ask(&mut self, question: &str) -> Option<Asked> {
        let question = question.trim();
        if question.is_empty() || self.is_asking() {
            return None;
        }
        let answered = |turn: &&SideTurn| turn.state == SideState::Done && !turn.answer.is_empty();
        let earlier = self.turns.iter().filter(answered);
        let earlier = earlier.map(|turn| SideAnswered {
            question: turn.question.clone(),
            answer: turn.answer.clone(),
        });
        let earlier = earlier.collect();
        self.made += 1;
        self.turns.push(SideTurn {
            id: self.made,
            question: question.to_owned(),
            answer: String::new(),
            state: SideState::Asking,
        });
        Some(Asked {
            id: self.made,
            question: question.to_owned(),
            earlier,
        })
    }

    /// The turn `id`, while it waits for its answer or gets it.
    fn asking(&mut self, id: u32) -> Option<&mut SideTurn> {
        let asking = |turn: &&mut SideTurn| turn.id == id && turn.state == SideState::Asking;
        self.turns.iter_mut().find(asking)
    }

    /// Whether that changed anything.
    pub fn hear(&mut self, id: u32, event: SideEvent) -> bool {
        let Some(turn) = self.asking(id) else {
            return false;
        };
        match event {
            SideEvent::Text(more) => turn.answer.push_str(&more),
            SideEvent::Done => turn.state = SideState::Done,
            SideEvent::Failed(why) => turn.state = SideState::Failed { why },
        }
        true
    }

    /// The stream of the turn `id` ended. Without a word before that the answer
    /// was cut off.
    pub fn end(&mut self, id: u32) -> bool {
        let Some(turn) = self.asking(id) else {
            return false;
        };
        turn.state = if turn.answer.is_empty() {
            SideState::Failed {
                why: "The answer was cut off.".to_owned(),
            }
        } else {
            SideState::Done
        };
        true
    }

    /// Gives up the answer that is waited for.
    pub fn stop(&mut self) -> bool {
        let mut turns = self.turns.iter_mut();
        let Some(turn) = turns.find(|turn| turn.state == SideState::Asking) else {
            return false;
        };
        turn.state = SideState::Stopped;
        true
    }

    /// Forgets all of it.
    pub fn clear(&mut self) {
        self.turns.clear();
    }
}

/// What the empty field says for a session with `title`.
pub fn hint(title: &str) -> String {
    if title.is_empty() {
        "Ask about this session".to_owned()
    } else {
        format!("Ask about “{title}”")
    }
}

/// What an empty side chat says it is for. `is_working`: the agent is at it.
pub fn intro(is_working: bool) -> &'static str {
    if is_working {
        "The agent keeps working while you ask. The session’s agent answers from what it has \
         done so far. Nothing here goes into the chat."
    } else {
        "The session’s agent answers from what it has done so far. Nothing here goes into the \
         chat."
    }
}
