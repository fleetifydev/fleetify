//! The open cards of Fleet's map: what is read for them, and what the user
//! answers and does in them.

use std::collections::hash_map::Entry;
use std::sync::Arc;

use fleetify_client::protocol::{Answer, Question, Session};
use fleetify_viewmodel::chat::asking::{choice, one_choice, Form};
use fleetify_viewmodel::chat::{Outgoing, QuestionRequest, Transcript};
use fleetify_viewmodel::fleet::answer::{answered, permitted, Keyed, Told};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::work::Work;
use fleetify_viewmodel::fleet::{branch, folder};
use fleetify_viewmodel::sessions::CommandError;

use tokio::task::JoinHandle;

use super::work::{came, changes, FleetCame, FleetHunk, FleetWork};
use super::{unix_now, FleetMap, Seat};

/// A card that is open, or was: what the user answered in it so far stays.
pub(super) struct Card {
    told: Told,
    /// The chat that this is from.
    read: Option<Arc<Transcript>>,
    shows_earlier: bool,
    /// It may say something new.
    is_due: bool,
    /// What Swift was told of it.
    given: Option<FleetWork>,
}

impl Card {
    fn new() -> Self {
        Self {
            told: Told {
                work: Arc::new(Work::loading()),
                form: None,
            },
            read: None,
            shows_earlier: false,
            is_due: true,
            given: None,
        }
    }

    fn read(&mut self, chat: &Arc<Transcript>) {
        let is_known = |read: &Arc<Transcript>| Arc::ptr_eq(read, chat);
        if !self.read.as_ref().is_some_and(is_known) {
            self.told.read(chat);
            self.read = Some(chat.clone());
            self.is_due = true;
        }
    }
}

/// What can be done with a session from its card's menu, and how it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetDeed {
    Stop,
    Restart,
    Fork,
    Pin,
    Unpin,
    /// It starts over with its next message.
    Reset,
}

impl FleetDeed {
    fn name(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Fork => "Fork",
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::Reset => "Reset",
        }
    }
}

/// What a card's menu is about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetCardFacts {
    pub title: String,
    pub is_open: bool,
    pub is_working: bool,
    pub is_pinned: bool,
    pub branch: Option<String>,
    pub folder: Option<String>,
}

#[uniffi::export]
impl FleetMap {
    /// The body of an open card is this high, px of the map, when all of it
    /// shows. A card starts to open once that is known.
    pub fn measured(&self, session_id: String, body: f64) {
        let mut seat = self.seat();
        let Some(face) = seat.faces.get(&session_id).map(|face| face.open_height()) else {
            return;
        };
        if seat.stage.is_new_measure(&session_id, face, body) {
            seat.stage.measure(&session_id, face, body);
        }
    }

    /// Opens a card or closes it.
    pub fn toggle(&self, session_id: String) {
        self.with_stage(|stage| stage.toggle(&session_id));
    }

    /// Something in a card was scrolled, which the camera waits for.
    pub fn card_scrolled(&self) {
        self.with_stage(|stage| stage.map.card_scrolled(stage.now()));
    }

    /// A field in a card has the keyboard, or none has any more. The camera
    /// leaves the user alone while they write.
    pub fn set_typing(&self, is_typing: bool) {
        self.with_stage(|stage| stage.map.set_typing(is_typing));
    }

    /// The pointer was pressed anew, wherever that is on the map.
    pub fn forget_click(&self) {
        self.with_stage(super::Stage::forget_click);
    }

    // ── What shows in it ──

    /// Shows all turns of a card, or the latest.
    pub fn show_earlier(&self, session_id: String, shows: bool) {
        self.change(&session_id, |card| card.shows_earlier = shows);
    }

    /// What came of a step of a card.
    pub fn came(&self, session_id: String, step_id: String) -> Option<FleetCame> {
        let seat = self.seat();
        came(&seat.cards.get(&session_id)?.told.work, &step_id)
    }

    /// The changes of one of a card's files.
    pub fn changes(&self, session_id: String, path: String) -> Vec<FleetHunk> {
        let seat = self.seat();
        let card = seat.cards.get(&session_id);
        card.map_or_else(Vec::new, |card| changes(&card.told.work, &path))
    }

    // ── What is answered in it ──
    //
    // Each answer names the request that it is for, and does nothing once the
    // session waits for another.

    /// Answers a permission.
    pub fn permit(&self, session_id: String, request_id: String, allow: bool, always: bool) {
        self.permitted(&session_id, &request_id, allow, always);
    }

    /// The user pressed an option of a card's question.
    pub fn pick(&self, session_id: String, request_id: String, question: u32, option: String) {
        self.with_form(&session_id, &request_id, |form| {
            form.pick(question as usize, &option);
        });
    }

    /// The user wrote an answer of their own.
    pub fn write(&self, session_id: String, request_id: String, question: u32, words: String) {
        self.with_form(&session_id, &request_id, |form| {
            form.write(question as usize, &words);
        });
    }

    /// Sends the answers to a card's questions, once every one has some.
    pub fn submit(&self, session_id: String, request_id: String) {
        let seat = self.seat();
        let form = seat.cards.get(&session_id);
        let form = form.and_then(|card| card.told.form.as_ref());
        if let Some(answers) = form.and_then(Form::answers) {
            self.answer(&seat, &session_id, &request_id, Some(answers));
        }
    }

    /// Lets the agent go on without them.
    pub fn skip(&self, session_id: String, request_id: String) {
        self.answer(&self.seat(), &session_id, &request_id, None);
    }

    /// Goes from a session that was answered by a key to the next that waits,
    /// unless the user went on themself.
    pub fn go_on_from(&self, session_id: String) {
        self.with_stage(|stage| {
            if stage.selection.session() == Some(&session_id) {
                stage.go_on_from(&session_id);
            }
        });
    }

    // ── What else is done with a session ──

    /// Sends one of the messages that a card has buttons for.
    pub fn send(&self, session_id: String, text: String) {
        let message = Outgoing {
            text,
            ..Outgoing::default()
        };
        self.send_to(&session_id, message);
    }

    /// The session whose card is at a place of the view. It is selected.
    pub fn card_at(&self, x: f64, y: f64) -> Option<String> {
        self.with_stage(|stage| stage.card_at((x, y)))
    }

    /// What the menu of a card has to know, or `None` once that is gone.
    pub fn card_facts(&self, session_id: String) -> Option<FleetCardFacts> {
        self.with_stage(|stage| {
            let session: &Session = stage.session(&session_id)?;
            Some(FleetCardFacts {
                title: stage.title_of(&session_id).to_owned(),
                is_open: stage.is_open(&session_id),
                is_working: stage.works(&session_id),
                is_pinned: session.pinned,
                branch: branch(session).map(str::to_owned),
                folder: folder(session).map(str::to_owned),
            })
        })
    }

    /// Does something with a session. The map says how it went, and this why it
    /// didn't work.
    pub async fn carry_out(&self, session_id: String, deed: FleetDeed) -> Option<String> {
        let (vm, runtime) = (&self.follower.vm, &self.follower.runtime);
        let outcome = match deed {
            FleetDeed::Stop => runtime.spawn(vm.stop(&session_id)),
            FleetDeed::Restart => runtime.spawn(vm.restart(&session_id)),
            FleetDeed::Reset => runtime.spawn(vm.reset(&session_id)),
            FleetDeed::Pin => runtime.spawn(vm.pin(&session_id, true)),
            FleetDeed::Unpin => runtime.spawn(vm.pin(&session_id, false)),
            FleetDeed::Fork => {
                let forks = vm.fork(&session_id);
                runtime.spawn(async move { forks.await.map(|_| ()) })
            }
        };
        self.tell_of(deed.name(), outcome).await
    }

    /// Gives a session another name. It says the same.
    pub async fn rename(&self, session_id: String, title: String) -> Option<String> {
        let renames = self.follower.vm.rename(&session_id, &title);
        let outcome = self.follower.runtime.spawn(renames);
        self.tell_of("Rename", outcome).await
    }

    /// Stops a session. The card shows what comes of it.
    pub fn stop(&self, session_id: String) {
        let stops = self.follower.vm.stop(&session_id);
        self.follower.runtime.spawn(async move {
            let outcome: Result<(), CommandError> = stops.await;
            if let Err(error) = outcome {
                tracing::warn!(%error, "couldn't stop a session");
            }
        });
    }

    /// Says something on the map for a moment.
    pub fn say(&self, what: String) {
        self.with_stage(|stage| stage.say(what));
    }
}

impl FleetMap {
    /// Reads the chats of the cards that are open, where they say something
    /// new.
    pub(super) fn read_works(&self, seat: &mut Seat) {
        let facts = self.follower.board.facts();
        let stage = &seat.stage;
        seat.cards.retain(|id, _| stage.session(id).is_some());
        for (id, card) in &mut seat.cards {
            if stage.unfold(id).is_none() {
                // What was opened in it is forgotten, but not what was answered.
                card.shows_earlier = false;
                card.given = None;
                card.is_due = true;
            }
        }
        for id in stage.unfolded() {
            let card = match seat.cards.entry(id.to_owned()) {
                Entry::Occupied(card) => card.into_mut(),
                Entry::Vacant(place) => place.insert(Card::new()),
            };
            if let Some(talk) = facts.talks.get(id) {
                card.read(&talk.shown);
            }
        }
    }

    /// Has the map say how something went that was done with a session. Returns
    /// why it didn't work.
    async fn tell_of(
        &self,
        name: &str,
        outcome: JoinHandle<Result<(), CommandError>>,
    ) -> Option<String> {
        let why = match outcome.await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(error) => Some(error.to_string()),
        };
        let says = match &why {
            None => format!("{name}: done"),
            Some(why) => {
                tracing::warn!(why, "couldn't {name} a session");
                format!("{name} did not work")
            }
        };
        self.with_stage(|stage| stage.say(says));
        why
    }

    /// Changes something that shows on a card.
    fn change(&self, id: &str, change: impl FnOnce(&mut Card)) {
        let mut seat = self.seat();
        if let Some(card) = seat.cards.get_mut(id) {
            change(card);
            card.is_due = true;
            seat.stage.redraw();
        }
    }

    fn with_form(&self, id: &str, request: &str, change: impl FnOnce(&mut Form)) {
        self.change(id, |card| {
            let form = card.told.form.as_mut();
            if let Some(form) = form.filter(|form| form.id() == request) {
                change(form);
            }
        });
    }

    /// Answers a permission as [`permit`](Self::permit) does. Says which tool
    /// it was for.
    pub(super) fn permitted(
        &self,
        id: &str,
        request: &str,
        allow: bool,
        always: bool,
    ) -> Option<String> {
        let facts = self.follower.board.facts();
        let vm = &facts.talks.get(id)?.vm;
        let chat = vm.transcript().snapshot();
        let asked = chat.permission.as_ref();
        let asked = asked.filter(|asked| asked.id == request)?;
        vm.answer_permission(request, allow, always, None);
        Some(asked.tool_name.clone())
    }

    /// Answers the questions `request` that a card shows, or skips them.
    fn answer(&self, seat: &Seat, id: &str, request: &str, answers: Option<Vec<Answer>>) {
        let facts = self.follower.board.facts();
        let Some((talk, card)) = facts.talks.get(id).zip(seat.cards.get(id)) else {
            return;
        };
        let form = card.told.asked(&talk.vm.transcript().snapshot());
        if form.is_some_and(|form| form.id() == request) {
            talk.vm.answer_questions(request, answers);
        }
    }

    // ── From the keyboard ──

    /// Answers the permission that the selected session waits for: by what its
    /// open card shows, or the bar on the composer, which both may be a moment
    /// behind.
    pub(super) fn permit_selected(&self, seat: &mut Seat, allow: bool, always: bool) {
        let Some(id) = seat.selected() else {
            return;
        };
        let request = if seat.stage.is_open(&id) {
            let card = seat.cards.get(&id);
            card.and_then(|card| card.told.permission())
        } else {
            let chat = seat.told_below(&id);
            let request = chat.and_then(|chat| chat.permission.as_ref());
            request.map(|request| &*request.id)
        };
        let tool = request.and_then(|request| self.permitted(&id, request, allow, always));
        if let Some(tool) = tool {
            seat.stage.say(permitted(&tool, allow, always));
            seat.answered = Some(id);
        }
    }

    /// What the selected session asks, by what its open card shows or the bar on
    /// the composer, if that is still so.
    fn asked_here(&self, seat: &Seat) -> Option<Asked> {
        let id = seat.selected()?;
        let chat = self.chat_of(&id)?.transcript().snapshot();
        if seat.stage.is_open(&id) {
            let form = seat.cards.get(&id)?.told.asked(&chat)?.clone();
            return Some(Asked {
                id,
                request: form.request().clone(),
                form: Some(form),
            });
        }
        let shown = seat.told_below(&id)?.questions.as_ref()?;
        let request = chat.questions.filter(|asked| asked.id == shown.id)?;
        Some(Asked {
            id,
            request: QuestionRequest::clone(&request),
            form: None,
        })
    }

    /// Picks an answer of the selected card by its number. It isn't sent yet.
    /// False when the card doesn't ask for just one.
    pub(super) fn pick_answer(&self, seat: &mut Seat, number: usize) -> bool {
        let Some(asked) = self.asked_here(seat) else {
            return false;
        };
        let Some(question) = one_choice(&asked.request) else {
            return false;
        };
        let option = number
            .checked_sub(1)
            .and_then(|at| question.options.get(at));
        if let Some(option) = option.map(|option| option.label.clone()) {
            self.pick_here(seat, &option);
        }
        true
    }

    /// Picks an answer to what the selected session asks. It isn't sent yet.
    pub(super) fn pick_here(&self, seat: &mut Seat, option: &str) {
        let Some(asked) = self.asked_here(seat) else {
            return;
        };
        if asked.form.is_some() {
            if let Some(card) = seat.cards.get_mut(&asked.id) {
                if let Some(form) = &mut card.told.form {
                    form.pick(0, option);
                }
                card.is_due = true;
            }
        }
        seat.keyed = Some(Keyed {
            session: asked.id,
            request: asked.request.id,
            option: option.to_owned(),
        });
        seat.stage.redraw();
    }

    /// The answer that is picked and not sent yet, while its question is the one
    /// that shows: another card may be selected by now, another question have
    /// come, or another answer been pressed.
    pub(super) fn picked_answer(&self, seat: &Seat) -> Option<String> {
        let keyed = seat.keyed.as_ref()?;
        let asked = self.asked_here(seat)?;
        asked.question(keyed).map(|_| keyed.option.clone())
    }

    /// Sends the answer that was picked by its number. False when none was.
    pub(super) fn send_picked(&self, seat: &mut Seat) -> bool {
        let Some(keyed) = seat.keyed.take() else {
            return false;
        };
        let asked = self.asked_here(seat);
        let answer = asked.as_ref().and_then(|asked| {
            let question = asked.question(&keyed)?;
            Some(choice(question, &keyed.option))
        });
        let Some((answer, chat)) = answer.zip(self.chat_of(&keyed.session)) else {
            return false;
        };
        // A closed card has no form to send.
        chat.answer_questions(&keyed.request, Some(vec![answer]));
        seat.stage.say(answered(&keyed.option));
        seat.answered = Some(keyed.session);
        true
    }
}

/// What the selected session asks.
struct Asked {
    id: String,
    request: QuestionRequest,
    /// The answers in its card, if that is open.
    form: Option<Form>,
}

impl Asked {
    /// The question that `keyed` answers.
    fn question(&self, keyed: &Keyed) -> Option<&Question> {
        keyed.question(&self.id, &self.request, self.form.as_ref())
    }
}

impl Seat {
    /// Has every open card say what there is to say by now.
    pub(super) fn work_is_due(&mut self) {
        for card in self.cards.values_mut() {
            card.is_due = true;
        }
    }

    /// What the open cards in sight say that Swift doesn't know yet.
    pub(super) fn new_works(&mut self, camera: super::Camera, now: f64) -> Vec<FleetWork> {
        let stage = &self.stage;
        let clock = unix_now();
        let mut new = Vec::new();
        for (id, card) in &mut self.cards {
            let is_seen = || stage.drawn(&Node::Card(id.clone()), camera, now).is_some();
            if !card.is_due || stage.unfold(id).is_none() || !is_seen() {
                continue;
            }
            card.is_due = false;
            let created_at = stage.session(id).map(|session| &*session.created_at);
            let state: NodeState = stage.state_of(id);
            let work = FleetWork::of(
                id,
                &card.told,
                state,
                created_at.unwrap_or_default(),
                card.shows_earlier,
                clock,
            );
            if card.given.as_ref() != Some(&work) {
                card.given = Some(work.clone());
                new.push(work);
            }
        }
        new
    }
}
