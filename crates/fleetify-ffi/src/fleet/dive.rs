//! What stands in front of the map: the page of an agent or Fleet's own
//! conversation, which the user dives into, or Fleet's chat in the map's place.

use fleetify_client::protocol::Session;
use fleetify_viewmodel::chat::asking::one_choice;
use fleetify_viewmodel::fleet::answer::permitted;
use fleetify_viewmodel::fleet::cockpit::{self, bits, word, Bit, WORKSPACE_HINT};
use fleetify_viewmodel::fleet::dive::{Does, Front, Inside, Look};
use fleetify_viewmodel::usage::Usage;

use super::below::{FleetBarFacts, Read};
use super::state::{FleetKey, FleetPoint, FleetStanding};
use super::{FleetMap, Seat, Stage};

/// Whose page is in front of the map.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetInside {
    Fleet,
    Agent { session_id: String },
}

impl From<&Inside> for FleetInside {
    fn from(inside: &Inside) -> Self {
        match inside {
            Inside::Fleet => Self::Fleet,
            Inside::Agent(id) => Self::Agent {
                session_id: id.clone(),
            },
        }
    }
}

impl From<FleetInside> for Inside {
    fn from(inside: FleetInside) -> Self {
        match inside {
            FleetInside::Fleet => Self::Fleet,
            FleetInside::Agent { session_id } => Self::Agent(session_id),
        }
    }
}

/// What stands in front of the map, but for how far it is on its way.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct FleetFront {
    /// Whose page is there, also on its way out.
    pub inside: Option<FleetInside>,
    /// The user is in there, and not on the way out.
    pub is_dived: bool,
    /// The page is where it belongs, and can be built.
    pub has_landed: bool,
    pub is_map_seen: bool,
    /// What the page of an agent says besides its chat.
    pub agent: Option<FleetAgent>,
}

/// An agent, as its page in front of the map tells of it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetAgent {
    pub title: String,
    pub standing: FleetStanding,
    /// How it stands, in words, and what its run amounts to.
    pub word: String,
    pub bits: Vec<FleetRunBit>,
    /// What is said of all that while the pointer rests there.
    pub hint: String,
    pub is_working: bool,
    pub is_pinned: bool,
    pub facts: FleetBarFacts,
}

/// Something that a run amounts to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetRunBit {
    pub text: String,
    pub is_failed: bool,
}

impl From<Bit> for FleetRunBit {
    fn from(Bit { text, is_failed }: Bit) -> Self {
        Self { text, is_failed }
    }
}

/// What stands after Fleet's name over its own conversation.
#[uniffi::export]
pub fn fleet_says(is_running: bool) -> String {
    cockpit::fleet_says(is_running).to_owned()
}

/// How things look at one moment of a dive.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetLook {
    /// How much larger the map is, around this point of its view.
    pub scale: f64,
    pub at: FleetPoint,
    /// How much of each shows.
    pub map: f64,
    pub page: f64,
    /// How large the page is.
    pub size: f64,
    /// What is on the page, besides how much of the page shows.
    pub content: f64,
    /// The composer that is under the map.
    pub composer: f64,
}

/// What the map keeps of what stands in front of it.
#[derive(Default)]
pub(super) struct Fore {
    pub front: Front,
    /// What Swift was told may be out of date.
    pub is_due: bool,
    /// The agent that the user is inside of.
    read: Read,
    /// What Swift was told.
    given: FleetFront,
}

#[uniffi::export]
impl FleetMap {
    /// Dives into an agent or into Fleet's conversation. The map has to be given
    /// frames then.
    pub fn dive(&self, inside: FleetInside) {
        self.seat().dive(inside.into());
    }

    /// Goes back to the map. False when the user is there.
    pub fn surface(&self) -> bool {
        self.seat().surface()
    }

    /// Fleet's own chat takes the map's place, or gives it back.
    pub fn set_talking(&self, talks: bool) {
        let seat = &mut *self.seat();
        seat.fore.front.set_talking(&mut seat.stage, talks);
    }

    /// How far the user is in or out.
    pub fn dive_look(&self) -> FleetLook {
        let seat = self.seat();
        let front = &seat.fore.front;
        let Look {
            scale,
            map,
            page,
            size,
            content,
            composer,
        } = front.look(seat.stage.now());
        FleetLook {
            scale,
            at: front.zooms_at().unwrap_or_default().into(),
            map: f64::from(map),
            page: f64::from(page),
            size,
            content: f64::from(content),
            composer: f64::from(composer),
        }
    }
}

impl FleetMap {
    /// What stands in front of the map, if that is something new. `redraws` when
    /// anything on the map changed.
    pub(super) fn fore(&self, seat: &mut Seat, redraws: bool) -> Option<FleetFront> {
        let Seat { stage, fore, .. } = seat;
        if !(std::mem::take(&mut fore.is_due) || redraws) {
            return None;
        }
        let front = &fore.front;
        let agent = front.inside().and_then(Inside::agent);
        let usage = {
            let facts = self.follower.board.facts();
            fore.read.read(agent, &facts);
            agent.is_some().then(|| facts.usage.clone())
        };
        let agent = agent.zip(usage).and_then(|(id, usage)| {
            let session = stage.session(id)?;
            Some(fore.read.agent(stage, session, &usage))
        });
        let now = FleetFront {
            inside: front.inside().map(Into::into),
            is_dived: front.dived().is_some(),
            has_landed: front.has_landed(),
            is_map_seen: front.is_map_seen(),
            agent,
        };
        if fore.given == now {
            return None;
        }
        fore.given.clone_from(&now);
        Some(now)
    }

    /// A key was pressed while the user is inside of an agent or of Fleet.
    pub(super) fn key_inside(
        &self,
        seat: &mut Seat,
        typed: &str,
        name: &str,
        repeats: bool,
    ) -> FleetKey {
        let Fore { front, read, .. } = &mut seat.fore;
        let asked = front.dived().and_then(Inside::agent);
        let asked = asked.and_then(|id| read.chat(id)?.questions.as_ref());
        let asks = asked.is_some_and(|request| one_choice(request).is_some());
        match front.key(&mut seat.stage, typed, name, repeats, asks) {
            Does::Nothing => FleetKey::Unused,
            Does::Done => FleetKey::Used,
            Does::Finds => FleetKey::Finds,
            Does::Workspace => FleetKey::Works,
            Does::Writes => FleetKey::Writes,
            Does::Answers { id, allows } => {
                // By what its page shows, which may be a moment behind.
                let request = seat.fore.read.chat(&id);
                let request = request.and_then(|chat| chat.permission.as_ref());
                let request = request.map(|request| request.id.clone());
                let tool = request.and_then(|of| self.permitted(&id, &of, allows, false));
                if let Some(tool) = tool {
                    seat.stage.say(permitted(&tool, allows, false));
                    seat.answered = Some(id);
                }
                FleetKey::Used
            }
        }
    }
}

impl Seat {
    pub(super) fn dive(&mut self, inside: Inside) {
        self.fore.front.dive(&mut self.stage, inside);
    }

    /// Dives into the selected session.
    pub(super) fn dive_selected(&mut self) {
        if let Some(id) = self.selected() {
            self.dive(Inside::Agent(id));
        }
    }

    pub(super) fn surface(&mut self) -> bool {
        self.fore.front.surface(&mut self.stage)
    }

    pub(super) fn is_dived(&self) -> bool {
        self.fore.front.dived().is_some()
    }
}

impl Read {
    /// What the page of `session` says. This has read its chat, or that isn't
    /// known yet.
    fn agent(&self, stage: &Stage, session: &Session, usage: &Usage) -> FleetAgent {
        let id = &session.id;
        let state = stage.state_of(id);
        let about = self.about(id);
        FleetAgent {
            title: stage.title_of(id).to_owned(),
            standing: state.into(),
            word: word(state).to_owned(),
            bits: about.map_or_else(Vec::new, |about| {
                bits(about).into_iter().map(Into::into).collect()
            }),
            hint: WORKSPACE_HINT.to_owned(),
            is_working: stage.works(id),
            is_pinned: session.pinned,
            facts: FleetBarFacts::of(session, about, self.chat(id).map(|chat| &**chat), usage),
        }
    }
}
