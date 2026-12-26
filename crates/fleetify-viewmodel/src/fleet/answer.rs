//! Answering what a session asks from the map: what its open card shows of
//! that, the answer that a key picked, and where it goes on from there.

use std::sync::Arc;

use fleetify_client::protocol::Question;

use super::layout::NodeState;
use super::map::Node;
use super::stage::Stage;
use super::work::{Asks, Work};
use crate::chat::asking::{one_choice, Form};
use crate::chat::{QuestionRequest, Transcript};

/// What a chat tells an open card.
#[derive(Debug, Clone, Default)]
pub struct Told {
    pub work: Arc<Work>,
    /// The answers to its questions so far.
    pub form: Option<Form>,
}

impl Told {
    pub fn read(&mut self, chat: &Transcript) {
        self.work = Arc::new(Work::of(chat));
        match &self.work.asks {
            Asks::Questions(request) => {
                let is_same = |form: &Form| form.id() == request.id;
                if !self.form.as_ref().is_some_and(is_same) {
                    self.form = Some(Form::new(request.clone()));
                }
            }
            _ => self.form = None,
        }
    }

    /// The permission that the card shows, which may be a moment behind.
    pub fn permission(&self) -> Option<&str> {
        match &self.work.asks {
            Asks::Permission { request, .. } => Some(&request.id),
            _ => None,
        }
    }

    /// The questions that the card shows, if `chat` still asks them.
    pub fn asked(&self, chat: &Transcript) -> Option<&Form> {
        let asked = chat.questions.as_ref()?;
        self.form.as_ref().filter(|form| form.id() == asked.id)
    }
}

/// An answer that a key picked. It isn't sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    pub session: String,
    /// The question's.
    pub request: String,
    pub option: String,
}

impl Keyed {
    /// The question that it answers, while that is still so: `session` is the
    /// one that is selected by now, `request` what it asks, and `form` that of
    /// its card if it is open, where another answer may have been pressed.
    pub fn question<'a>(
        &self,
        session: &str,
        request: &'a QuestionRequest,
        form: Option<&Form>,
    ) -> Option<&'a Question> {
        let is_picked = || form.is_none_or(|form| form.is_picked(0, &self.option));
        let is_it = session == self.session && request.id == self.request && is_picked();
        one_choice(request).filter(|_| is_it)
    }
}

/// What the map says of a permission that was answered.
pub fn permitted(tool: &str, allow: bool, always: bool) -> String {
    let did = match (allow, always) {
        (true, true) => "Always allowed",
        (true, false) => "Allowed",
        (false, _) => "Denied",
    };
    format!("{did} {tool}")
}

/// The same of an answer that was sent.
pub fn answered(option: &str) -> String {
    format!("Answered: {option}")
}

/// The messages that a card's buttons send, each with what its button says.
pub fn quick_replies(state: NodeState) -> &'static [(&'static str, &'static str)] {
    match state {
        NodeState::Failed => &[
            ("Try again", "Try again."),
            ("Explain the error", "Explain briefly what went wrong."),
            ("Fix it", "Fix the error, then run the checks again."),
        ],
        NodeState::Done => &[
            ("Continue", "Continue."),
            (
                "Summarize",
                "Summarize briefly what you did and what is left.",
            ),
            ("Run the tests", "Run the tests and tell me the result."),
        ],
        NodeState::Needs | NodeState::Working => &[],
    }
}

impl<R: Fn(&str, bool) -> f64> Stage<R> {
    /// Goes from a card that was answered to the next that waits.
    pub fn go_on_from(&mut self, id: &str) {
        // It asks for the next thing already.
        if self.map.asking().any(|asks| asks == id) {
            return;
        }
        let mut waiting = self.map.asking().chain(self.map.waiting());
        let next = waiting.find(|next| *next != id).map(str::to_owned);
        drop(waiting);
        if let Some(next) = next {
            let title = self.title_of(&next).to_owned();
            self.go_to(Node::Card(next), false);
            self.say(format!("Next: {title}"));
        } else {
            self.deselect();
            self.map.show_work(self.now());
            self.wake();
            self.say("All clear · nothing is waiting on you");
        }
    }
}
