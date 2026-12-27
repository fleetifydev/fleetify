//! The questions that Fleet asks with a block at the end of its message, on a
//! provider with no tool to ask with (`lib/fleet-ask.ts`). The composer shows
//! them like an agent's, and the answer goes back as the next message.

use std::sync::LazyLock;

use fleetify_client::protocol::{Answer, Question, QuestionOption};
use regex::Regex;
use serde_json::Value;

use crate::chat::{Block, Message, QuestionRequest, Role, Transcript};
use crate::js;

/// What the ID of such a question begins with.
const PREFIX: &str = "fleet-ask:";
/// How many it asks at the most.
const MOST: usize = 4;

/// Whether these are questions of a message's, by their ID.
pub fn is_of_message(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// What Fleet's last message asks, until the user writes after it.
pub fn asked(chat: &Transcript) -> Option<QuestionRequest> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        let block = r"(?is)\[\[ASK\]\](.*?)\[\[/ASK\]\]";
        Regex::new(block).expect("the pattern is well formed")
    });
    if chat.turn.running || chat.questions.is_some() {
        return None;
    }
    let mut from_last = chat.messages.iter().rev();
    let last = from_last.find(|message| message.role != Role::System)?;
    if last.role != Role::Assistant {
        return None;
    }
    let text = text_of(last);
    let block = BLOCK.captures(&text)?;
    let asked: Value = serde_json::from_str(js::trim(&block[1])).ok()?;
    let questions = asked["questions"].as_array()?.iter().filter_map(question);
    let questions: Vec<_> = questions.take(MOST).collect();
    (!questions.is_empty()).then(|| QuestionRequest {
        id: format!("{PREFIX}{}", last.id),
        questions,
    })
}

fn text_of(message: &Message) -> String {
    let texts = message.content.iter();
    let texts: Vec<_> = texts.map(|b| Block::text(b).unwrap_or_default()).collect();
    texts.join("\n")
}

fn question(asked: &Value) -> Option<Question> {
    let words = |of: &Value, key: &str| of[key].as_str().map(str::to_owned);
    let written = |text: &String| !js::trim(text).is_empty();
    let options = asked["options"].as_array().into_iter().flatten();
    let options = options.filter_map(|option| {
        Some(QuestionOption {
            label: words(option, "label").filter(written)?,
            description: words(option, "description"),
        })
    });
    Some(Question {
        question: words(asked, "question").filter(written)?,
        header: words(asked, "header"),
        multi_select: asked["multiSelect"] == true,
        options: options.collect(),
        allow_other: true,
        placeholder: None,
        prefill: None,
    })
}

/// The answers as the message that gives them: only the answer to one
/// question, or a line for each.
pub fn answer(answers: &[Answer]) -> String {
    if let [only] = answers {
        return only.selected.join(", ");
    }
    let line = |answer: &Answer| {
        let header = answer.header.as_ref().filter(|header| !header.is_empty());
        let selected = match &*answer.selected {
            [] => "—".to_owned(),
            selected => selected.join(", "),
        };
        format!("{}: {selected}", header.unwrap_or(&answer.question))
    };
    let lines: Vec<_> = answers.iter().map(line).collect();
    lines.join("\n")
}
