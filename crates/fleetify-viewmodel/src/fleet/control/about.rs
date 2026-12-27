//! What an agent's chat tells the control centre of it.

use super::super::face::{calls, files, first_line, is_plan, last_said, plan, texts};
use super::super::layout::NodeState;
use super::super::text::{gist, in_words};
use crate::chat::{Block, Role, StepStatus, Transcript};

/// Worked out anew when the chat changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct About {
    /// What it wants to run.
    pub wants: Option<String>,
    /// The tool that it wants to use.
    pub tool: Option<String>,
    /// What it asks first.
    pub question: Option<String>,
    /// The answers to pick from, where one of them is the whole answer.
    pub options: Vec<String>,
    /// The step under way, else the last one.
    does: String,
    /// The gist of what it said last. `None` if it said nothing.
    said: Option<String>,
    /// The first line of what the step that broke came back with.
    broke: Option<String>,
    /// The first thing that the user asked.
    pub task: Option<String>,
    pub steps: usize,
    pub failed: usize,
    /// How many files it changed.
    pub files: usize,
    pub plan: Option<Progress>,
}

/// How far an agent is with its plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    /// What it does now.
    pub now: Option<String>,
}

/// Where an agent is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now {
    Wants(String),
    Asks(String),
    Does(String),
    Broke(String),
    Said(String),
    Nothing,
}

impl About {
    /// Whether it asks the user for the same as `other`.
    pub fn asks_as(&self, other: &Self) -> bool {
        (&self.wants, &self.tool, &self.question, &self.options)
            == (&other.wants, &other.tool, &other.question, &other.options)
    }

    pub fn of(chat: &Transcript) -> Self {
        let calls = calls(chat);
        let steps: Vec<_> = calls.iter().filter(|call| !is_plan(call.name)).collect();
        let has = |status| move |call: &&&_| -> bool { status_of(call) == status };
        let running = steps.iter().rfind(has(StepStatus::Running));
        let thinks = |block: &Block| matches!(block, Block::Thinking { .. });
        let does = match running.or(steps.last()) {
            Some(call) => in_words(call.name, call.input),
            None if chat.answer.iter().any(|block| thinks(block)) => "Thinking".to_owned(),
            None => String::new(),
        };
        let broke = steps.iter().rfind(has(StepStatus::Errored));
        let broke = broke.and_then(|call| call.output).map(first_line);
        let permission = chat.permission.as_ref();
        let questions = chat.questions.as_ref().map(|asked| &asked.questions[..]);
        let question = questions.and_then(<[_]>::first);
        let options = match questions {
            Some([question]) if !question.multi_select => {
                let options = question.options.iter();
                options.map(|option| option.label.clone()).collect()
            }
            _ => Vec::new(),
        };
        let plan = plan(&calls);
        let asked = chat.messages.iter().filter(|m| m.role == Role::User);
        let mut asked = asked.map(|message| texts(&message.content));
        Self {
            wants: permission.map(|asked| match asked.command.as_str() {
                "" => asked.tool_name.clone(),
                command => command.to_owned(),
            }),
            tool: permission.map(|asked| asked.tool_name.clone()),
            question: question.map(|question| question.question.clone()),
            options,
            does,
            said: last_said(chat).map(|said| gist(&said).text),
            broke: broke.filter(|why| !why.is_empty()).map(str::to_owned),
            task: asked.find(|text| !text.is_empty()),
            steps: steps.len(),
            failed: steps.iter().filter(has(StepStatus::Errored)).count(),
            files: files(&calls).len(),
            plan: (!plan.is_empty()).then(|| Progress {
                done: plan.iter().filter(|step| step.is_done).count(),
                total: plan.len(),
                now: plan.iter().find(|step| step.is_now).map(|s| s.text.clone()),
            }),
        }
    }

    /// What it is at, for the list of agents.
    pub fn line(&self, state: NodeState) -> String {
        let said = self.said.as_ref().filter(|said| !said.is_empty()).cloned();
        match (&self.wants, &self.question, state) {
            (Some(command), ..) => format!("wants to run {command}"),
            (None, Some(question), _) => question.clone(),
            (.., NodeState::Working) => self.does.clone(),
            (.., NodeState::Failed) => said.unwrap_or_else(|| "stopped with an error".to_owned()),
            _ => said.unwrap_or_else(|| self.does.clone()),
        }
    }

    /// The same at full length.
    pub fn now(&self, state: NodeState) -> Now {
        if let Some(command) = &self.wants {
            return Now::Wants(command.clone());
        }
        if let Some(question) = &self.question {
            return Now::Asks(question.clone());
        }
        match (state, &self.said) {
            (NodeState::Working, _) if self.does.is_empty() => Now::Does("thinking".to_owned()),
            (NodeState::Working, _) => Now::Does(self.does.clone()),
            (NodeState::Failed, said) => {
                let why = self.broke.as_ref().or(said.as_ref());
                let why = why.map_or("It stopped with an error", |why| why);
                Now::Broke(why.to_owned())
            }
            (_, Some(said)) => Now::Said(said.clone()),
            (_, None) => Now::Nothing,
        }
    }
}

fn status_of(call: &super::super::face::Call) -> StepStatus {
    call.status
}
