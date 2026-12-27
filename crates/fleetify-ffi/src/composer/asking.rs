//! What the agent asks of the user: its questions, answered one by one, and
//! whether it may use a tool.

use std::sync::Arc;

use fleetify_client::protocol::Answer;
use fleetify_viewmodel::chat::asking::{asked, Answering, Asked};
use fleetify_viewmodel::chat::PermissionRequest;
use fleetify_viewmodel::fleet::ask;

use super::state::{ComposerOption, ComposerPermission, ComposerQuestion, OwnAnswer};
use super::{same, Now};

/// A permission prompt while it shows.
pub(super) struct Asking {
    request: Arc<PermissionRequest>,
    words: Asked,
}

impl Asking {
    pub fn shown(&self) -> ComposerPermission {
        let words = &self.words;
        ComposerPermission {
            id: self.request.id.clone(),
            question: words.question.clone(),
            tool: words.tool.clone(),
            detail: words.detail.clone(),
            lines: words.lines,
            is_long: words.is_long,
            input: words.input.clone(),
            can_always_allow: self.request.can_always_allow,
        }
    }
}

impl Now {
    /// Takes the questions the agent asks now.
    pub(super) fn look_at_questions(&mut self) {
        let asked = self.seen.questions.clone().or_else(|| {
            // Fleet can ask in a message, too.
            let _ = self.links.map.as_ref()?;
            let asked = ask::asked(&self.seen)?;
            (self.done_with.as_ref() != Some(&asked.id)).then(|| Arc::new(asked))
        });
        let id = asked.as_ref().map(|asked| &*asked.id);
        if self.answering.as_ref().map(Answering::id) != id {
            self.answering = asked.map(Answering::new);
        }
    }

    /// Takes the permission prompt that waits now.
    pub(super) fn look_at_permission(&mut self) {
        let request = self.seen.permission.clone();
        let shown = self.asking.as_ref().map(|asking| &asking.request);
        if same(shown, request.as_ref()) {
            return;
        }
        self.asking = request.map(|request| Asking {
            words: asked(&request, &|slug| self.server_name(slug)),
            request,
        });
    }

    pub(super) fn question(&self) -> Option<ComposerQuestion> {
        let answering = self.answering.as_ref()?;
        let question = answering.question()?;
        let option = |option: &fleetify_client::protocol::QuestionOption| ComposerOption {
            label: option.label.clone(),
            about: option.description.clone().filter(|about| !about.is_empty()),
            is_picked: answering.is_picked(&option.label),
        };
        let hint = || {
            let hint = if question.options.is_empty() {
                "Write your answer…"
            } else {
                "Or write your own answer…"
            };
            hint.to_owned()
        };
        let has_own = question.allow_other || question.options.is_empty();
        let prefill = question.prefill.as_deref().unwrap_or_default();
        Some(ComposerQuestion {
            id: answering.id().to_owned(),
            step: answering.step(),
            count: answering.count(),
            question: question.question.clone(),
            many: question.multi_select,
            options: question.options.iter().map(option).collect(),
            own: has_own.then(|| OwnAnswer {
                text: answering.own().to_owned(),
                hint: question.placeholder.clone().unwrap_or_else(hint),
                is_long: prefill.contains('\n'),
            }),
            is_answered: answering.is_answered(&self.text),
        })
    }

    pub(super) fn next_question(&mut self) {
        let Some(answering) = &mut self.answering else {
            return;
        };
        if !answering.is_answered(&self.text) {
            return;
        }
        let step = answering.step();
        let answers = answering.go_on(&self.text);
        self.went_on(step, answers);
    }

    pub(super) fn pick_option(&mut self, option: &str) {
        let Some(answering) = &mut self.answering else {
            return;
        };
        let step = answering.step();
        let answers = answering.pick(option);
        self.went_on(step, answers);
    }

    /// Shows the next question, or gives the answers to all.
    fn went_on(&mut self, from: usize, answers: Option<Vec<Answer>>) {
        let Some(answering) = &self.answering else {
            return;
        };
        if let Some(answers) = answers {
            let id = answering.id().to_owned();
            if ask::is_of_message(&id) {
                // Without having gone out they stay, to be sent again.
                if !self.answer_fleet(ask::answer(&answers)) {
                    return;
                }
                self.is_done_with(&id);
            } else {
                self.links.chat.answer_questions(&id, Some(answers));
            }
        } else if answering.step() == from {
            return;
        }
        self.set_text("");
    }

    pub(super) fn previous_question(&mut self) {
        if let Some(answering) = &mut self.answering {
            answering.go_back();
            self.set_text("");
        }
    }

    pub(super) fn skip_questions(&mut self) {
        let id = self.answering.as_ref().map(|now| now.id().to_owned());
        if let Some(id) = id {
            if !self.is_done_with(&id) {
                self.links.chat.answer_questions(&id, None);
            }
        }
    }

    pub(super) fn allow(&self, always: bool) -> bool {
        let Some(Asking { request, .. }) = &self.asking else {
            return false;
        };
        if always && !request.can_always_allow {
            return false;
        }
        let chat = &self.links.chat;
        chat.answer_permission(&request.id, true, always, None);
        true
    }

    pub(super) fn deny(&self) {
        if let Some(Asking { request, .. }) = &self.asking {
            let chat = &self.links.chat;
            chat.answer_permission(&request.id, false, false, None);
        }
    }

    pub(super) fn stop(&self) -> bool {
        if self.links.map.is_some() {
            return self.stop_fleet();
        }
        let runs = self.seen.turn.running;
        // The stop first: after a no the agent would go on for a moment.
        if runs {
            self.links.chat.stop();
        }
        self.deny();
        runs || self.asking.is_some()
    }
}
