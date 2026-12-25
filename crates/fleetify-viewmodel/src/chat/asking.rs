//! What the composer shows when the agent needs the user: the questions it
//! asks, answered one by one, and the words of a permission prompt
//! (`chat-input.tsx`, `permission-detail.tsx`).

use std::sync::Arc;

use fleetify_client::protocol::{Answer, Question};
use serde_json::Value;

use super::transcript::{PermissionRequest, QuestionRequest};
use crate::js;
use crate::tool_names::{humanized, server_action, server_tool};

/// An agent's questions while the user answers them.
#[derive(Debug, Clone)]
pub struct Answering {
    request: Arc<QuestionRequest>,
    step: usize,
    /// For each question, the options picked.
    picked: Vec<Vec<String>>,
    /// For each, the user's own words.
    own: Vec<String>,
}

impl Answering {
    pub fn new(request: Arc<QuestionRequest>) -> Self {
        let questions = &request.questions;
        let own = questions.iter().map(|q| q.prefill.clone());
        Self {
            step: 0,
            picked: vec![Vec::new(); questions.len()],
            own: own.map(Option::unwrap_or_default).collect(),
            request,
        }
    }

    pub fn id(&self) -> &str {
        &self.request.id
    }

    /// The question to answer now.
    pub fn question(&self) -> Option<&Question> {
        self.request.questions.get(self.step)
    }

    /// Which one it is, from 0.
    pub fn step(&self) -> usize {
        self.step
    }

    pub fn count(&self) -> usize {
        self.request.questions.len()
    }

    pub fn is_last(&self) -> bool {
        self.step + 1 >= self.count()
    }

    pub fn is_picked(&self, option: &str) -> bool {
        let picked = self.picked.get(self.step);
        picked.is_some_and(|picked| picked.iter().any(|label| label == option))
    }

    /// The user's own words for the question to answer now.
    pub fn own(&self) -> &str {
        self.own.get(self.step).map_or("", String::as_str)
    }

    /// Whether there is something to go on with. `typed` is what the
    /// composer's own field holds.
    pub fn is_answered(&self, typed: &str) -> bool {
        let many = self.question().is_some_and(|q| q.multi_select);
        let picked = self.picked.get(self.step).is_some_and(|p| !p.is_empty());
        (many && picked) || !js::trim(self.own()).is_empty() || !js::trim(typed).is_empty()
    }

    /// The user picked `option`. Where only one can be picked it is the
    /// answer: the next question comes, or the answers to all are given back.
    pub fn pick(&mut self, option: &str) -> Option<Vec<Answer>> {
        let many = self.question()?.multi_select;
        let picked = &mut self.picked[self.step];
        if many {
            match picked.iter().position(|label| label == option) {
                Some(at) => drop(picked.remove(at)),
                None => picked.push(option.to_owned()),
            }
            return None;
        }
        *picked = vec![option.to_owned()];
        self.own[self.step].clear();
        self.go_on("")
    }

    /// The user wrote `words` as their own answer.
    pub fn write(&mut self, words: &str) {
        let Some(question) = self.question() else {
            return;
        };
        if !question.multi_select && !js::trim(words).is_empty() {
            self.picked[self.step].clear();
        }
        words.clone_into(&mut self.own[self.step]);
    }

    /// Goes to the next question. After the last one the answers to all are
    /// given back, if there are any. `typed` counts as the user's own words
    /// where they wrote none.
    pub fn go_on(&mut self, typed: &str) -> Option<Vec<Answer>> {
        let own = self.own.get_mut(self.step)?;
        if js::trim(own).is_empty() {
            js::trim(typed).clone_into(own);
        }
        if !self.is_last() {
            self.step += 1;
            return None;
        }
        let answers: Vec<_> = self.answers().collect();
        let is_answered = answers.iter().any(|answer| !answer.selected.is_empty());
        is_answered.then_some(answers)
    }

    pub fn go_back(&mut self) {
        self.step = self.step.saturating_sub(1);
    }

    fn answers(&self) -> impl Iterator<Item = Answer> + '_ {
        answers(&self.request, &self.picked, &self.own)
    }
}

/// What was picked and written, as the answers to `request`. The user's own
/// words stand for a single choice, and join several.
fn answers<'a>(
    request: &'a QuestionRequest,
    picked: &'a [Vec<String>],
    own: &'a [String],
) -> impl Iterator<Item = Answer> + 'a {
    let given = picked.iter().zip(own);
    let asked = request.questions.iter().zip(given);
    asked.map(|(question, (picked, own))| {
        let own = js::trim(own);
        let mut selected = picked.clone();
        if !own.is_empty() {
            if !question.multi_select {
                selected.clear();
            }
            selected.push(own.to_owned());
        }
        answer(question, selected)
    })
}

fn answer(question: &Question, selected: Vec<String>) -> Answer {
    Answer {
        header: question.header.clone(),
        question: question.question.clone(),
        selected,
    }
}

/// An agent's questions on one card, answered in any order and sent together
/// (`ask-question-card.tsx`).
#[derive(Debug, Clone)]
pub struct Form {
    request: Arc<QuestionRequest>,
    /// For each question, the options picked.
    picked: Vec<Vec<String>>,
    /// For each, the user's own words.
    own: Vec<String>,
}

impl Form {
    pub fn new(request: Arc<QuestionRequest>) -> Self {
        let questions = &request.questions;
        let own = questions.iter().map(|q| q.prefill.clone());
        Self {
            picked: vec![Vec::new(); questions.len()],
            own: own.map(Option::unwrap_or_default).collect(),
            request,
        }
    }

    pub fn id(&self) -> &str {
        &self.request.id
    }

    pub fn request(&self) -> &QuestionRequest {
        &self.request
    }

    pub fn questions(&self) -> &[Question] {
        &self.request.questions
    }

    pub fn is_picked(&self, question: usize, option: &str) -> bool {
        let picked = self.picked.get(question);
        picked.is_some_and(|picked| picked.iter().any(|label| label == option))
    }

    /// The user's own words for a question.
    pub fn own(&self, question: usize) -> &str {
        self.own.get(question).map_or("", String::as_str)
    }

    /// The user pressed `option`.
    pub fn pick(&mut self, question: usize, option: &str) {
        let Some(asked) = self.request.questions.get(question) else {
            return;
        };
        let picked = &mut self.picked[question];
        if asked.multi_select {
            match picked.iter().position(|label| label == option) {
                Some(at) => drop(picked.remove(at)),
                None => picked.push(option.to_owned()),
            }
        } else {
            *picked = vec![option.to_owned()];
            self.own[question].clear();
        }
    }

    /// The user wrote `words` as their own answer.
    pub fn write(&mut self, question: usize, words: &str) {
        let Some(asked) = self.request.questions.get(question) else {
            return;
        };
        if !asked.multi_select && !js::trim(words).is_empty() {
            self.picked[question].clear();
        }
        words.clone_into(&mut self.own[question]);
    }

    /// The answers, once every question has one.
    pub fn answers(&self) -> Option<Vec<Answer>> {
        let answers = answers(&self.request, &self.picked, &self.own);
        let answers: Vec<_> = answers.collect();
        let is_complete = answers.iter().all(|answer| !answer.selected.is_empty());
        is_complete.then_some(answers)
    }
}

/// The question of `request` where it asks only one, with one answer: a key
/// can pick that.
pub fn one_choice(request: &QuestionRequest) -> Option<&Question> {
    match request.questions.as_slice() {
        [question] if !question.multi_select => Some(question),
        _ => None,
    }
}

/// `option` as the answer to `question`.
pub fn choice(question: &Question, option: &str) -> Answer {
    answer(question, vec![option.to_owned()])
}

/// How a permission prompt is put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// "Can I run a shell command?"
    pub question: String,
    /// The tool, as the chat names it.
    pub tool: String,
    /// What it would do. Empty when the prompt doesn't say.
    pub detail: String,
    /// How many lines that is.
    pub lines: usize,
    /// Whether that is too long to show it all at first.
    pub is_long: bool,
    /// All that the tool was given, where the detail leaves some of it out.
    pub input: Option<String>,
}

/// Puts `request` in words. `server` names the server attached as a slug.
pub fn asked(request: &PermissionRequest, server: &dyn Fn(&str) -> String) -> Asked {
    const LINES: usize = 8;
    const CHARS: usize = 600;

    let name = |slug: &str| match &request.server {
        Some(server) => server.name.clone(),
        None => server(slug),
    };
    let tool = &request.tool_name;
    let action = match server_tool(tool) {
        Some(on) => server_action(on.tool, &name(on.slug)),
        None => {
            let told = request.tool_description.clone();
            let known = || action(tool).map(str::to_owned);
            told.or_else(known)
                .unwrap_or_else(|| humanized(tool, str::to_owned).to_lowercase())
        }
    };
    let is_plan = matches!(&**tool, "ExitPlanMode" | "EnterPlanMode");
    let detail = request.command.clone();
    let lines = detail.split('\n').count();
    let input = Some(&request.input).filter(|input| !input.is_null());
    let input = input.and_then(pretty);
    Asked {
        question: if is_plan {
            format!("Ready to {action}?")
        } else {
            format!("Can I {action}?")
        },
        tool: humanized(tool, name),
        is_long: lines > LINES || js::len(&detail) > CHARS,
        lines,
        input: input.filter(|input| input != "{}" && *input != detail),
        detail,
    }
}

fn pretty(input: &Value) -> Option<String> {
    serde_json::to_string_pretty(input).ok()
}

fn action(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "Bash" | "PowerShell" => "run a shell command",
        "Read" => "read a file",
        "Write" => "create a new file",
        "Edit" => "edit a file",
        "MultiEdit" => "edit multiple files",
        "Glob" => "search for files",
        "Grep" => "search the code",
        "Agent" => "dispatch a subagent",
        "WebFetch" => "fetch a URL",
        "WebSearch" => "search the web",
        "TodoWrite" => "update the task list",
        "NotebookEdit" => "edit a notebook",
        "NotebookRead" => "read a notebook",
        "EnterPlanMode" => "switch to planning mode",
        "ExitPlanMode" => "exit planning mode and begin execution",
        _ => return None,
    })
}
