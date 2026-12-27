//! What the user is at in the control centre: the section that shows or what
//! is searched for, the row that is picked, and the action that has the keys.
//!
//! A UI has it [`look`](Desk::look) whenever the fleet may have changed, and
//! after each call that says that something else is listed or picked.

use std::collections::HashSet;

use super::find::{commands, Standing};
use super::{Act, Block, Controls, Deed, Fleet, Group, Row, Section, Subject};
use crate::fleet::camera::Base;
use crate::fleet::map::CameraMode;
use crate::fleet::stage::Stage;
use crate::js;

/// What its search field says while it is empty.
pub const HINT: &str = "Search agents, projects, settings, commands";
/// The same of the one where `FLEET.md` is written.
pub const RULES_HINT: &str = "What every agent should know and keep to…";
/// Said beside the button that saves that, when it couldn't be.
pub const NOT_SAVED: &str = "FLEET.md couldn't be saved";

/// What the sections say of themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Badges {
    pub urgent: usize,
    pub agents: usize,
    pub projects: usize,
    pub troubles: usize,
}

/// What it shows, but for its foot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    pub badges: Badges,
    pub groups: Vec<Group>,
    /// The details of the picked row.
    pub blocks: Vec<Block>,
}

impl Shown {
    /// The agent's controls among the details, if they are there.
    pub fn controls(&self) -> Option<&Controls> {
        controls_in(&self.blocks)
    }

    /// Whether `FLEET.md` is edited in them.
    pub fn has_rules(&self) -> bool {
        has_rules(&self.blocks)
    }
}

/// What came of a look at the fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    /// It shows something else than before.
    pub is_new: bool,
    /// The sessions that the search finds. `None` while there is no search.
    pub found: Option<HashSet<String>>,
}

/// What a step back led out of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    Acts,
    Search,
    /// It wants to close.
    Control,
}

/// See the module's words.
#[derive(Debug, Clone)]
pub struct Desk {
    section: Section,
    /// What is searched for. Empty while a section shows.
    query: String,
    /// The row that is picked. Without one it is the first.
    pick: Option<Subject>,
    /// The actions have the keys, and which of them. It is one of the picked
    /// row, as is `asked`.
    act: Option<Deed>,
    /// The action that waits for a second press.
    asked: Option<Deed>,
    shown: Shown,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            section: Section::Agents,
            query: String::new(),
            pick: None,
            act: None,
            asked: None,
            shown: Shown::default(),
        }
    }
}

impl Desk {
    /// Goes to what waits for the user, after the first look. False when
    /// nothing does.
    pub fn go_to_urgent(&mut self) -> bool {
        let waits = self.shown.badges.urgent > 0;
        if waits {
            self.go(Section::Overview);
        }
        waits
    }

    /// Takes the fleet as it is now. `standing` is what the commands depend on.
    pub fn look(&mut self, fleet: &Fleet, standing: impl FnOnce() -> Standing) -> Looked {
        let query = js::trim(&self.query);
        let (groups, found) = if query.is_empty() {
            (fleet.groups(self.section), None)
        } else {
            let found = fleet.found(query).into_iter().map(str::to_owned);
            let groups = fleet.search(query, commands(&standing()));
            (groups, Some(found.collect()))
        };
        let blocks = fleet.detail(picked(&groups, self.pick.as_ref()));
        let shown = Shown {
            badges: Badges {
                urgent: fleet.urgent(),
                agents: fleet.agents.len(),
                projects: fleet.project_count(),
                troubles: fleet.troubles(),
            },
            groups,
            blocks,
        };
        let is_new = self.shown != shown;
        if is_new {
            self.shown = shown;
            self.keep_acts();
        }
        Looked { is_new, found }
    }

    // ── What shows ──

    pub fn section(&self) -> Section {
        self.section
    }

    /// Whether the section shows, rather than what a search finds.
    pub fn is_on(&self, section: Section) -> bool {
        self.section == section && self.query.is_empty()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// What is said of the search beside the sections, while there is one.
    pub fn results(&self) -> Option<String> {
        let query = js::trim(&self.query);
        (!self.query.is_empty()).then(|| format!("Results for “{query}”"))
    }

    /// What stands in place of the rows when there are none.
    pub fn nothing(&self) -> String {
        if self.query.is_empty() {
            self.section.nothing().to_owned()
        } else {
            format!("Nothing matches “{}”", js::trim(&self.query))
        }
    }

    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.shown.groups.iter().flat_map(|group| &group.rows)
    }

    /// The picked row: the first if that isn't there any more.
    pub fn row(&self) -> Option<&Row> {
        picked(&self.shown.groups, self.pick.as_ref())
    }

    /// The folder of the project that is picked: where a new session for it
    /// starts.
    pub fn folder(&self) -> Option<&str> {
        let row = self.row()?;
        if !matches!(row.about, Subject::Project(_)) {
            return None;
        }
        row.acts.iter().find_map(|act| match &act.does {
            Deed::New(folder) => folder.as_deref(),
            _ => None,
        })
    }

    pub fn acts(&self) -> &[Act] {
        self.row().map_or(&[], |row| &row.acts)
    }

    /// Whether the actions have the keys.
    pub fn is_at_acts(&self) -> bool {
        self.act.is_some()
    }

    /// Where the action is that has the keys.
    pub fn act_at(&self) -> Option<usize> {
        self.place_of(self.act.as_ref()?)
    }

    /// Whether an action was pressed once and wants it twice.
    pub fn asks(&self, act: &Act) -> bool {
        let asked = self.asked.as_ref();
        act.asks && asked.is_some_and(|asked| act.does.is_same(asked))
    }

    /// What the keys do now, for its foot.
    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if self.is_at_acts() {
            return vec![("←→", "choose"), ("↵", "do it"), ("esc", "back")];
        }
        let mut hints = vec![("⇥", "section"), ("↑↓", "move")];
        let Some(row) = self.row() else {
            return hints;
        };
        let has_acts = !row.acts.is_empty();
        if has_acts {
            hints.push(("→", "actions"));
        }
        if row.primary.is_some() {
            hints.push(("↵", "open"));
        } else if has_acts {
            hints.push(("↵", "do it"));
        }
        if row.dive.is_some() {
            hints.push(("⌘↵", "dive in"));
        }
        hints
    }

    fn place_of(&self, deed: &Deed) -> Option<usize> {
        self.acts().iter().position(|act| act.does.is_same(deed))
    }

    // ── What the user does ──
    //
    // After those that say that something else is listed or picked, the UI looks
    // again, and shows the picked row and its details from their top.

    /// Shows a section in place of a search.
    pub fn go(&mut self, section: Section) {
        self.section = section;
        self.query.clear();
        self.pick = None;
        self.leave_acts();
    }

    /// Searches for something else. False when that is what it does.
    pub fn search(&mut self, query: &str) -> bool {
        if self.query == query {
            return false;
        }
        query.clone_into(&mut self.query);
        self.pick = None;
        self.leave_acts();
        true
    }

    /// Whether it is a row that the user picked, rather than the first.
    pub fn has_pick(&self) -> bool {
        self.pick.is_some()
    }

    /// Picks a row. False when that one is.
    pub fn pick(&mut self, about: Subject) -> bool {
        let is_picked = self.row().is_some_and(|row| row.about == about);
        self.pick = Some(about);
        if !is_picked {
            self.leave_acts();
        }
        !is_picked
    }

    /// Picks the row that is this many further, or the action, while they have
    /// the keys. False when no other row is picked.
    pub fn step(&mut self, by: isize) -> bool {
        if let Some(act) = self.act_at() {
            self.go_to_act(act.saturating_add_signed(by));
            return false;
        }
        let picked = self.row().map(|row| &row.about);
        let at = self.rows().position(|row| Some(&row.about) == picked);
        let last = self.rows().count().saturating_sub(1);
        let to = at.unwrap_or(0).saturating_add_signed(by).min(last);
        let about = self.rows().nth(to).map(|row| row.about.clone());
        about.is_some_and(|about| self.pick(about))
    }

    /// Gives the keys to the action at `nth`, or to the last.
    pub fn go_to_act(&mut self, nth: usize) {
        self.pin();
        let last = self.acts().len().saturating_sub(1);
        let act = self.acts().get(nth.min(last));
        self.act = act.map(|act| act.does.clone());
    }

    /// The right arrow key, which goes to the actions once the field `ends`
    /// there. False when it is for the field.
    pub fn further(&mut self, ends: bool) -> bool {
        if let Some(act) = self.act_at() {
            self.go_to_act(act + 1);
            return true;
        }
        if !ends || self.acts().is_empty() {
            return false;
        }
        self.go_to_act(0);
        true
    }

    /// The left arrow key. False when it is for the field.
    pub fn nearer(&mut self) -> bool {
        let Some(act) = self.act_at() else {
            return false;
        };
        match act.checked_sub(1) {
            Some(before) => self.go_to_act(before),
            None => self.act = None,
        }
        true
    }

    /// One step back: from the actions, then from the search, then out.
    pub fn step_back(&mut self) -> Back {
        if self.act.take().is_some() {
            Back::Acts
        } else if self.query.is_empty() {
            Back::Control
        } else {
            self.query.clear();
            self.pick = None;
            Back::Search
        }
    }

    pub fn leave_acts(&mut self) {
        self.act = None;
        self.asked = None;
    }

    /// Enter was pressed, which `dives` with the command key. Returns what is
    /// to be done, as do the next two.
    pub fn enter(&mut self, dives: bool) -> Option<Deed> {
        let row = self.row()?;
        if let Some(dive) = row.dive.clone().filter(|_| dives) {
            return Some(dive);
        }
        match (self.act_at(), &row.primary) {
            (Some(act), _) => self.press(act),
            (None, Some(primary)) => Some(primary.clone()),
            (None, None) => self.press(0),
        }
    }

    /// The picked row was clicked twice.
    pub fn dive(&self) -> Option<Deed> {
        let row = self.row()?;
        row.dive.clone().or_else(|| row.primary.clone())
    }

    /// The action at `nth` was pressed, which may want that twice.
    pub fn press(&mut self, nth: usize) -> Option<Deed> {
        let act = self.acts().get(nth)?.clone();
        if act.asks && !self.asks(&act) {
            self.pin();
            self.asked = Some(act.does);
            return None;
        }
        self.asked = None;
        Some(act.does)
    }

    /// Lets go of the actions that aren't there any more: another one that
    /// came in their place is not what the user means.
    fn keep_acts(&mut self) {
        let picked = self.row().map(|row| &row.about);
        if picked != self.pick.as_ref() {
            return self.leave_acts();
        }
        if self.act_at().is_none() {
            self.act = None;
        }
        let asked = self.asked.as_ref();
        if asked.and_then(|asked| self.place_of(asked)).is_none() {
            self.asked = None;
        }
    }

    /// Stays with the row that shows, whatever comes before it.
    fn pin(&mut self) {
        self.pick = self.row().map(|row| row.about.clone());
    }
}

fn picked<'a>(groups: &'a [Group], pick: Option<&Subject>) -> Option<&'a Row> {
    let rows = || groups.iter().flat_map(|group| &group.rows);
    let picked = pick.and_then(|pick| rows().find(|row| row.about == *pick));
    picked.or_else(|| rows().next())
}

fn controls_in(blocks: &[Block]) -> Option<&Controls> {
    blocks.iter().find_map(|block| match block {
        Block::Controls(controls) => Some(&**controls),
        Block::Part(part) => controls_in(&part.blocks),
        _ => None,
    })
}

fn has_rules(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Rules => true,
        Block::Part(part) => has_rules(&part.blocks),
        _ => false,
    })
}

// ── Its foot ──

/// What its foot shows of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Foot {
    pub held: Held,
    /// In percent.
    pub zoom: i32,
    pub has_open_card: bool,
    /// How many lines came to the feed since the user last looked.
    pub unread: usize,
}

impl Foot {
    /// `unread` is how many lines came to the feed since the user last looked.
    pub fn of<R: Fn(&str, bool) -> f64>(stage: &Stage<R>, unread: usize) -> Self {
        Self {
            held: if stage.map.camera_mode() == CameraMode::Still {
                Held::Still
            } else if stage.map.camera_base() == Base::User {
                Held::Steered
            } else {
                Held::Following
            },
            zoom: (stage.map.camera().2 * 100.0).round() as i32,
            has_open_card: stage.has_open_card(),
            unread,
        }
    }

    /// What its button for the cards does.
    pub fn cards_hint(&self) -> &'static str {
        if self.has_open_card {
            "Close every card (C)"
        } else {
            "Open what needs you (C)"
        }
    }
}

/// Who has the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// It stays where it is.
    Still,
    /// The user holds it, so it doesn't follow the work.
    Steered,
    Following,
}

impl Held {
    /// What the camera's button says.
    pub fn name(self) -> &'static str {
        match self {
            Self::Still => "Still",
            Self::Steered => "Re-center",
            Self::Following => "Following",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Still => {
                "The camera stays where you put it. Click to let it follow what needs you."
            }
            Self::Steered => "You are steering. Click to let the camera take over again.",
            Self::Following => "The camera follows what needs you. Click to keep it still.",
        }
    }

    /// The mode that its button turns to, or `None` where it only gives the
    /// camera back to the one that it has.
    pub fn turns_to(self) -> Option<CameraMode> {
        match self {
            Self::Still => Some(CameraMode::Follow),
            Self::Steered => None,
            Self::Following => Some(CameraMode::Still),
        }
    }
}
