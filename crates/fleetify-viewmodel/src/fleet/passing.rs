//! The island at the top of the map while it is closed: how the fleet stands,
//! the notes that pass through it, and the facts that take turns in it
//! (`fleet-island.tsx`).
//!
//! It has no clock of its own. Whoever shows it calls [`Island::tick`] once
//! what [`Island::due`] names has come, or every so often.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::camera::Base;
use super::feed::Trail;
use super::island::{facts, Agent, Counts, Fact, WindowWatch};
use super::layout::NodeState;
use super::map::CameraMode;
use super::pace::SAID_FOR;
use super::stage::Stage;
use crate::chat::Transcript;
use crate::usage::Plan;

/// How long a note stands in it, and a fact: one that needs care stays longer.
const NOTE_STAYS: Duration = Duration::from_millis(3600);
const FACT_STAYS: Duration = Duration::from_secs(9);
const URGENT_STAYS: Duration = Duration::from_secs(12);
/// How long a fact that goes is still drawn.
const LEAVES: Duration = Duration::from_millis(460);

/// What it shows of the fleet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Glance {
    pub counts: Counts,
    pub facts: Vec<Fact>,
    /// How many lines came to the feed since the user last looked.
    pub unread: usize,
    pub filter: Option<NodeState>,
    /// The user holds the camera, so it doesn't follow the work.
    pub is_steered: bool,
}

impl Glance {
    /// The fleet as `stage` has it at `now`, in Unix milliseconds. `talk_of`
    /// gives the chat of a session, as far as it is read.
    pub fn of<'a, R: Fn(&str, bool) -> f64>(
        stage: &'a Stage<R>,
        talk_of: impl Fn(&str) -> Option<(&'a Transcript, &'a Trail)>,
        plans: &[Plan],
        unread: usize,
        now: i64,
        clock: &dyn Fn(i64) -> String,
    ) -> Self {
        let agents = stage.map.sessions().iter().filter_map(|of| {
            let talk = talk_of(&of.id);
            let (chat, trail) = talk.unzip();
            Some(Agent {
                title: &stage.session(&of.id)?.title,
                state: of.state,
                at: trail
                    .and_then(|trail| trail.last_at)
                    .or(Some(of.created_at)),
                asked_at: trail.and_then(|trail| trail.asked_at),
                live: chat.and_then(|chat| chat.live.as_ref()),
                context: chat.and_then(|chat| chat.context),
            })
        });
        let agents: Vec<_> = agents.collect();
        Self {
            counts: Counts::of(agents.iter().map(|agent| agent.state)),
            facts: facts(&agents, plans, now, clock),
            unread,
            filter: stage.filter,
            is_steered: Self::is_steered(stage),
        }
    }

    /// Whether the user holds the camera of `stage`.
    pub fn is_steered<R: Fn(&str, bool) -> f64>(stage: &Stage<R>) -> bool {
        let is_still = stage.map.camera_mode() == CameraMode::Still;
        stage.map.camera_base() == Base::User && !is_still
    }
}

/// What passes through the island for a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub is_trouble: bool,
}

/// The fact that has its turn.
#[derive(Debug, Clone, Copy)]
struct Turn {
    nth: usize,
    stays: Duration,
    until: Instant,
}

/// See the module's words. What says whether something changed says it of how
/// the island looks.
#[derive(Debug, Default)]
pub struct Island {
    glance: Glance,
    windows: WindowWatch,
    /// What the map said last, and until when that is not news.
    said: Option<(String, Instant)>,
    note: Option<(Note, Instant)>,
    /// The notes that wait for their turn.
    notes: VecDeque<Note>,
    nth: usize,
    turn: Option<Turn>,
    fact: Option<Fact>,
    /// The fact before it, while that goes.
    outgoing: Option<(Fact, Instant)>,
    /// What the value was before it changed, and how often one did.
    rolled: Option<String>,
    rolls: usize,
    /// How many rows were shown, each of which fades in.
    rows: usize,
    /// The next press stops every agent.
    is_armed: bool,
}

impl Island {
    // ── What it is told ──

    /// Takes how the fleet stands now. Whether something changed.
    pub fn look(&mut self, glance: Glance, now: Instant) -> bool {
        if self.glance == glance {
            return false;
        }
        if self.glance.is_steered != glance.is_steered {
            self.rows += 1;
        }
        self.is_armed &= glance.counts.working > 0;
        self.glance = glance;
        self.show_fact(now);
        true
    }

    /// Notes what is new about the plans, at `at` in Unix milliseconds. Whether
    /// something changed.
    pub fn watch(
        &mut self,
        plans: &[Plan],
        at: i64,
        clock: &dyn Fn(i64) -> String,
        now: Instant,
    ) -> bool {
        let mut has_changed = false;
        for news in self.windows.look(plans, at, clock) {
            let note = Note {
                text: news.text,
                is_trouble: news.is_limit,
            };
            has_changed |= self.pass_on(note, now);
        }
        has_changed
    }

    /// Notes what the map says. Said again while it stands, it only stands
    /// longer. Whether something changed.
    pub fn say(&mut self, what: String, now: Instant) -> bool {
        let until = now + SAID_FOR;
        if let Some((said, is_news_from)) = &mut self.said {
            if *said == what && now < *is_news_from {
                *is_news_from = until;
                return false;
            }
        }
        self.said = Some((what.clone(), until));
        let note = Note {
            text: what,
            is_trouble: false,
        };
        self.pass_on(note, now)
    }

    /// Shows a note, after those that came before it.
    fn pass_on(&mut self, note: Note, now: Instant) -> bool {
        self.notes.push_back(note);
        let is_next = self.note.is_none();
        if is_next {
            self.next_note(now);
        }
        is_next
    }

    fn next_note(&mut self, now: Instant) {
        self.note = self.notes.pop_front().map(|note| (note, now + NOTE_STAYS));
        self.rows += 1;
        // The button that asks for the second press goes, and with it what
        // would say that the pointer left it.
        self.is_armed &= self.note.is_none();
    }

    /// Takes the fact whose turn it is. Whether it is another, or says something
    /// else.
    fn show_fact(&mut self, now: Instant) -> bool {
        let facts = &self.glance.facts;
        let next = facts.get(self.nth % facts.len().max(1)).cloned();
        let stays = match &next {
            Some(fact) if fact.is_urgent => URGENT_STAYS,
            _ => FACT_STAYS,
        };
        let goes_on = |turn: Turn| turn.nth == self.nth && turn.stays == stays;
        if !self.turn.is_some_and(goes_on) {
            self.turn = Some(Turn {
                nth: self.nth,
                stays,
                until: now + stays,
            });
        }
        if self.fact == next {
            return false;
        }
        let was = std::mem::replace(&mut self.fact, next);
        match (was, &self.fact) {
            (Some(was), Some(is)) if was.key == is.key => {
                if was.value != is.value {
                    self.rolled = Some(was.value);
                    self.rolls += 1;
                }
            }
            (Some(was), Some(_)) => {
                self.rolled = None;
                self.outgoing = Some((was, now + LEAVES));
            }
            _ => self.rolled = None,
        }
        true
    }

    // ── Time ──

    /// When [`tick`](Self::tick) has something to do next.
    pub fn due(&self) -> Option<Instant> {
        let note = self.note.as_ref().map(|(_, until)| *until);
        let outgoing = self.outgoing.as_ref().map(|(_, until)| *until);
        let turn = self.turn.map(|turn| turn.until);
        [note, outgoing, turn].into_iter().flatten().min()
    }

    /// Sees to what is due. Whether something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut has_changed = false;
        if self.note.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.next_note(now);
            has_changed = true;
        }
        if self
            .outgoing
            .as_ref()
            .is_some_and(|(_, until)| *until <= now)
        {
            self.outgoing = None;
            has_changed = true;
        }
        if self.turn.is_some_and(|turn| turn.until <= now) {
            self.nth += 1;
            has_changed |= self.show_fact(now);
        }
        has_changed
    }

    // ── What is done with it ──

    /// It shows again, after the control centre.
    pub fn come_back(&mut self) {
        self.rows += 1;
        self.is_armed = false;
    }

    /// The button that stops every agent was pressed. True for the press that
    /// does it: the first one only has the button ask.
    pub fn press_stop(&mut self) -> bool {
        self.is_armed = !self.is_armed;
        !self.is_armed
    }

    /// The pointer left that button and those beside it. Whether something
    /// changed.
    pub fn disarm(&mut self) -> bool {
        std::mem::take(&mut self.is_armed)
    }

    // ── What it shows ──

    pub fn glance(&self) -> &Glance {
        &self.glance
    }

    pub fn note(&self) -> Option<&Note> {
        self.note.as_ref().map(|(note, _)| note)
    }

    pub fn fact(&self) -> Option<&Fact> {
        self.fact.as_ref()
    }

    /// The fact that goes, while it is still drawn.
    pub fn outgoing(&self) -> Option<&Fact> {
        self.outgoing.as_ref().map(|(fact, _)| fact)
    }

    /// The letters of the fact's value, each with whether it rolls in: a digit
    /// that is new in its place.
    pub fn letters(&self) -> impl Iterator<Item = (char, bool)> + '_ {
        let value = self.fact.as_ref().map_or("", |fact| &fact.value);
        let mut before = self.rolled.as_deref().map(str::chars);
        value.chars().map(move |letter| {
            let was = before.as_mut().map(Iterator::next);
            let is_new = was.is_some_and(|was| was != Some(letter));
            (letter, is_new && letter.is_ascii_digit())
        })
    }

    /// Another number whenever letters roll in anew.
    pub fn rolls(&self) -> usize {
        self.rolls
    }

    /// Another number for each row, which fades in.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Whether the next press stops every agent.
    pub fn is_armed(&self) -> bool {
        self.is_armed
    }

    /// Whether Fleetify's mark breathes in the rings.
    pub fn breathes(&self) -> bool {
        self.note.is_none() && self.glance.counts.working > 0
    }

    /// The count of what is new in the feed, and that in words, if anything is.
    pub fn unread(&self) -> Option<(String, String)> {
        let count = match self.glance.unread {
            0 => return None,
            10.. => "9+".to_owned(),
            unread => unread.to_string(),
        };
        let says = format!(
            "{} new since you last looked · show the activity",
            self.glance.unread
        );
        Some((count, says))
    }

    /// What the button that stops every agent says of itself, and what it asks
    /// once it was pressed. `None` while none works.
    pub fn stop(&self) -> Option<(String, Option<String>)> {
        let working = self.glance.counts.working;
        if working == 0 {
            return None;
        }
        if !self.is_armed {
            return Some((format!("Stop every running agent ({working})"), None));
        }
        let s = if working == 1 { "" } else { "s" };
        let says = format!("Press again to stop {working} running agent{s}");
        Some((says, Some(format!("Stop {working}?"))))
    }
}
