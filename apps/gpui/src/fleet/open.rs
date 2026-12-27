//! The cards that are open on the map: how far they are, what the user answers
//! in them, and what goes on to the next one that waits.

use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::{Answer, Question};
use fleetify_viewmodel::chat::asking::{choice, one_choice, Form};
use fleetify_viewmodel::chat::{ChatTranscriptVm, Outgoing, QuestionRequest, Transcript};
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::work::{Asks, Work};
use gpui::{Context, Window};

use super::scene::{Scene, Stage};

/// How long after an answer the next one is gone to.
const AFTER_ANSWER: Duration = Duration::from_millis(1200);
/// An answer that was picked by its number.
pub struct Keyed {
    session: String,
    /// The question's.
    request: String,
    option: String,
}

/// What a chat tells an open card.
#[derive(Default)]
pub struct Told {
    pub work: Rc<Work>,
    /// The answers to its questions so far.
    pub form: Option<Form>,
}

impl Told {
    pub fn read(&mut self, chat: &Transcript) {
        self.work = Rc::new(Work::of(chat));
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
}

impl Scene {
    /// What an open card tells of its session.
    pub fn work(&self, id: &str) -> Rc<Work> {
        let told = self.chats.get(id).map(|chat| chat.told.work.clone());
        told.unwrap_or_else(|| Rc::new(Work::loading()))
    }

    pub fn form(&self, id: &str) -> Option<&Form> {
        self.chats.get(id)?.told.form.as_ref()
    }

    pub fn form_mut(&mut self, id: &str) -> Option<&mut Form> {
        self.chats.get_mut(id)?.told.form.as_mut()
    }

    pub fn measure(
        &mut self,
        id: &str,
        face: f64,
        body: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_stage(window, cx, |stage| stage.measure(id, face, body));
    }

    /// Opens a card or closes it.
    pub fn toggle(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.toggle(id));
    }

    /// Closes every card, or opens those that wait for the user.
    pub(super) fn toggle_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::toggle_all);
    }

    // ── What is done in them ──

    fn chat(&self, id: &str) -> Option<&ChatTranscriptVm> {
        self.chats.get(id).map(|chat| &chat.chat)
    }

    /// Sends a message to a session. False when it isn't on the map.
    pub fn send(&self, id: &str, message: Outgoing) -> bool {
        let chat = self.chat(id);
        if let Some(chat) = chat {
            chat.send(message);
        }
        chat.is_some()
    }

    /// Answers the permission `request` of a session if that is still what it
    /// waits for: the next one may have come since a card was drawn. Says which
    /// tool it was for.
    pub fn permit(&self, id: &str, request: &str, allow: bool, always: bool) -> Option<String> {
        let chat = self.chats.get(id)?;
        let asked = chat.shown.snapshot.permission.as_ref()?;
        if asked.id != request {
            return None;
        }
        chat.chat.answer_permission(request, allow, always, None);
        Some(asked.tool_name.clone())
    }

    /// The questions that a session's card shows, if they are still asked.
    fn asked(&self, id: &str) -> Option<&Form> {
        let asked = self.chats.get(id)?.shown.snapshot.questions.as_ref()?;
        self.form(id).filter(|form| form.id() == asked.id)
    }

    /// Answers the questions of a session, or skips them.
    pub fn answer(&self, id: &str, answers: Option<Vec<Answer>>) {
        if let Some((chat, form)) = self.chat(id).zip(self.asked(id)) {
            chat.answer_questions(form.id(), answers);
        }
    }

    /// Sends the form of a session, once every question has an answer.
    pub fn submit(&self, id: &str) {
        if let Some(answers) = self.form(id).and_then(Form::answers) {
            self.answer(id, Some(answers));
        }
    }

    // ── From the keyboard ──

    /// Answers the permission that the selected card waits for.
    pub(super) fn permit_selected(
        &mut self,
        allow: bool,
        always: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.stage.selection.session().map(str::to_owned) {
            self.permit_waiting(id, allow, always, window, cx);
        }
    }

    /// Answers the permission that a session waits for, and goes on.
    pub(super) fn permit_waiting(
        &mut self,
        id: String,
        allow: bool,
        always: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.permission_of(&id) else {
            return;
        };
        if let Some(tool) = self.permit(&id, &request, allow, always) {
            let did = match (allow, always) {
                (true, true) => "Always allowed",
                (true, false) => "Allowed",
                (false, _) => "Denied",
            };
            self.say(format!("{did} {tool}"), cx);
            self.advance_from(id, window, cx);
        }
    }

    /// The permission that a session asks for: by what its open card shows, or
    /// the bar on the composer, which both may be a moment behind.
    fn permission_of(&self, id: &str) -> Option<String> {
        let chat = self.chats.get(id)?;
        if self.stage.is_open(id) {
            return match &chat.told.work.asks {
                Asks::Permission { request, .. } => Some(request.id.clone()),
                _ => None,
            };
        }
        let asked = chat.shown.snapshot.permission.as_ref();
        let asked = asked.filter(|_| self.asks_as_told(id));
        asked.map(|request| request.id.clone())
    }

    /// The questions of the selected card, if it shows them.
    fn asked_openly(&self) -> Option<(&str, &Form)> {
        let id = self
            .stage
            .selection
            .session()
            .filter(|id| self.stage.is_open(id))?;
        let asks = &self.chats.get(id)?.told.work.asks;
        let form = self.asked(id)?;
        matches!(asks, Asks::Questions(_)).then_some((id, form))
    }

    /// Picks an answer of the selected card by its number. False when it
    /// doesn't ask for just one.
    pub(super) fn pick_answer(&mut self, number: usize, cx: &mut Context<Self>) -> bool {
        let Some((_, request)) = self.asked_here() else {
            return false;
        };
        let Some(question) = one_choice(request) else {
            return false;
        };
        let option = question.options.get(number - 1);
        if let Some(option) = option.map(|option| option.label.clone()) {
            self.pick(option, cx);
        }
        true
    }

    /// Whether a session asks for one answer of a few.
    pub(super) fn asks_for_one(&self, id: &str) -> bool {
        let chat = self.chats.get(id);
        let asked = chat.and_then(|chat| chat.shown.snapshot.questions.as_ref());
        asked.is_some_and(|request| one_choice(request).is_some())
    }

    /// Picks an answer to what the selected session asks. It isn't sent yet.
    pub(super) fn pick(&mut self, option: String, cx: &mut Context<Self>) {
        let Some((id, request)) = self.asked_here() else {
            return;
        };
        // The next question may have the same answers as the one that shows.
        if !self.stage.is_open(id) && !self.asks_as_told(id) {
            return;
        }
        let keyed = Keyed {
            session: id.to_owned(),
            request: request.id.clone(),
            option,
        };
        if self.stage.is_open(&keyed.session) {
            if let Some(form) = self.form_mut(&keyed.session) {
                form.pick(0, &keyed.option);
            }
        }
        self.keyed = Some(keyed);
        cx.notify();
    }

    /// What the selected session asks: by what its card shows if that is open.
    fn asked_here(&self) -> Option<(&str, &QuestionRequest)> {
        let id = self.stage.selection.session()?;
        if self.stage.is_open(id) {
            return self.asked_openly().map(|(id, form)| (id, form.request()));
        }
        let asked = &self.chats.get(id)?.shown.snapshot.questions;
        Some((id, asked.as_ref()?))
    }

    /// The question that the picked answer is for, while that is still so:
    /// another card may be selected by now, another question have come, or
    /// another answer been pressed.
    fn keyed_question(&self) -> Option<(&Keyed, &Question)> {
        let keyed = self.keyed.as_ref()?;
        let (id, request) = self.asked_here()?;
        let is_picked = || {
            let form = self.form(id).filter(|_| self.stage.is_open(id));
            form.is_none_or(|form| form.is_picked(0, &keyed.option))
        };
        let is_it = id == keyed.session && request.id == keyed.request && is_picked();
        let question = one_choice(request).filter(|_| is_it)?;
        Some((keyed, question))
    }

    /// The answer that is picked and not sent yet.
    pub(super) fn picked_answer(&self) -> Option<&str> {
        self.keyed_question().map(|(keyed, _)| &*keyed.option)
    }

    /// Sends the answer that was picked by its number. False when none was.
    pub(super) fn send_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let answer = self.keyed_question();
        let answer = answer.map(|(keyed, question)| choice(question, &keyed.option));
        let (Some(keyed), Some(answer)) = (self.keyed.take(), answer) else {
            return false;
        };
        // A closed card has no form to send.
        if let Some(chat) = self.chat(&keyed.session) {
            chat.answer_questions(&keyed.request, Some(vec![answer]));
        }
        self.say(format!("Answered: {}", keyed.option), cx);
        self.advance_from(keyed.session, window, cx);
        true
    }

    /// Goes from a card that was answered to the next that waits, after a
    /// moment and unless the user went on themself.
    pub(super) fn advance_from(&self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AFTER_ANSWER).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.stage.selection.session() == Some(&id) && !this.is_busy_inside(window, cx) {
                    this.go_on_from(&id, window, cx);
                }
            });
        })
        .detach();
    }

    fn go_on_from(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // It asks for the next thing already.
        if self.stage.map.asking().any(|asks| asks == id) {
            return;
        }
        let mut waiting = self.stage.map.asking().chain(self.stage.map.waiting());
        let next = waiting.find(|next| *next != id).map(str::to_owned);
        drop(waiting);
        if let Some(next) = next {
            let title = self.title_of(&next);
            self.go_to(Node::Card(next), window, cx);
            self.say(format!("Next: {title}"), cx);
        } else {
            self.deselect(window, cx);
            self.stage.map.show_work(self.stage.now());
            self.wake(window, cx);
            self.say("All clear · nothing is waiting on you", cx);
        }
    }
}
