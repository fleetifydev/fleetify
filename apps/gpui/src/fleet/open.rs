//! The cards that are open on the map: how far they are, what the user answers
//! in them, and what goes on to the next one that waits.

use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::{Answer, Question};
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::chat::asking::{choice, one_choice, Form};
use fleetify_viewmodel::chat::{ChatTranscriptVm, Outgoing, QuestionRequest, Transcript};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::work::{Asks, Work};
use gpui::{Context, Window};

use super::cards::is_seen;
use super::scene::{Scene, CARD_H};
use crate::theme::curve;

pub const EASE: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.7,
    x2: 0.2,
    y2: 1.0,
};
/// How long a body takes to open, to close, and to show or fade meanwhile, ms.
pub const OPENS: f64 = 340.0;
pub const CLOSES: f64 = 320.0;
pub const FADES: f64 = 240.0;
/// How long after an answer the next one is gone to.
const AFTER_ANSWER: Duration = Duration::from_millis(1200);
/// How long after a project's cards opened it is brought into view.
const FITS_AFTER: Duration = Duration::from_millis(80);
/// While the camera flies, a text breaks here and there as its size goes
/// through whole pixels: how much a height has to change to count then, and at
/// rest, px of the map.
const FLYING: f64 = 3.0;
const RESTING: f64 = 0.5;

/// A card that is open, or on its way there or back.
#[derive(Debug, Clone, Copy)]
pub struct Unfold {
    pub is_open: bool,
    since: f64,
    /// How far it was and how strong it showed then.
    from: (f64, f64),
    /// How high its face and its body are, px of the map, once measured.
    measured: Option<(f64, f64)>,
}

/// How far a body is out, and how strong it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub height: f64,
    pub opacity: f64,
}

impl Unfold {
    fn new(now: f64) -> Self {
        Self {
            is_open: true,
            since: now,
            from: (0.0, 0.0),
            measured: None,
        }
    }

    pub fn shown(&self, now: f64) -> Shown {
        let to = if self.is_open { 1.0 } else { 0.0 };
        let takes = if self.is_open { OPENS } else { CLOSES };
        let part = |takes: f64, along: CubicBezier| {
            let part = ((now - self.since) / takes).clamp(0.0, 1.0);
            f64::from(curve(along)(part as f32))
        };
        let fades = fleetify_tokens::motion::easing::EASE;
        Shown {
            height: self.from.0 + (to - self.from.0) * part(takes, EASE),
            opacity: self.from.1 + (to - self.from.1) * part(FADES, fades),
        }
    }

    fn turn(&mut self, is_open: bool, now: f64) {
        let shown = self.shown(now);
        self.from = (shown.height, shown.opacity);
        self.since = now;
        self.is_open = is_open;
    }

    fn is_moving(&self, now: f64) -> bool {
        now - self.since < if self.is_open { OPENS } else { CLOSES }
    }

    /// How high the card's face is.
    pub fn face(&self) -> f64 {
        match self.measured {
            Some((face, _)) if self.is_open => face,
            _ => CARD_H,
        }
    }

    /// How high its body is when all of it shows.
    pub fn body(&self) -> f64 {
        self.measured.map_or(0.0, |(_, body)| body)
    }

    fn height(&self, now: f64) -> f64 {
        self.face() + self.body() * self.shown(now).height
    }

    /// How high it is going to be.
    fn end(&self) -> f64 {
        match self.measured {
            Some((face, body)) if self.is_open => face + body,
            _ => CARD_H,
        }
    }
}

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
    // ── Which are open ──

    pub fn is_open(&self, id: &str) -> bool {
        let state = self.states.get(id).copied().unwrap_or(NodeState::Done);
        self.opened.is_open(id, state, self.selection.session())
    }

    pub fn has_open_card(&self) -> bool {
        self.carded().any(|(id, _)| self.is_open(id))
    }

    pub fn unfold(&self, id: &str) -> Option<&Unfold> {
        self.unfolds.get(id)
    }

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

    /// The sessions with a card, each with how it stands.
    fn carded(&self) -> impl Iterator<Item = (&str, NodeState)> {
        let rows = self.map.columns().iter().flat_map(|column| &column.rows);
        rows.map(|row| (row.id.as_str(), row.state))
    }

    /// Starts to open and to close cards, by what is open now.
    pub(super) fn turn_cards(&mut self, reduced: bool) {
        let now = self.now();
        let cards: Vec<_> = self
            .carded()
            .map(|(id, state)| {
                let is_open = self.opened.is_open(id, state, self.selection.session());
                (id.to_owned(), is_open)
            })
            .collect();
        self.unfolds
            .retain(|id, _| cards.iter().any(|(card, _)| card == id));
        for (id, is_open) in cards {
            match self.unfolds.get_mut(&id) {
                Some(unfold) if unfold.is_open != is_open => unfold.turn(is_open, now),
                None if is_open => {
                    self.unfolds.insert(id, Unfold::new(now));
                }
                _ => {}
            }
        }
        if reduced {
            for unfold in self.unfolds.values_mut() {
                unfold.since = f64::NEG_INFINITY;
            }
        }
        self.unfolds
            .retain(|_, unfold| unfold.is_open || unfold.is_moving(now));
    }

    /// Whether a card opens or closes at the moment.
    pub(super) fn is_turning(&self) -> bool {
        let now = self.now();
        // One that is closed and still here has to go.
        let mut unfolds = self.unfolds.values();
        unfolds.any(|unfold| unfold.is_moving(now) || !unfold.is_open)
    }

    pub(super) fn card_height(&self, id: &str) -> f64 {
        let unfold = self.unfolds.get(id);
        unfold.map_or(CARD_H, |unfold| unfold.height(self.now()))
    }

    /// How much a card is still going to grow by.
    pub(super) fn grows(&self, id: &str) -> f64 {
        let unfold = self.unfolds.get(id);
        unfold.map_or(0.0, |unfold| unfold.end() - unfold.height(self.now()))
    }

    /// Whether the face and the body of a card, drawn as high as this, measure
    /// something else than what the map was laid out for.
    pub fn is_new_measure(&self, id: &str, face: f64, body: f64) -> bool {
        let Some(unfold) = self.unfolds.get(id) else {
            return false;
        };
        let least = if self.map.is_flying() {
            FLYING
        } else {
            RESTING
        };
        unfold.measured.is_none_or(|(was_face, was_body)| {
            (was_face - face).abs() > least || (was_body - body).abs() > least
        })
    }

    pub fn measure(
        &mut self,
        id: &str,
        face: f64,
        body: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.now();
        let Some(unfold) = self.unfolds.get_mut(id) else {
            return;
        };
        if unfold.measured.is_none() {
            // It opens from here on.
            unfold.since = now;
        }
        unfold.measured = Some((face, body));
        self.arrange(window, cx);
        if self.brings.as_deref() == Some(id) {
            self.brings = None;
            self.bring(id);
        }
        self.wake(window, cx);
        cx.notify();
    }

    /// Brings a card into view with all that it is going to show.
    fn bring(&mut self, id: &str) {
        let (grows, now) = (self.grows(id), self.now());
        self.map.focus(&Node::Card(id.to_owned()), grows, now);
    }

    /// A card that opened as high as it was measured before isn't brought into
    /// view any later.
    pub(super) fn note_brought(&mut self) {
        let now = self.now();
        let unfold = self.brings.as_ref().and_then(|id| self.unfolds.get(id));
        if unfold.is_some_and(|unfold| unfold.measured.is_some() && !unfold.is_moving(now)) {
            self.brings = None;
        }
    }

    /// Opens a card or closes it.
    pub fn toggle(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.turn(id, !self.is_open(id), window, cx);
    }

    /// Opens a card or closes it. One that `opens` is selected, and comes into
    /// view with all it shows.
    pub(super) fn turn(
        &mut self,
        id: &str,
        opens: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !opens {
            self.opened.close(id);
            self.brings = None;
            if self.selection.session() == Some(id) {
                // The camera is free again.
                self.map.pick(None);
            }
        } else {
            self.opened.open(id);
            let node = Node::Card(id.to_owned());
            self.choose(Some(node.clone()), window, cx);
            // One that is drawn says how high it gets.
            let is_measured = self.unfold(id).is_some_and(|u| u.measured.is_some());
            let is_drawn = || {
                let place = self.place(&node).map(|place| self.in_view(place));
                place.is_some_and(|at| is_seen(self, at))
            };
            if is_measured || !is_drawn() {
                self.bring(id);
            }
            self.brings = Some(id.to_owned());
        }
        self.turned(window, cx);
    }

    /// What is open changed.
    pub(super) fn turned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.arrange(window, cx);
        self.wake(window, cx);
        cx.notify();
    }

    /// Closes every card, or opens those that wait for the user.
    pub(super) fn toggle_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.map.pick(None);
        let cards: Vec<_> = self.carded().map(|(id, s)| (id.to_owned(), s)).collect();
        if self.has_open_card() {
            let cards = cards.iter().map(|(id, state)| (id.as_str(), *state));
            self.opened.close_all(cards, self.selection.session());
            self.map.center_hub(self.now());
            self.say(
                "All cards closed · double-click Fleetify to open what needs you",
                cx,
            );
        } else {
            let needs = cards.iter().filter(|(_, s)| *s == NodeState::Needs);
            let needs: Vec<_> = needs.map(|(id, _)| id.as_str()).collect();
            self.opened.open_only(needs.iter().copied());
            match needs.len() {
                0 => self.say("Nothing needs you right now", cx),
                1 => self.say("Opened 1 that needs you", cx),
                count => self.say(format!("Opened {count} that need you"), cx),
            }
        }
        self.turned(window, cx);
    }

    /// Closes the cards of a project if any is open, or else opens them all.
    pub(super) fn toggle_project(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = self.map.columns();
        let Some(column) = columns.iter().find(|column| column.key == key) else {
            return;
        };
        let stacks = columns.iter().filter(|c| c.project == column.project);
        let rows = stacks.flat_map(|column| &column.rows);
        let ids: Vec<_> = rows.map(|row| row.id.clone()).collect();
        let opens = !ids.iter().any(|id| self.is_open(id));
        self.opened.set(ids.iter().map(String::as_str), opens);
        self.turned(window, cx);
        if opens {
            let key = key.to_owned();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(FITS_AFTER).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.fit_project(&key);
                    this.wake(window, cx);
                });
            })
            .detach();
        }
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
        if let Some(id) = self.selection.session().map(str::to_owned) {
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
        if self.is_open(id) {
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
        let id = self.selection.session().filter(|id| self.is_open(id))?;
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
        if !self.is_open(id) && !self.asks_as_told(id) {
            return;
        }
        let keyed = Keyed {
            session: id.to_owned(),
            request: request.id.clone(),
            option,
        };
        if self.is_open(&keyed.session) {
            if let Some(form) = self.form_mut(&keyed.session) {
                form.pick(0, &keyed.option);
            }
        }
        self.keyed = Some(keyed);
        cx.notify();
    }

    /// What the selected session asks: by what its card shows if that is open.
    fn asked_here(&self) -> Option<(&str, &QuestionRequest)> {
        let id = self.selection.session()?;
        if self.is_open(id) {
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
            let form = self.form(id).filter(|_| self.is_open(id));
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
                if this.selection.session() == Some(&id) && !this.is_busy_inside(window, cx) {
                    this.go_on_from(&id, window, cx);
                }
            });
        })
        .detach();
    }

    fn go_on_from(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // It asks for the next thing already.
        if self.map.asking().any(|asks| asks == id) {
            return;
        }
        let mut waiting = self.map.asking().chain(self.map.waiting());
        let next = waiting.find(|next| *next != id).map(str::to_owned);
        drop(waiting);
        if let Some(next) = next {
            let title = self.title_of(&next);
            self.go_to(Node::Card(next), false, window, cx);
            self.say(format!("Next: {title}"), cx);
        } else {
            self.deselect(window, cx);
            self.map.show_work(self.now());
            self.wake(window, cx);
            self.say("All clear · nothing is waiting on you", cx);
        }
    }

    pub fn works(&self, id: &str) -> bool {
        self.states.get(id) == Some(&NodeState::Working)
    }
}
