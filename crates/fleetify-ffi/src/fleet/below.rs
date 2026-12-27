//! What stands under the map: the bar on the composer, about who a message goes
//! to, and what is done from there.

use std::sync::Arc;
use std::time::Instant;

use fleetify_client::protocol::Session;
use fleetify_desktop::system::on_the_clock;
use fleetify_viewmodel::chat::{ChatTranscriptVm, LiveTone, Outgoing, Transcript};
use fleetify_viewmodel::fleet::bar::{Bar, BarAct, BarDeed, BarLook, Head, Who};
use fleetify_viewmodel::fleet::control::{context_bar, About, ActLook, Tone};
use fleetify_viewmodel::fleet::talk::{self, Selected, Talk};
use fleetify_viewmodel::fleet::text::model_name;
use fleetify_viewmodel::fleet::turn::Target;
use fleetify_viewmodel::fleet::{branch, folder};
use fleetify_viewmodel::usage::Usage;

use super::following::Facts;
use super::state::{counted, FleetKey, FleetStanding};
use super::top::{FleetKeyRow, FleetLevel};
use super::{unix_now, FleetMap, Seat, Stage};
use crate::composer::sending::Unsent;

/// The bar on the composer. Without a head there are only the keys.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetBar {
    pub head: Option<FleetBarHead>,
    /// What the agent asks, and the buttons that answer it.
    pub ask: Option<String>,
    pub answers: Vec<FleetBarAct>,
    pub acts: Vec<FleetBarAct>,
    /// The keys that do something now.
    pub keys: Vec<FleetKeyRow>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetBarHead {
    pub who: FleetBarWho,
    pub title: String,
    /// What stands after the title.
    pub sub: Option<String>,
    /// What is known of the session, if it is about one.
    pub facts: Option<FleetBarFacts>,
}

/// Who the bar is about.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FleetBarWho {
    /// Fleet itself, or all that work: this many.
    Fleet { all: Option<u32> },
    /// The cards that are picked.
    Picks,
    /// The selected session.
    Session { id: String, standing: FleetStanding },
}

/// What is known of a session, for the line after its name.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetBarFacts {
    /// The program that runs it.
    pub tool: String,
    /// The branch it was made with.
    pub branch: Option<String>,
    /// Where git can say what changed.
    pub folder: Option<String>,
    /// "3 files", once it changed some.
    pub files: Option<String>,
    /// The name of its model.
    pub model: Option<String>,
    /// What it does at the moment.
    pub live: Option<FleetBarLive>,
    /// How much of a plan it used.
    pub used: Option<FleetBarUse>,
    /// How full its context is.
    pub context: Option<FleetBarContext>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetBarLive {
    pub text: String,
    pub level: FleetLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetBarUse {
    pub text: String,
    pub hint: String,
    pub level: FleetLevel,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetBarContext {
    /// The part of it that is used.
    pub part: f64,
    pub text: String,
    pub hint: Option<String>,
    pub level: FleetLevel,
}

/// A button of the bar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetBarAct {
    pub label: String,
    /// The key that does the same.
    pub key: Option<String>,
    pub hint: String,
    pub look: FleetBarLook,
    pub does: FleetBarDeed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetBarLook {
    Plain,
    Primary,
    Danger,
    /// Filled a little.
    Tint,
}

/// What a button of the bar does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetBarDeed {
    /// The window opens the page for a new session.
    New,
    WriteToAll,
    /// It stops every agent. The first press only has it ask.
    StopAll,
    OpenPicks,
    ClosePicks,
    ShowPicks,
    StopPicks,
    Allow {
        always: bool,
    },
    Deny,
    OpenCard,
    Pick {
        option: String,
    },
    Send,
    Dive,
    Stop,
}

impl From<BarDeed> for FleetBarDeed {
    fn from(deed: BarDeed) -> Self {
        match deed {
            BarDeed::New => Self::New,
            BarDeed::WriteToAll => Self::WriteToAll,
            BarDeed::StopAll => Self::StopAll,
            BarDeed::OpenPicks => Self::OpenPicks,
            BarDeed::ClosePicks => Self::ClosePicks,
            BarDeed::ShowPicks => Self::ShowPicks,
            BarDeed::StopPicks => Self::StopPicks,
            BarDeed::Allow { always } => Self::Allow { always },
            BarDeed::Deny => Self::Deny,
            BarDeed::OpenCard => Self::OpenCard,
            BarDeed::Pick(option) => Self::Pick { option },
            BarDeed::Send => Self::Send,
            BarDeed::Dive => Self::Dive,
            BarDeed::Stop => Self::Stop,
        }
    }
}

impl From<BarAct> for FleetBarAct {
    fn from(act: BarAct) -> Self {
        Self {
            hint: act.title(),
            label: act.label,
            key: act.key,
            look: match act.look {
                BarLook::Tint => FleetBarLook::Tint,
                BarLook::Usual(ActLook::Plain) => FleetBarLook::Plain,
                BarLook::Usual(ActLook::Primary) => FleetBarLook::Primary,
                BarLook::Usual(ActLook::Danger) => FleetBarLook::Danger,
            },
            does: act.does.into(),
        }
    }
}

impl FleetBarFacts {
    fn of(session: &Session, about: &About, chat: &Transcript, usage: &Usage) -> Self {
        let model = session.model_name.as_deref().unwrap_or_default();
        let used = usage.use_of(session, unix_now(), &on_the_clock);
        Self {
            tool: session.tool.clone(),
            branch: branch(session).map(str::to_owned),
            folder: folder(session).map(str::to_owned),
            files: (about.files > 0).then(|| {
                let s = if about.files == 1 { "" } else { "s" };
                format!("{} file{s}", about.files)
            }),
            model: (!model.is_empty()).then(|| model_name(model)),
            live: chat.live.as_ref().map(|live| FleetBarLive {
                text: live.text.clone(),
                level: match live.tone {
                    LiveTone::Info => FleetLevel::Enough,
                    LiveTone::Warning => FleetLevel::Low,
                    LiveTone::Error => FleetLevel::Out,
                },
            }),
            used: used.map(|used| FleetBarUse {
                text: used.text,
                hint: used.title,
                level: used.status.into(),
            }),
            context: chat
                .context
                .and_then(context_bar)
                .map(|context| FleetBarContext {
                    part: f64::from(context.share) / 100.0,
                    text: context.value,
                    hint: context.title,
                    level: match context.tone {
                        Tone::Plain | Tone::Active => FleetLevel::Enough,
                        Tone::Warning => FleetLevel::Low,
                        Tone::Bad => FleetLevel::Out,
                    },
                }),
        }
    }
}

/// Who a message goes to, as the composer has to know it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Aim {
    /// `None` when that is Fleet itself.
    pub target: Option<Target>,
    pub is_hub_selected: bool,
}

/// What the map keeps of what stands under it.
#[derive(Default)]
pub(super) struct Below {
    talk: Talk,
    /// The selected session: its chat as the bar knows it, and what that says.
    selected: Option<(String, Arc<Transcript>, About)>,
    /// It may show something else.
    is_due: bool,
    /// Whether it asked if every agent is to be stopped.
    confirms: bool,
    /// What the composer was told.
    aim: Aim,
    /// What Swift was told.
    given: Option<FleetBar>,
}

impl Below {
    pub fn is_due(&mut self) {
        self.is_due = true;
    }

    /// The chat that the bar is about, as it was when that was made.
    fn shown(&self, id: &str) -> Option<&Arc<Transcript>> {
        let selected = self.selected.as_ref();
        let (_, chat, _) = selected.filter(|(of, ..)| of == id)?;
        Some(chat)
    }

    /// Reads the chat of the session that is selected now.
    fn read(&mut self, stage: &Stage, facts: &Facts) {
        let id = stage.selection.session();
        let Some((id, talk)) = id.and_then(|id| Some((id, facts.talks.get(id)?))) else {
            self.selected = None;
            return;
        };
        let is_known = self
            .shown(id)
            .is_some_and(|chat| Arc::ptr_eq(chat, &talk.shown));
        if !is_known {
            let about = About::of(&talk.shown);
            self.selected = Some((id.to_owned(), talk.shown.clone(), about));
        }
    }

    fn bar(&self, stage: &Stage, usage: &Usage, answer: Option<&str>) -> Option<FleetBar> {
        // The control centre says then what is found.
        let has_some = self.talk.has_spoken || !stage.sessions().is_empty();
        if stage.is_searched() || !has_some {
            return None;
        }
        let selected = self.selected.as_ref();
        let known = selected.map(|(_, _, about)| Selected { about, answer });
        let bar = self.talk.bar(stage, known, false, Instant::now())?;
        let Bar {
            head,
            ask,
            answers,
            acts,
            keys,
        } = bar;
        let head = head.and_then(|Head { who, title, sub }| {
            let mut facts = None;
            let who = match who {
                Who::Fleet { all } => FleetBarWho::Fleet {
                    all: all.map(counted),
                },
                Who::Picks => FleetBarWho::Picks,
                Who::Session(state) => {
                    let (id, chat, about) = selected?;
                    let session = stage.session(id)?;
                    facts = Some(FleetBarFacts::of(session, about, chat, usage));
                    FleetBarWho::Session {
                        id: id.clone(),
                        standing: state.into(),
                    }
                }
            };
            Some(FleetBarHead {
                who,
                title,
                sub,
                facts,
            })
        });
        Some(FleetBar {
            head,
            ask,
            answers: answers.into_iter().map(Into::into).collect(),
            acts: acts.into_iter().map(Into::into).collect(),
            keys: keys
                .into_iter()
                .map(|(keys, does)| FleetKeyRow {
                    keys: keys.into_owned(),
                    does: does.into_owned(),
                })
                .collect(),
        })
    }
}

/// The bar, where that is something new.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetBelow {
    /// `None` while there is none.
    pub bar: Option<FleetBar>,
}

#[uniffi::export]
impl FleetMap {
    // ── What stands under it ──

    /// The composer covers this much of the map's end, px.
    pub fn set_covered(&self, covered: f64) {
        self.with_stage(|stage| stage.set_covered(covered));
    }

    /// A button of the bar was pressed. It says as a key does what is left to
    /// the window. `again` when that is the later click of a double one, which
    /// confirms nothing.
    pub fn carry_bar(&self, deed: FleetBarDeed, again: bool) -> FleetKey {
        let mut seat = self.seat();
        let seat = &mut *seat;
        seat.below.is_due = true;
        let now = Instant::now();
        match deed {
            FleetBarDeed::New => return FleetKey::Starts,
            FleetBarDeed::WriteToAll => {
                seat.below.talk.write_to_all(&mut seat.stage);
                return FleetKey::Writes;
            }
            FleetBarDeed::StopAll => {
                let is_slip = again && seat.below.talk.confirms_stop(now);
                if !is_slip && seat.below.talk.press_stop(now) {
                    self.stop_all(seat);
                }
            }
            FleetBarDeed::OpenPicks => turn_picks(&mut seat.stage, true),
            FleetBarDeed::ClosePicks => turn_picks(&mut seat.stage, false),
            FleetBarDeed::ShowPicks => {
                let picks = talk::picks(&seat.stage);
                let now = seat.stage.now();
                seat.stage.map.fit_sessions(&picks, now);
                seat.stage.wake();
            }
            FleetBarDeed::StopPicks => {
                let picks = talk::picks(&seat.stage);
                self.stop_these(seat, &picks);
            }
            FleetBarDeed::Allow { always } => self.permit_selected(seat, true, always),
            FleetBarDeed::Deny => self.permit_selected(seat, false, false),
            FleetBarDeed::OpenCard => {
                if let Some(id) = seat.selected() {
                    seat.stage.toggle(&id);
                }
            }
            FleetBarDeed::Pick { option } => self.pick_here(seat, &option),
            FleetBarDeed::Send => {
                self.send_picked(seat);
            }
            FleetBarDeed::Dive => return seat.opens(),
            FleetBarDeed::Stop => {
                if let Some(id) = seat.selected() {
                    self.stop_these(seat, &[id]);
                }
            }
        }
        FleetKey::Used
    }

    /// Lets go of who the bar is about: messages go to Fleet again.
    pub fn talk_to_fleet_again(&self) {
        self.with_stage(talk::let_go);
    }

    /// Selects a session for the composer to write to it.
    pub fn reply_to(&self, session_id: String) {
        let seat = &mut *self.seat();
        seat.below.talk.reply_to(&mut seat.stage, &session_id);
    }

    /// Has the composer write to every agent that works, or to Fleet again.
    pub fn write_to_all(&self) {
        let seat = &mut *self.seat();
        seat.below.talk.write_to_all(&mut seat.stage);
    }
}

fn turn_picks(stage: &mut Stage, opens: bool) {
    let picks = talk::picks(stage);
    stage.turn_all(picks.iter().map(String::as_str), opens);
}

impl FleetMap {
    /// The bar as it is now, if that is something new. `redraws` when anything
    /// on the map changed.
    pub(super) fn below(&self, seat: &mut Seat, redraws: bool) -> Option<FleetBelow> {
        let confirms = seat.below.talk.confirms_stop(Instant::now());
        let is_other = seat.below.confirms != confirms;
        seat.below.confirms = confirms;
        if !(std::mem::take(&mut seat.below.is_due) || redraws || is_other) {
            return None;
        }
        let usage = {
            let facts = self.follower.board.facts();
            seat.below.read(&seat.stage, &facts);
            facts.usage.clone()
        };
        let aim = Aim {
            target: seat.below.talk.target(&seat.stage),
            is_hub_selected: talk::is_hub_selected(&seat.stage),
        };
        if seat.below.aim != aim {
            seat.below.aim = aim;
            self.own.tell();
        }
        let answer = self.picked_answer(seat);
        let bar = seat.below.bar(&seat.stage, &usage, answer.as_deref());
        if seat.below.given == bar {
            return None;
        }
        seat.below.given.clone_from(&bar);
        Some(FleetBelow { bar })
    }

    // ── For the composer ──

    /// Who a message goes to by now.
    pub(crate) fn aim(&self) -> Aim {
        let seat = self.seat();
        Aim {
            target: seat.below.talk.target(&seat.stage),
            is_hub_selected: talk::is_hub_selected(&seat.stage),
        }
    }

    /// Notes whether anything was said in Fleet's own chat. True when that is
    /// new.
    pub(crate) fn set_spoken(&self, has_spoken: bool) -> bool {
        let below = &mut self.seat().below;
        let is_new = below.talk.has_spoken != has_spoken;
        below.talk.has_spoken = has_spoken;
        below.is_due |= is_new;
        is_new
    }

    /// The chat of a session on the map.
    pub(crate) fn chat_of(&self, id: &str) -> Option<ChatTranscriptVm> {
        let facts = self.follower.board.facts();
        facts.talks.get(id).map(|talk| talk.vm.clone())
    }

    /// Starts Fleet's own session with its first message. `Own::can_start` says
    /// whether it can.
    pub(crate) fn start_fleet(self: &Arc<Self>, message: Outgoing, unsent: Unsent) {
        let (map, own) = (Arc::downgrade(self), self.own.clone());
        let told = message.clone();
        let then = move || own.tell_everyone(&told, map.upgrade().as_deref());
        self.own.start(message, unsent, then);
    }

    /// Sends a message to a session. False when it isn't on the map.
    pub(crate) fn send_to(&self, id: &str, message: Outgoing) -> bool {
        let chat = self.chat_of(id);
        if let Some(chat) = &chat {
            chat.send(message);
        }
        chat.is_some()
    }
}

impl Seat {
    pub(super) fn selected(&self) -> Option<String> {
        self.stage.selection.session().map(str::to_owned)
    }

    /// The chat of a session as the user knows it from the bar.
    pub(super) fn told_below(&self, id: &str) -> Option<&Arc<Transcript>> {
        self.below.shown(id)
    }

    /// Goes to Fleet's own chat, or starts one.
    pub(super) fn talk_to_fleet(&self) -> FleetKey {
        if self.below.talk.has_spoken {
            FleetKey::Talks
        } else {
            FleetKey::Writes
        }
    }

    /// Selects the session that is selected for the composer to write to it.
    pub(super) fn reply_here(&mut self) -> FleetKey {
        let Some(id) = self.selected() else {
            return FleetKey::Used;
        };
        self.below.talk.reply_to(&mut self.stage, &id);
        FleetKey::Writes
    }
}
