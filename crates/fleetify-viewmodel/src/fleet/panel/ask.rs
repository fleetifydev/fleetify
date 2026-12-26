//! Questions to Fleet about the sessions, which it only answers
//! (`AskFleetCard`).

use fleetify_client::Client;

/// What the field says while it is empty.
pub const HINT: &str = "What's ct stuck on? Who's idle?";
/// What "Catch me up" writes into it.
pub const CATCH_UP: &str =
    "Catch me up on what each session has been doing and where I should focus.";

const FAILED: &str = "Couldn't reach Fleet — try again.";
/// How many answers are kept.
const KEPT: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub question: String,
    pub answer: String,
}

/// What Fleet was asked, one question at a time.
#[derive(Debug, Clone, Default)]
pub struct Questions {
    /// Newest first.
    answers: Vec<Answered>,
    asked: Option<String>,
}

impl Questions {
    pub fn answers(&self) -> &[Answered] {
        &self.answers
    }

    /// An answer is on its way.
    pub fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    /// The question in what was `written`, to be put to Fleet. Nothing when
    /// there is none, or while another one is on its way.
    pub fn ask(&mut self, written: &str) -> Option<String> {
        let question = written.trim();
        if question.is_empty() || self.is_asking() {
            return None;
        }
        self.asked = Some(question.to_owned());
        self.asked.clone()
    }

    /// Keeps Fleet's answer to the last question. `None` when it couldn't be
    /// asked.
    pub fn take(&mut self, answer: Option<String>) {
        if let Some(question) = self.asked.take() {
            let answer = answer.unwrap_or_else(|| FAILED.to_owned());
            self.answers.insert(0, Answered { question, answer });
            self.answers.truncate(KEPT);
        }
    }
}

/// Whether Fleet may be told of the sessions that are open in other apps. It
/// isn't told of what it may not know of for sure.
pub async fn sees_elsewhere(client: &Client) -> bool {
    let both = tokio::join!(client.shows_elsewhere(), client.fleet_sees_elsewhere());
    matches!(both, (Ok(true), Ok(true)))
}
