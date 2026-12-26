//! What stands over the map: the island at its top, the activity feed and the
//! sheet of keys.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use fleetify_client::protocol::WindowStatus;
use fleetify_desktop::system::on_the_clock;
use fleetify_viewmodel::chat::Transcript;
use fleetify_viewmodel::fleet::feed::{ago, feed, unread, Entry, EntryKind, Source, Trail};
use fleetify_viewmodel::fleet::island::{Counts, Fact, Mark};
use fleetify_viewmodel::fleet::keys;
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::passing::{Glance, Island};
use fleetify_viewmodel::usage::Usage;

use super::following::Facts;
use super::state::{counted, FleetStanding};
use super::{unix_now, FleetMap, Seat, Stage};

/// What searches, as macOS writes it.
const FIND: &str = "⌘K";

/// The island and what opens beside it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetTop {
    pub island: FleetIsland,
    /// The lines of the activity feed, newest first, while it is open.
    pub feed: Option<Vec<FleetFeedLine>>,
    /// The sheet of keys, while it is open.
    pub keys: Option<Vec<FleetKeyRow>>,
}

/// The island while it is closed.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetIsland {
    pub rings: FleetRings,
    /// How many agents run, or how many there are.
    pub headline: String,
    /// Lets only those that run stay. `None` while none does.
    pub running: Option<FleetFilter>,
    /// The line under it, where nothing asks for the user.
    pub quiet: String,
    /// What asks for the user, in place of that.
    pub urgent: Vec<FleetFilter>,
    /// All of it, in words.
    pub whole: String,
    pub fact: Option<FleetFact>,
    /// The fact before it, while that goes.
    pub outgoing: Option<FleetFact>,
    /// The letters of the fact's value.
    pub letters: Vec<FleetLetter>,
    /// Another number whenever letters roll in anew.
    pub rolls: u32,
    /// Another number for each row, which fades in.
    pub rows: u32,
    pub note: Option<FleetPassing>,
    pub unread: Option<FleetUnread>,
    /// `None` while no agent runs.
    pub stop: Option<FleetStopAll>,
    /// What the button that searches says of itself.
    pub finds: String,
    /// The user holds the camera, so it doesn't follow the work.
    pub is_steered: bool,
    /// Fleetify's mark breathes in the rings.
    pub breathes: bool,
}

/// The parts of the ring: how many run, wait for the user and failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, uniffi::Record)]
pub struct FleetRings {
    pub running: f64,
    pub waiting: f64,
    pub failed: f64,
}

impl FleetRings {
    fn of(counts: Counts) -> Self {
        let all = counts.all().max(1) as f64;
        Self {
            running: counts.working as f64 / all,
            waiting: counts.needs as f64 / all,
            failed: counts.failed as f64 / all,
        }
    }
}

/// Words to press that let only the sessions in a state stay.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetFilter {
    pub standing: FleetStanding,
    pub text: String,
    pub hint: String,
    pub is_on: bool,
}

impl FleetFilter {
    fn of(state: NodeState, text: String, shows: &str, on: Option<NodeState>) -> Self {
        let is_on = on == Some(state);
        let hint = if is_on { "Show every agent" } else { shows };
        Self {
            standing: state.into(),
            text,
            hint: hint.to_owned(),
            is_on,
        }
    }
}

/// Something the user should know now.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetFact {
    /// A fact that only changed its number keeps this.
    pub key: String,
    pub mark: FleetFactMark,
    pub value: String,
    pub label: String,
    pub is_urgent: bool,
}

impl From<&Fact> for FleetFact {
    fn from(fact: &Fact) -> Self {
        Self {
            key: fact.key.clone(),
            mark: fact.mark.into(),
            value: fact.value.clone(),
            label: fact.label.clone(),
            is_urgent: fact.is_urgent,
        }
    }
}

/// The small mark beside a fact.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum FleetFactMark {
    /// A part of a circle, and how close to its end that is.
    Share {
        part: f64,
        level: FleetLevel,
    },
    Retry,
    Wait,
    Run,
    Done,
}

impl From<Mark> for FleetFactMark {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::Share(percent, status) => Self::Share {
                part: f64::from(percent) / 100.0,
                level: status.into(),
            },
            Mark::Retry => Self::Retry,
            Mark::Wait => Self::Wait,
            Mark::Run => Self::Run,
            Mark::Done => Self::Done,
        }
    }
}

/// How much is left of something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetLevel {
    Enough,
    Low,
    Out,
}

impl From<WindowStatus> for FleetLevel {
    fn from(status: WindowStatus) -> Self {
        match status {
            WindowStatus::Ok => Self::Enough,
            WindowStatus::Warning => Self::Low,
            WindowStatus::Limited => Self::Out,
        }
    }
}

/// A letter of a fact's value.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetLetter {
    pub text: String,
    /// It is a digit that is new in its place, and rolls in.
    pub rolls: bool,
}

/// What passes through the island for a moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPassing {
    pub text: String,
    pub is_trouble: bool,
}

/// How much came to the feed since the user last looked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetUnread {
    pub count: String,
    pub hint: String,
}

/// The button that stops every agent.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetStopAll {
    pub hint: String,
    /// What it asks once it was pressed: the next press does it.
    pub asks: Option<String>,
}

/// What a line of the feed is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetFeedKind {
    Needs,
    Failed,
    Done,
    Step,
    Started,
}

impl From<EntryKind> for FleetFeedKind {
    fn from(kind: EntryKind) -> Self {
        match kind {
            EntryKind::Needs => Self::Needs,
            EntryKind::Failed => Self::Failed,
            EntryKind::Done => Self::Done,
            EntryKind::Step => Self::Step,
            EntryKind::Started => Self::Started,
        }
    }
}

/// A line of the activity feed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetFeedLine {
    pub session_id: String,
    pub kind: FleetFeedKind,
    /// Which agent it is.
    pub title: String,
    pub text: String,
    pub when: String,
}

/// A row of the sheet of keys.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetKeyRow {
    pub keys: String,
    pub does: String,
}

/// What can be done on the map with the pointer, for the foot of that sheet.
#[uniffi::export]
pub fn fleet_pointer_hints() -> String {
    keys::POINTER.to_owned()
}

impl FleetIsland {
    fn of(island: &Island) -> Self {
        let glance = island.glance();
        let (counts, on) = (glance.counts, glance.filter);
        let filter = |state, count: usize, text: String, shows| {
            (count > 0).then(|| FleetFilter::of(state, text, shows, on))
        };
        let needs = filter(
            NodeState::Needs,
            counts.needs,
            counts.needs_you(),
            "Show only the ones that need you",
        );
        let failed = filter(
            NodeState::Failed,
            counts.failed,
            format!("{} failed", counts.failed),
            "Show only the failed ones",
        );
        Self {
            rings: FleetRings::of(counts),
            headline: counts.headline(),
            running: filter(
                NodeState::Working,
                counts.working,
                counts.headline(),
                "Show only the running ones",
            ),
            quiet: counts.quiet_line(),
            urgent: needs.into_iter().chain(failed).collect(),
            whole: counts.whole(),
            fact: island.fact().map(Into::into),
            outgoing: island.outgoing().map(Into::into),
            letters: island
                .letters()
                .map(|(letter, rolls)| FleetLetter {
                    text: letter.to_string(),
                    rolls,
                })
                .collect(),
            rolls: counted(island.rolls()),
            rows: counted(island.rows()),
            note: island.note().map(|note| FleetPassing {
                text: note.text.clone(),
                is_trouble: note.is_trouble,
            }),
            unread: island
                .unread()
                .map(|(count, hint)| FleetUnread { count, hint }),
            stop: island
                .stop()
                .map(|(hint, asks)| FleetStopAll { hint, asks }),
            finds: format!("Search and commands ({FIND})"),
            is_steered: glance.is_steered,
            breathes: island.breathes(),
        }
    }
}

/// What the map keeps of what stands over it.
pub(super) struct Top {
    island: Island,
    /// What happened, newest first.
    feed: Vec<Entry>,
    is_feed_open: bool,
    are_keys_open: bool,
    /// When the user last looked at the feed, in Unix milliseconds.
    looked_at: i64,
    usage: Arc<Usage>,
    talks: HashMap<String, (Arc<Transcript>, Arc<Trail>)>,
    /// The clock that it was worked out for.
    clock: i64,
    /// It may show something new.
    is_due: bool,
    /// What Swift was told.
    given: Option<FleetTop>,
}

impl Top {
    pub fn new() -> Self {
        Self {
            island: Island::default(),
            feed: Vec::new(),
            is_feed_open: false,
            are_keys_open: false,
            looked_at: unix_now(),
            usage: Arc::default(),
            talks: HashMap::new(),
            clock: 0,
            is_due: true,
            given: None,
        }
    }

    /// Takes what is new of the agents. Call it after the map took its sessions.
    pub fn take(&mut self, facts: &Facts, stage: &Stage) {
        self.usage = facts.usage.clone();
        let talks = facts.talks.iter();
        let talks = talks.map(|(id, talk)| (id.clone(), (talk.shown.clone(), talk.trail.clone())));
        self.talks = talks.collect();
        let talks = &self.talks;
        self.feed = feed(stage.map.sessions().iter().map(|of| Source {
            id: &of.id,
            created_at: of.created_at,
            state: of.state,
            trail: talks.get(&of.id).map(|(_, trail)| &**trail),
        }));
        self.is_due = true;
    }

    pub fn say(&mut self, what: String) {
        self.is_due |= self.island.say(what, Instant::now());
    }

    pub fn tick(&mut self) {
        self.is_due |= self.island.tick(Instant::now());
    }

    /// What it shows now, if that is something new.
    pub fn news(&mut self, stage: &Stage) -> Option<FleetTop> {
        let glance = self.island.glance();
        let is_other = glance.filter != stage.filter
            || glance.is_steered != Glance::is_steered(stage)
            || self.clock != stage.clock()
            // What two of the keys do depends on the cards.
            || self.are_keys_open;
        if !std::mem::take(&mut self.is_due) && !is_other {
            return None;
        }
        self.clock = stage.clock();
        let (at, now) = (unix_now(), Instant::now());
        let sessions = stage.sessions().iter().map(|session| &**session);
        let plans = self.usage.plans(sessions, at);
        let talk_of = |id: &str| {
            let (chat, trail) = self.talks.get(id)?;
            Some((&**chat, &**trail))
        };
        let unread = if self.is_feed_open {
            0
        } else {
            unread(&self.feed, self.looked_at)
        };
        let glance = Glance::of(stage, talk_of, &plans, unread, at, &on_the_clock);
        self.island.watch(&plans, at, &on_the_clock, now);
        self.island.look(glance, now);
        let top = FleetTop {
            island: FleetIsland::of(&self.island),
            feed: self.is_feed_open.then(|| self.lines(stage, at)),
            keys: self.are_keys_open.then(|| self.keys(stage)),
        };
        if self.given.as_ref() == Some(&top) {
            return None;
        }
        self.given = Some(top.clone());
        Some(top)
    }

    fn lines(&self, stage: &Stage, now: i64) -> Vec<FleetFeedLine> {
        let lines = self.feed.iter().map(|entry| FleetFeedLine {
            session_id: entry.session.clone(),
            kind: entry.kind.into(),
            title: closed_up(stage.title_of(&entry.session)),
            text: closed_up(&entry.text),
            when: ago(now, entry.at),
        });
        lines.collect()
    }

    /// Those that do something in the macOS app so far.
    fn keys(&self, stage: &Stage) -> Vec<FleetKeyRow> {
        let rows = keys::rows(FIND, stage.has_open_card(), self.is_feed_open);
        let rows = rows.into_iter().filter(|(keys, _)| *keys != keys::REPLY);
        let rows = rows.map(|(keys, does)| FleetKeyRow {
            keys: keys.to_owned(),
            does: if keys == "↵" {
                // It leads to the page of an agent until there is a way into one.
                "Go to the selected agent's page".to_owned()
            } else {
                does.to_owned()
            },
        });
        rows.collect()
    }

    pub fn toggle_feed(&mut self) {
        self.is_feed_open = !self.is_feed_open;
        self.looked_at = unix_now();
        self.is_due = true;
    }

    pub fn toggle_keys(&mut self) {
        self.are_keys_open = !self.are_keys_open;
        self.is_due = true;
    }

    pub fn is_feed_open(&self) -> bool {
        self.is_feed_open
    }

    /// The island shows again, after the control centre.
    pub fn come_back(&mut self) {
        self.island.come_back();
        self.is_due = true;
    }

    /// Closes the sheet of keys. False when it wasn't open.
    pub fn close_keys(&mut self) -> bool {
        let was_open = std::mem::take(&mut self.are_keys_open);
        self.is_due |= was_open;
        was_open
    }
}

/// With one space for several, as HTML shows it.
fn closed_up(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[uniffi::export]
impl FleetMap {
    // ── What stands over it ──

    /// Lets only the sessions in this state stay, or all of them again when
    /// that was so already.
    pub fn filter_by(&self, standing: FleetStanding) {
        let state = standing.into();
        self.with_stage(|stage| {
            let state = Some(state).filter(|state| stage.filter != Some(*state));
            stage.show_only(state);
        });
    }

    pub fn toggle_feed(&self) {
        self.seat().top.toggle_feed();
    }

    pub fn toggle_keys(&self) {
        self.seat().top.toggle_keys();
    }

    /// Goes to a session, whose card may be folded away with its project's
    /// finished ones.
    pub fn go_to_session(&self, session_id: String) {
        self.with_stage(|stage| stage.go_to_session(&session_id));
    }

    /// The button that stops every agent was pressed. The first press only has
    /// it ask.
    pub fn press_stop_all(&self) {
        let mut seat = self.seat();
        seat.top.is_due = true;
        if seat.top.island.press_stop() {
            self.stop_all(&mut seat);
        }
    }

    /// The pointer left that button and those beside it.
    pub fn left_stop_all(&self) {
        let top = &mut self.seat().top;
        top.is_due |= top.island.disarm();
    }
}

impl FleetMap {
    pub(super) fn stop_all(&self, seat: &mut Seat) {
        let working = seat.stage.all_in(NodeState::Working);
        let ids: Vec<_> = working.map(|session| session.id.clone()).collect();
        self.stop_these(seat, &ids);
    }

    /// Stops those of these agents that work.
    pub(super) fn stop_these(&self, seat: &mut Seat, ids: &[String]) {
        let ids = ids.iter().filter(|id| seat.stage.works(id));
        let ids: Vec<_> = ids.cloned().collect();
        for id in &ids {
            self.stop(id.clone());
        }
        seat.stage.say(match ids.len() {
            0 => "Nothing to stop".to_owned(),
            1 => "Stopping 1 agent".to_owned(),
            count => format!("Stopping {count} agents"),
        });
    }
}
