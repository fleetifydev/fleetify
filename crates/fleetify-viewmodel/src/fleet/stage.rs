//! The map as it is on the screen: where everything is at the moment, what is
//! selected and hovered, and what the pointer and the keys do with it. A UI
//! draws it, measures its texts and passes on what the user does.
//!
//! What it does shows at once or with the frames that follow, and nothing
//! moves at rest: [`Stage::stirred`] says after each call what is left for the
//! UI to do. Places in the view are from its corner, and those on the map are
//! the map's own.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use fleetify_client::protocol::Session;
use fleetify_tokens::CubicBezier;

use super::branch;
use super::control::find::{Order, Selected, Standing};
use super::edges::{chips, EdgeChip, Waiting};
use super::layout::{
    card_width, merged, NodeState, Placed, Side, Size, TreeColumn, TreeRow, TreeSession,
};
use super::lines::{lines, Lines, Lit, Point};
use super::map::{CameraMode, FleetMapVm, Node, Sizes, StackStyle, ZOOM_STEP};
use super::motion::{Cursor, Motion, RING};
use super::nav::{Step, Walk};
use super::opened::Opened;
use super::selection::{numbered, up_from, Selection, SideSummary};
use super::unfold::Unfold;

/// What is said of the hub while the pointer is on it.
pub const HUB_HINT: &str = "Click: back to the middle · double-click: close every card";
/// A closed card's height, px of the map.
pub const CARD_H: f64 = 112.0;
/// The hub's lockup, and the node around it.
pub const HUB: Size = Size { w: 170.0, h: 42.0 };
/// The size of a project's name and of its count, and how high their line is.
pub const HEAD_TEXT: f32 = 11.0;
const HEAD_H: f64 = 21.0;
/// Between the parts of a head.
pub const HEAD_GAP: f32 = 6.0;
/// What says that one of a project's sessions waits or failed.
pub const DOT: f32 = 5.0;
/// The row for a project's finished sessions.
const FOLD_H: f64 = 19.0;
/// How far from a station's middle it is hit.
const STATION_REACH: f64 = 14.0;
/// How far the pointer goes before a press is a drag.
const DRAG: f64 = 5.0;
/// A frame, ms, and how much of a drag's end tells how fast it was.
const FRAME: f64 = 1000.0 / 60.0;
const TRACED: f64 = 50.0;
/// How long the map is out of sight before it says what happened meanwhile, ms.
const AWAY: f64 = 5000.0;
/// How far out of the view a node is still drawn, for its shadow.
const MARGIN: f64 = 40.0;
/// The ring of a card that changed its state: it opens until here, then grows
/// as it goes out.
const RING_OPENS: f32 = 0.18;
const RING_WIDTHS: (f32, f32) = (3.0, 16.0);
const RINGS: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.7,
    x2: 0.2,
    y2: 1.0,
};
/// How often the clock on the cards moves on, in seconds: while an agent
/// works, and otherwise.
const TICKS: (i64, i64) = (1, 30);

/// What the pointer can be on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Spot {
    Node(Node),
    /// What an open card shows under its face, which only selects it.
    Body(String),
    /// Where the lines of a side part.
    Station(Side),
}

impl Spot {
    /// The node that it is on.
    fn node(&self) -> Option<Node> {
        match self {
            Self::Node(node) => Some(node.clone()),
            Self::Body(id) => Some(Node::Card(id.clone())),
            Self::Station(_) => None,
        }
    }
}

/// A button of the mouse that does something on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    /// It only drags.
    Middle,
}

struct Drag {
    button: Button,
    from: Point,
    /// Where it was and when, for the last of its way and the point before.
    way: VecDeque<(f64, Point)>,
    is_on: bool,
}

impl Drag {
    fn at(&self) -> Point {
        self.way.back().map_or(self.from, |(_, at)| *at)
    }

    fn follow(&mut self, at: Point, now: f64) {
        self.way.push_back((now, at));
        while self.way.get(1).is_some_and(|(then, _)| now - then > TRACED) {
            self.way.pop_front();
        }
    }

    /// How far it went in a frame at the end, in case it ends in a flick. A
    /// mouse can report many times in a frame, and says nothing while it rests.
    fn speed(&self, now: f64) -> Point {
        let (Some((since, from)), Some((until, to))) = (self.way.front(), self.way.back()) else {
            return (0.0, 0.0);
        };
        if now - until > TRACED {
            return (0.0, 0.0);
        }
        let frames = ((until - since) / FRAME).max(1.0);
        ((to.0 - from.0) / frames, (to.1 - from.1) / frames)
    }
}

/// A click on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Click {
    /// What it was on, or `None` on nothing.
    pub spot: Option<Spot>,
    pub is_double: bool,
    /// The card joins those that are picked, or leaves them.
    pub picks: bool,
}

/// What happened while the window was out of sight.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meanwhile {
    pub needs: usize,
    pub failed: usize,
    pub finished: usize,
}

/// What is left to do for the UI after something happened to the map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stirred {
    /// What it shows changed.
    pub redraws: bool,
    /// It has to be given frames from now on, until one says that it rests.
    pub moves: bool,
    /// Something else was selected, or the same again.
    pub selects: bool,
    /// Words to show for a moment.
    pub says: Option<String>,
}

/// See the module's words. `R` measures how wide a text is, px, in the system's
/// font of the size [`HEAD_TEXT`], semibold where the flag is set.
pub struct Stage<R> {
    pub map: FleetMapVm,
    pub motion: Motion,
    pub cursor: Cursor,
    pub selection: Selection,
    /// The stacks whose one card stands for its project too.
    pub merged: HashSet<String>,
    pub lines: Lines,
    pub hover: Option<Spot>,
    pub lit: Lit,
    pub picked: HashSet<String>,
    /// The keyboard was used last, so the cards show their numbers.
    pub keyboard: bool,
    /// The cards that just changed their state, with it and since when.
    pub rings: HashMap<String, (NodeState, f64)>,
    /// The only state whose cards don't step back.
    pub filter: Option<NodeState>,
    /// The sessions that a search finds. While there is one, the others step
    /// back.
    found: Option<HashSet<String>>,
    pub meanwhile: Option<Meanwhile>,
    pub(super) opened: Opened,
    pub(super) unfolds: HashMap<String, Unfold>,
    /// The card that is brought into view once it is known how high it gets.
    pub(super) brings: Option<String>,
    /// The project that is brought into view once its cards open, and when.
    pub(super) fits: Option<(String, f64)>,
    /// The user asked for less motion.
    pub(super) reduced: bool,
    sessions: Vec<Arc<Session>>,
    states: HashMap<String, NodeState>,
    ruler: R,
    field: Size,
    laid_out: Option<(Vec<TreeColumn>, Sizes, Size)>,
    epoch: Instant,
    frame_at: Option<f64>,
    is_awake: bool,
    drag: Option<Drag>,
    /// What the last click was on, if the map took it. A double click is one on
    /// what its first click was on, which may have moved the map.
    clicked_on: Option<Option<Spot>>,
    /// Where the pointer is while it is on the map.
    pointer: Option<Point>,
    /// The clock of the faces, as it was drawn last, in seconds.
    drawn_at: i64,
    /// Since when it is out of sight, and how the sessions stood then.
    hidden: Option<(f64, HashMap<String, NodeState>)>,
    /// How they stood as it went, until it was said what happened meanwhile.
    before: Option<HashMap<String, NodeState>>,
    stirred: Stirred,
}

impl<R: Fn(&str, bool) -> f64> Stage<R> {
    /// An empty map. `locale` (`tr-TR`) is the one names are sorted for.
    pub fn new(locale: &str, reduced: bool, ruler: R) -> Self {
        Self {
            map: FleetMapVm::new(locale, StackStyle::METRO, reduced),
            motion: Motion::new(reduced),
            cursor: Cursor::default(),
            selection: Selection::default(),
            merged: HashSet::new(),
            lines: Lines::default(),
            hover: None,
            lit: Lit::default(),
            picked: HashSet::new(),
            keyboard: false,
            rings: HashMap::new(),
            filter: None,
            found: None,
            meanwhile: None,
            opened: Opened::default(),
            unfolds: HashMap::new(),
            brings: None,
            fits: None,
            reduced,
            sessions: Vec::new(),
            states: HashMap::new(),
            ruler,
            field: Size::default(),
            laid_out: None,
            epoch: Instant::now(),
            frame_at: None,
            is_awake: false,
            drag: None,
            clicked_on: None,
            pointer: None,
            drawn_at: 0,
            hidden: None,
            before: None,
            stirred: Stirred::default(),
        }
    }

    /// Milliseconds of the map's own clock.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() * 1000.0
    }

    /// What the UI has to see to since it asked last.
    #[must_use]
    pub fn stirred(&mut self) -> Stirred {
        let mut stirred = std::mem::take(&mut self.stirred);
        stirred.moves &= !self.is_awake;
        if stirred.moves {
            self.is_awake = true;
            self.frame_at = None;
        }
        stirred
    }

    /// What it shows changed.
    pub fn redraw(&mut self) {
        self.stirred.redraws = true;
    }

    /// Something on it moves from now on, or may.
    pub fn wake(&mut self) {
        self.stirred.moves = true;
    }

    /// Says something for a moment.
    pub fn say(&mut self, what: impl Into<String>) {
        self.stirred.says = Some(what.into());
    }

    /// Whether the user asks for less motion.
    pub fn set_reduced(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        self.reduced = reduced;
        self.map.set_reduced(reduced);
        self.motion.set_reduced(reduced);
        self.wake();
        self.redraw();
    }

    pub fn is_reduced(&self) -> bool {
        self.reduced
    }

    // ── What is on it ──

    /// Takes the sessions as they are now, each with its place in the map's
    /// tree. True when a turn started or ended since.
    pub fn set_sessions(&mut self, sessions: Vec<Arc<Session>>, tree: Vec<TreeSession>) -> bool {
        let known: HashSet<&str> = sessions.iter().map(|session| &*session.id).collect();
        self.picked.retain(|id| known.contains(&**id));
        self.opened.keep(|id| known.contains(id));
        self.sessions = sessions;
        let turned = self.note_states(&tree);
        self.map.set_sessions(tree);
        self.arrange();
        self.redraw();
        turned
    }

    /// Marks the cards that changed their state.
    fn note_states(&mut self, tree: &[TreeSession]) -> bool {
        let now = self.now();
        let mut states = HashMap::with_capacity(tree.len());
        let mut turned = false;
        for session in tree {
            let state = session.state;
            let was = self.states.get(&session.id).copied();
            let worked = was == Some(NodeState::Working);
            turned |= worked != (state == NodeState::Working);
            if was.is_some_and(|was| was != state) && !self.reduced {
                self.rings.insert(session.id.clone(), (state, now));
                self.wake();
            }
            states.insert(session.id.clone(), state);
        }
        self.states = states;
        // With none left in the state that was asked for, all of the map would
        // step back.
        let is_left = |state: &NodeState| self.states.values().any(|of| of == state);
        self.filter = self.filter.filter(is_left);
        turned
    }

    pub fn session(&self, id: &str) -> Option<&Arc<Session>> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub fn sessions(&self) -> &[Arc<Session>] {
        &self.sessions
    }

    /// What a session is called where it is only named.
    pub fn title_of(&self, id: &str) -> &str {
        let title = self.session(id).map(|session| &*session.title);
        title.filter(|title| !title.is_empty()).unwrap_or("Session")
    }

    pub fn state_of(&self, id: &str) -> NodeState {
        self.states.get(id).copied().unwrap_or(NodeState::Done)
    }

    pub fn works(&self, id: &str) -> bool {
        self.state_of(id) == NodeState::Working
    }

    /// Whether an agent works.
    pub fn is_working(&self) -> bool {
        self.states.values().any(|s| *s == NodeState::Working)
    }

    pub fn all_in(&self, state: NodeState) -> impl Iterator<Item = &Arc<Session>> {
        let sessions = self.sessions.iter();
        sessions.filter(move |session| self.state_of(&session.id) == state)
    }

    /// How many sessions a project has.
    pub fn count_of(&self, project: &str) -> usize {
        self.map.sessions_of(project).count()
    }

    /// The stack that is drawn under this name.
    pub fn column(&self, key: &str) -> Option<&TreeColumn> {
        self.map.columns().iter().find(|column| column.key == key)
    }

    // ── Where it is ──

    /// How large the map's view is.
    pub fn field(&self) -> Size {
        self.field
    }

    pub fn set_field(&mut self, size: Size) {
        if self.field != size {
            self.field = size;
            self.map.set_field(size);
            self.arrange();
            self.redraw();
        }
    }

    /// Keeps what the map shows out of its lowest `covered` px.
    pub fn set_covered(&mut self, covered: f64) {
        self.map.set_covered(Some(covered));
        self.arrange();
        self.wake();
    }

    /// Lays the map out anew if anything on it changed.
    pub fn arrange(&mut self) {
        if self.field.w <= 0.0 {
            return;
        }
        self.turn_cards();
        let title_of = |id: &str| self.session(id).map(|session| session.title.as_str());
        let merged = merged(self.map.columns(), title_of);
        self.merged = merged;
        let sizes = self.sizes();
        let basis = (self.map.columns().to_vec(), sizes, self.field);
        if self.laid_out.as_ref() == Some(&basis) {
            return;
        }
        let now = self.now();
        self.map.lay_out(&basis.1, now);
        self.motion.lay_out(&self.map, now);
        self.laid_out = Some(basis);
        let motion = &self.motion;
        self.selection.keep(|node| motion.at(node).is_some());
        if self.selection.current().is_none() {
            self.map.pick(None);
        }
        self.draw_lines();
        self.light();
        self.wake();
    }

    /// What everything on the map measures.
    fn sizes(&self) -> Sizes {
        let gap = f64::from(HEAD_GAP);
        let card = |id: &str| Size {
            w: card_width(self.field.w),
            h: self.card_height(id),
        };
        let mut sizes = HashMap::from([(Node::Hub, HUB)]);
        for column in self.map.columns() {
            let key = &column.key;
            if !self.merged.contains(key) {
                let mut w = (self.ruler)(&column.project, true) + 4.0;
                if column.lead {
                    let count = self.count_of(&column.project).to_string();
                    w += gap + (self.ruler)(&count, false);
                    if self.map.project_state(&column.project).is_urgent() {
                        w += gap + f64::from(DOT);
                    }
                }
                let size = Size {
                    w: w.ceil(),
                    h: HEAD_H,
                };
                sizes.insert(Node::Head(key.clone()), size);
            }
            for row in &column.rows {
                sizes.insert(Node::Card(row.id.clone()), card(&row.id));
            }
            if self.map.folds(column) {
                let is_unfolded = self.map.is_unfolded(&column.project);
                let icon = if is_unfolded { 0.0 } else { 16.0 };
                let text = fold_text(is_unfolded, column.folded);
                let w = (self.ruler)(&text, false) + icon + 12.0;
                let size = Size {
                    w: w.ceil(),
                    h: FOLD_H,
                };
                sizes.insert(Node::Fold(key.clone()), size);
            }
        }
        Sizes(sizes)
    }

    /// Where a node is on the map at the moment.
    pub fn place(&self, node: &Node) -> Option<Placed> {
        self.motion.place(node, self.map.placement()?)
    }

    /// Where something on the map is in the view.
    pub fn in_view(&self, at: Placed) -> Placed {
        seen_by(self.map.camera(), at)
    }

    /// Whether something is drawn `at` this place in the view.
    pub fn is_seen(&self, at: Placed) -> bool {
        let view = self.field;
        at.x < view.w + MARGIN
            && at.x + at.w > -MARGIN
            && at.y < view.h + MARGIN
            && at.y + at.h > -MARGIN
    }

    /// Whether a node has come in. Until then it grows a little with every frame.
    pub fn has_come(&self, node: &Node) -> bool {
        self.motion.is_shown(node)
    }

    /// Where a node is drawn while the camera is at `camera`, with how large
    /// and how strong. `None` for one that isn't to be seen.
    pub fn drawn(&self, node: &Node, camera: (f64, f64, f64), now: f64) -> Option<Drawn> {
        let mut drawn = self.drawn_on_map(node, camera.2, now)?;
        drawn.at.x += camera.0;
        drawn.at.y += camera.1;
        self.is_seen(drawn.at).then_some(drawn)
    }

    /// The same for one that may be out of the view, from the map's own corner:
    /// it stays there while the map is moved.
    pub fn drawn_on_map(&self, node: &Node, zoom: f64, now: f64) -> Option<Drawn> {
        let look = self.motion.look(node, now);
        if look.opacity <= 0.0 {
            return None;
        }
        let mut place = self.place(node)?;
        place.x += look.slide + place.w * (1.0 - look.scale) / 2.0;
        place.y += place.h * (1.0 - look.scale) / 2.0;
        let mut at = seen_by((0.0, 0.0, zoom), place);
        at.w *= look.scale;
        at.h *= look.scale;
        Some(Drawn {
            at,
            scale: zoom * look.scale,
            opacity: look.opacity,
        })
    }

    /// The light around a card, while its state is new.
    pub fn ring(&self, id: &str, now: f64) -> Option<Ring> {
        let (state, since) = *self.rings.get(id)?;
        let u = ((now - since) / RING) as f32;
        let (opens, widest) = RING_WIDTHS;
        let (width, strength) = if u < RING_OPENS {
            (opens * RINGS.at(u / RING_OPENS), 1.0)
        } else {
            let u = RINGS.at((u - RING_OPENS) / (1.0 - RING_OPENS));
            (opens + (widest - opens) * u, 1.0 - u)
        };
        Some(Ring {
            state,
            width: f64::from(width),
            strength,
        })
    }

    fn draw_lines(&mut self) {
        if let Some(placement) = self.map.placement() {
            let at = |node: &Node| self.motion.place(node, placement);
            self.lines = lines(self.map.columns(), placement, &self.merged, at);
        }
    }

    // ── Time ──

    /// Moves on by a frame. False once nothing moves any more, and
    /// [`stirred`](Self::stirred) asks for frames again later.
    pub fn frame(&mut self) -> bool {
        let now = self.now();
        let since = self.frame_at.replace(now);
        let dt = since.map_or(1.0 / 60.0, |since| (now - since) / 1000.0);
        let is_held = !self.map.is_flying() && self.drag.is_none();
        let held = self.selection.current().filter(|_| is_held).cloned();
        let was = held.as_ref().and_then(|node| self.motion.at(node));

        let is_turning = self.is_turning();
        if is_turning {
            self.arrange();
        }
        self.note_brought(now);
        let mut is_busy = self.motion.advance(now, dt) | is_turning | self.fits.is_some();
        // What is selected stays where it is in the view.
        let is = held.as_ref().and_then(|node| self.motion.at(node));
        if let (Some(was), Some(is)) = (was, is) {
            self.map.follow(is.0 - was.0, is.1 - was.1);
        }
        is_busy |= self.map.advance(now, dt);
        let selected = self.selection.current();
        let selected = selected.filter(|node| **node != Node::Hub && self.motion.is_shown(node));
        let card = selected.and_then(|node| self.place(node));
        is_busy |= self.cursor.advance(card, dt, self.reduced);
        self.rings.retain(|_, (_, since)| now - *since < RING);
        is_busy |= !self.rings.is_empty();

        self.draw_lines();
        self.redraw();
        // The frames go on by themselves.
        self.stirred.moves = false;
        self.is_awake = is_busy;
        is_busy
    }

    /// Has the frames go on for something that isn't the map's, whatever the
    /// last one said.
    pub fn stay_awake(&mut self) {
        self.is_awake = true;
    }

    /// Sees to what is due without a frame, a few times a second: the camera's
    /// own mind, and the clock on the cards.
    pub fn look_around(&mut self, unix_now: i64) {
        if self.is_hidden() {
            return;
        }
        if !self.is_awake {
            let was = self.map.camera();
            let now = self.now();
            if self.map.advance(now, 0.0) || self.map.camera() != was {
                self.wake();
            } else if let Some(at) = self.pointer.filter(|_| self.drag.is_none()) {
                // The map may have moved under the pointer.
                self.set_hover(self.spot_at(at));
            }
        }
        let second = unix_now / 1000;
        let (working, resting) = TICKS;
        let every = if self.is_working() { working } else { resting };
        if second >= self.drawn_at + every {
            self.drawn_at = second;
            self.redraw();
        }
    }

    /// The second that the cards' clock shows.
    pub fn clock(&self) -> i64 {
        self.drawn_at
    }

    /// Whether the window is out of sight.
    pub fn is_hidden(&self) -> bool {
        self.hidden.is_some()
    }

    /// The map came into sight or went out of it. True when it was away for
    /// long enough to say what happened, which [`greet`](Self::greet) does.
    pub fn set_visible(&mut self, is_visible: bool) -> bool {
        let now = self.now();
        self.map.set_visible(is_visible, now);
        if !is_visible {
            if self.hidden.is_none() {
                self.hidden = Some((now, self.states.clone()));
            }
            return false;
        }
        let Some((since, before)) = self.hidden.take() else {
            return false;
        };
        self.wake();
        let was_away = now - since >= AWAY;
        self.before = was_away.then_some(before);
        was_away
    }

    /// Shows what happened while the map was out of sight.
    pub fn greet(&mut self) {
        if let Some(before) = self.before.take() {
            self.meanwhile = self.changed_since(&before);
            self.redraw();
        }
    }

    /// Takes that away again.
    pub fn end_greeting(&mut self) {
        if self.meanwhile.take().is_some() {
            self.redraw();
        }
    }

    fn changed_since(&self, before: &HashMap<String, NodeState>) -> Option<Meanwhile> {
        let mut all = Meanwhile::default();
        for (id, state) in &self.states {
            let was = before.get(id);
            if was == Some(state) {
                continue;
            }
            match state {
                NodeState::Needs => all.needs += 1,
                NodeState::Failed => all.failed += 1,
                NodeState::Done if was.is_some() => all.finished += 1,
                NodeState::Done | NodeState::Working => {}
            }
        }
        (all != Meanwhile::default()).then_some(all)
    }

    // ── The pointer ──

    /// The session whose card is `at` a place in the view. It is selected.
    pub fn card_at(&mut self, at: Point) -> Option<String> {
        let node = self.spot_at(at)?.node()?;
        let Node::Card(id) = &node else { return None };
        let id = id.clone();
        self.choose(Some(node));
        Some(id)
    }

    pub fn spot_at(&self, (x, y): Point) -> Option<Spot> {
        let (left, top, s) = self.map.camera();
        let (x, y) = ((x - left) / s, (y - top) / s);
        let on_node = |node: &Node| {
            let at = self.place(node).filter(|_| self.motion.is_shown(node));
            at.is_some_and(|at| x >= at.x && x < at.x + at.w && y >= at.y && y < at.y + at.h)
        };
        let spot_on = |node: Node| {
            if let Node::Card(id) = &node {
                let face = self.unfold(id).filter(|unfold| unfold.is_open);
                let at = face.and(self.place(&node));
                if at.zip(face).is_some_and(|(at, u)| y >= at.y + u.face()) {
                    return Spot::Body(id.clone());
                }
            }
            Spot::Node(node)
        };
        let node = self.nodes().find(on_node);
        node.map(spot_on).or_else(|| {
            let stations = self.lines.stations.iter();
            let mut hit = stations.filter(|(_, at)| (x - at.0).hypot(y - at.1) <= STATION_REACH);
            hit.next().map(|(side, _)| Spot::Station(*side))
        })
    }

    /// Everything that can be pressed, but the stations.
    pub fn nodes(&self) -> impl Iterator<Item = Node> + '_ {
        let columns = self.map.columns().iter().flat_map(|column| {
            let key = &column.key;
            let head = !self.merged.contains(key);
            let head = head.then(|| Node::Head(key.clone()));
            let rows = column.rows.iter().map(|row| Node::Card(row.id.clone()));
            let fold = self.map.folds(column).then(|| Node::Fold(key.clone()));
            head.into_iter().chain(rows).chain(fold)
        });
        std::iter::once(Node::Hub).chain(columns)
    }

    /// Whether a button is held down that was pressed on the map.
    pub fn is_pressed(&self) -> bool {
        self.drag.is_some()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.is_on)
    }

    /// Whether the hub is held down.
    pub fn is_hub_pressed(&self) -> bool {
        let is_still = self.drag.as_ref().is_some_and(|drag| !drag.is_on);
        is_still && self.hover == Some(Spot::Node(Node::Hub))
    }

    pub fn set_hover(&mut self, spot: Option<Spot>) {
        if self.hover == spot {
            return;
        }
        let node = spot.as_ref().and_then(Spot::node);
        self.map.set_hover(node, self.now());
        self.hover = spot;
        self.light();
        self.redraw();
    }

    fn light(&mut self) {
        let columns = self.map.columns();
        self.lit = match (&self.hover, self.map.placement()) {
            (Some(Spot::Node(node)), _) => Lit::by_node(node, columns),
            (Some(Spot::Body(id)), _) => Lit::by_node(&Node::Card(id.clone()), columns),
            (Some(Spot::Station(side)), Some(placement)) => {
                Lit::by_station(*side, columns, placement)
            }
            _ => Lit::default(),
        };
    }

    pub fn pressed(&mut self, button: Button, at: Point) {
        // One button after the other.
        if self.drag.as_ref().is_some_and(|drag| drag.button != button) {
            return;
        }
        let now = self.now();
        self.map.pointer_pressed(now);
        self.map.hold();
        self.drag = Some(Drag {
            button,
            from: at,
            way: VecDeque::from([(now, at)]),
            is_on: false,
        });
        self.set_hover(self.spot_at(at));
        self.redraw();
    }

    /// The pointer moved, with a button of the map's held down or not.
    pub fn moved(&mut self, at: Point, is_held: bool) {
        let now = self.now();
        self.map.set_pointer_in(true);
        self.map.pointer_moved(at.0, at.1, is_held, now);
        self.pointer = Some(at);
        if !is_held {
            // It was let go outside of the window.
            self.drag = None;
        }
        let Some(drag) = &mut self.drag else {
            self.set_hover(self.spot_at(at));
            return self.pointer_used();
        };
        if !drag.is_on && (at.0 - drag.from.0).hypot(at.1 - drag.from.1) < DRAG {
            return;
        }
        drag.is_on = true;
        let before = drag.at();
        drag.follow(at, now);
        self.map.pan(at.0 - before.0, at.1 - before.1, false, now);
        self.set_hover(None);
        self.wake();
    }

    /// The pointer moved, so the numbers for the keyboard go.
    fn pointer_used(&mut self) {
        if self.keyboard || self.meanwhile.is_some() {
            self.keyboard = false;
            self.meanwhile = None;
            self.redraw();
        }
    }

    /// The pointer is no longer on the map.
    pub fn left(&mut self) {
        self.map.set_pointer_in(false);
        self.pointer = None;
        if self.drag.is_none() {
            self.set_hover(None);
        }
    }

    /// The pointer is pressed anew, wherever that is on the map.
    pub fn forget_click(&mut self) {
        self.clicked_on = None;
        self.brings = None;
    }

    /// A button was let go at the end of a click that is the `count`th in a
    /// row. What it returns is for [`click`](Self::click).
    pub fn released(
        &mut self,
        button: Button,
        at: Point,
        count: usize,
        picks: bool,
    ) -> Option<Click> {
        let drag = self.drag.take_if(|drag| drag.button == button)?;
        self.map.pointer_released();
        self.redraw();
        let spot = self.spot_at(at);
        if drag.is_on {
            self.clicked_on = Some(spot);
            let (vx, vy) = drag.speed(self.now());
            self.map.flick(vx, vy);
            self.wake();
            return None;
        }
        if button != Button::Left {
            return None;
        }
        // Something in a card may have taken the first one.
        let first = (count == 2).then(|| self.clicked_on.take()).flatten();
        let is_double = first.is_some();
        let spot = first.unwrap_or(spot);
        if !is_double {
            self.clicked_on = Some(spot.clone());
        }
        Some(Click {
            spot,
            is_double,
            picks,
        })
    }

    /// Does what a click is for.
    pub fn click(&mut self, click: Click) {
        if click.is_double {
            return self.double_clicked(click.spot);
        }
        match click.spot {
            Some(Spot::Node(node)) => self.clicked(node, true, click.picks),
            Some(Spot::Body(id)) => self.clicked(Node::Card(id), false, click.picks),
            Some(Spot::Station(side)) => {
                self.set_hover(None);
                self.map.fit_side(side, self.now());
                self.wake();
            }
            None => {}
        }
    }

    /// A node was pressed: on its `face`, or on what an open card shows under
    /// that.
    fn clicked(&mut self, node: Node, face: bool, picks: bool) {
        if let Some(id) = card_of(&node).filter(|_| picks) {
            return self.pick(id);
        }
        // One that waits opens as it is selected, which isn't what the press
        // is to turn around.
        let was_open = card_of(&node).is_some_and(|id| self.is_open(id));
        self.press(&node);
        if let Some(id) = card_of(&node).filter(|_| face) {
            self.turn(id, !was_open);
        }
    }

    /// Picks a card besides those that are, or no longer.
    pub fn pick(&mut self, id: &str) {
        // The first one comes to the one that is selected.
        let selected = self.selection.session().filter(|of| *of != id);
        if let Some(selected) = selected.filter(|_| self.picked.is_empty()) {
            self.picked.insert(selected.to_owned());
        }
        if !self.picked.remove(id) {
            self.picked.insert(id.to_owned());
        }
        self.redraw();
    }

    /// Selects a node and lets go of what was picked. The camera goes where the
    /// node is for.
    pub fn press(&mut self, node: &Node) {
        self.picked.clear();
        self.choose(Some(node.clone()));
        match node {
            Node::Hub => self.map.center_hub(self.now()),
            Node::Head(key) => self.fit_project(key),
            Node::Fold(key) => self.toggle_finished(key),
            Node::Card(_) => {}
        }
        self.wake();
    }

    fn double_clicked(&mut self, spot: Option<Spot>) {
        match spot {
            Some(Spot::Node(Node::Card(id))) => {
                self.toggle(&id);
                if !self.is_open(&id) {
                    self.focus(&id);
                }
            }
            Some(Spot::Node(Node::Hub)) => self.toggle_all(),
            Some(Spot::Node(Node::Head(key))) => self.toggle_project(&key),
            // The second press of a double click presses it again.
            Some(Spot::Node(Node::Fold(key))) => return self.toggle_finished(&key),
            Some(Spot::Body(_) | Spot::Station(_)) => return,
            None => self.map.fit(self.now()),
        }
        self.wake();
    }

    /// Goes up close to a card.
    pub fn focus(&mut self, id: &str) {
        let (grows, now) = (self.grows(id), self.now());
        self.map.focus(&Node::Card(id.to_owned()), grows, now);
        self.wake();
    }

    /// Moves the map by so many px under the pointer. A wheel goes in notches,
    /// which the camera makes one move of.
    pub fn scrolled(&mut self, dx: f64, dy: f64, is_notch: bool) {
        self.map.pan(dx, dy, is_notch, self.now());
        self.wheeled();
    }

    /// Makes the map `factor` times as large around a place in the view.
    pub fn zoomed(&mut self, at: Point, factor: f64) {
        let zoom = self.map.camera().2 * factor;
        self.map.zoom_at(at.0, at.1, zoom, false, self.now());
        self.wheeled();
    }

    fn wheeled(&mut self) {
        self.brings = None;
        self.set_hover(None);
        self.wake();
    }

    // ── What is selected ──

    /// Selects a node, or nothing.
    pub fn choose(&mut self, node: Option<Node>) {
        self.selection.select(node);
        self.chosen();
    }

    fn chosen(&mut self) {
        self.brings = None;
        self.map.pick(self.selection.session().map(str::to_owned));
        // One that waits opens, and one that was open may close.
        self.arrange();
        self.redraw();
        // The ring glides there, or fades.
        self.wake();
        self.stirred.selects = true;
    }

    /// Selects a node and brings it into view: from up close, or as far as it
    /// takes to see it.
    pub fn go_to(&mut self, node: Node, walks: bool) {
        self.selection.go_to(node.clone());
        self.chosen();
        let now = self.now();
        match (&node, walks) {
            (Node::Hub, _) => self.map.center_hub(now),
            (_, true) => self.map.reveal(&node, now),
            (_, false) => self.map.focus(&node, 0.0, now),
        }
    }

    pub fn deselect(&mut self) {
        self.choose(None);
    }

    /// Brings all of the project into view that this stack is of.
    pub fn fit_project(&mut self, key: &str) {
        if let Some(project) = self.column(key).map(|column| column.project.clone()) {
            self.show_project(&project);
        }
    }

    /// The same for the project of this name.
    pub fn show_project(&mut self, name: &str) {
        self.map.fit_project(name, self.now());
        self.wake();
    }

    /// Shows the finished sessions of a stack's project, or folds them away.
    pub fn toggle_finished(&mut self, key: &str) {
        if let Some(project) = self.column(key).map(|column| column.project.clone()) {
            self.map.toggle_finished(&project);
            self.arrange();
            self.redraw();
        }
    }

    pub fn walk(&mut self, step: Step) {
        let Some(placement) = self.map.placement() else {
            return;
        };
        let walk = Walk::new(self.map.columns(), placement, &self.merged);
        if let Some(node) = walk.step(self.selection.current(), step) {
            self.go_to(node, true);
        }
    }

    pub fn step_waiting(&mut self, forward: bool) {
        self.keyboard = true;
        let waiting: Vec<_> = self.map.waiting().collect();
        match self.selection.step_waiting(&waiting, forward) {
            Some(node) => self.go_to(node, false),
            None => self.say("Nothing is waiting on you"),
        }
    }

    /// Goes to the next of these sessions, after the one that is selected.
    pub fn next_of(&mut self, sessions: &[String]) {
        let selected = self.selection.session();
        let here = sessions.iter().position(|id| Some(&**id) == selected);
        let next = here.map_or(0, |here| (here + 1) % sessions.len());
        if let Some(id) = sessions.get(next) {
            self.go_to(Node::Card(id.clone()), false);
        }
    }

    /// Goes to the card with this number, from 1.
    pub fn numbered(&mut self, number: usize) {
        let cards = numbered(self.map.columns());
        let at = number.checked_sub(1);
        let card = at.and_then(|at| cards.get(at));
        let card = card.map(|id| Node::Card((*id).to_owned()));
        let count = cards.len();
        match card {
            Some(card) => self.go_to(card, false),
            None if count == 0 => self.say("No cards to jump to"),
            None if count == 1 => self.say("Only 1 numbered card"),
            None => self.say(format!("Only {count} numbered cards")),
        }
    }

    pub fn back(&mut self) {
        let motion = &self.motion;
        let Some(node) = self.selection.back(|node| motion.at(node).is_some()) else {
            return;
        };
        self.chosen();
        let now = self.now();
        match node {
            Node::Hub => self.map.center_hub(now),
            node => self.map.focus(&node, 0.0, now),
        }
    }

    /// Between a close look at what is selected and all that goes on.
    pub fn toggle_zoom(&mut self) {
        let now = self.now();
        let selected = self.selection.current().filter(|node| **node != Node::Hub);
        match selected.filter(|_| self.map.camera().2 < 0.9).cloned() {
            Some(node) => self.map.focus(&node, 0.0, now),
            None => self.map.show_work(now),
        }
        self.wake();
    }

    /// Where up leads from what is selected.
    pub fn up(&self) -> Option<Node> {
        let node = self.selection.current()?;
        let up = up_from(node, self.map.columns(), &self.merged)?;
        // With the hub in sight there is no need for a way to it.
        let is_near = up == Node::Hub && self.is_hub_in_sight();
        (!is_near).then_some(up)
    }

    fn is_hub_in_sight(&self) -> bool {
        let Some(hub) = self.place(&Node::Hub).map(|hub| self.in_view(hub)) else {
            return false;
        };
        let view = self.map.open_view();
        let middle = hub.y + 40.0 * self.map.camera().2;
        hub.x >= 0.0 && hub.x + hub.w <= view.w && hub.y >= 6.0 && middle <= view.y + view.h
    }

    /// The way up, where the UI draws it.
    pub fn way_up(&self) -> Option<WayUp> {
        let to = self.up()?;
        let node = self.selection.current()?;
        let at = self.place(node)?;
        let placement = self.map.placement()?;
        let of_node = |column: &&TreeColumn| match node {
            Node::Head(key) | Node::Fold(key) => column.key == *key,
            Node::Card(id) => column.rows.iter().any(|row| row.id == *id),
            Node::Hub => false,
        };
        let column = self.map.columns().iter().find(of_node)?;
        let ends_there = placement.sides.get(&column.key) == Some(&Side::Left);
        let name = match &to {
            Node::Hub => "Fleetify",
            Node::Head(key) | Node::Fold(key) => &self.column(key)?.project,
            Node::Card(id) => self.title_of(id),
        };
        let x = if ends_there {
            at.x - 8.0
        } else {
            at.x + at.w + 8.0
        };
        Some(WayUp {
            name: name.to_owned(),
            is_hub: to == Node::Hub,
            at: (x, at.y + 3.0),
            ends_there,
        })
    }

    pub fn go_up(&mut self) {
        match self.up() {
            Some(Node::Hub) => {
                self.deselect();
                self.map.center_hub(self.now());
            }
            Some(Node::Head(key)) => {
                self.choose(Some(Node::Head(key.clone())));
                self.fit_project(&key);
            }
            Some(node) => self.go_to(node, false),
            None => {}
        }
    }

    /// Goes back to the hub and lets the camera follow the work again.
    pub fn recenter(&mut self) {
        self.meanwhile = None;
        self.map.recenter(self.now());
        self.wake();
        self.redraw();
    }

    /// Goes to a session, whose card may be folded away with its project's
    /// finished ones.
    pub fn go_to_session(&mut self, id: &str) {
        let node = Node::Card(id.to_owned());
        if !self.nodes().any(|shown| shown == node) {
            let columns = self.map.columns().iter();
            let mut projects = columns.map(|column| &column.project);
            let of = |project: &&String| self.map.sessions_of(project).any(|s| s.id == id);
            let Some(project) = projects.find(of).cloned() else {
                return;
            };
            if !self.map.is_unfolded(&project) {
                self.map.toggle_finished(&project);
                self.arrange();
            }
        }
        self.go_to(node, false);
    }

    /// Shows only the sessions in this state, or all of them again. The others
    /// step back.
    pub fn show_only(&mut self, state: Option<NodeState>) {
        self.redraw();
        self.filter = state;
        let Some(state) = state else { return };
        let ids: Vec<_> = self.all_in(state).map(|of| of.id.clone()).collect();
        self.map.fit_sessions(&ids, self.now());
        self.wake();
    }

    /// Has the camera do as much on its own as `mode` says.
    pub fn set_camera_mode(&mut self, mode: CameraMode) {
        self.map.set_camera_mode(mode);
        if mode == CameraMode::Still {
            self.redraw();
        } else {
            self.recenter();
        }
    }

    /// Carries out a command as far as it is about the map alone. Returns it
    /// where it is about more: the app does those.
    pub fn run(&mut self, order: Order) -> Option<Order> {
        let now = self.now();
        match order {
            Order::Next => self.step_waiting(true),
            Order::Previous => self.step_waiting(false),
            Order::Back => self.back(),
            Order::NextFailed => {
                let failed = self.all_in(NodeState::Failed);
                let failed: Vec<_> = failed.map(|session| session.id.clone()).collect();
                self.next_of(&failed);
            }
            Order::AtWork => self.map.show_work(now),
            Order::Hub => {
                self.deselect();
                self.map.center_hub(now);
            }
            Order::ToggleCard => {
                if let Some(id) = self.selection.session().map(str::to_owned) {
                    self.toggle(&id);
                }
            }
            Order::ToggleCards => self.toggle_all(),
            Order::Only(state) => self.show_only(state),
            Order::Fit => self.map.fit(now),
            Order::ToggleZoom => self.toggle_zoom(),
            Order::FullSize => self.map.zoom_full(now),
            Order::ZoomIn => self.map.zoom_by(ZOOM_STEP, now),
            Order::ZoomOut => self.map.zoom_by(1.0 / ZOOM_STEP, now),
            Order::Recenter => self.recenter(),
            Order::Allow { .. }
            | Order::Deny
            | Order::Dive
            | Order::OpenPage
            | Order::Talk
            | Order::Session(_)
            | Order::CopyBranch
            | Order::ToggleFeed
            | Order::Keys
            | Order::Camera(_)
            | Order::New
            | Order::MessageAll
            | Order::StopAll => return Some(order),
        }
        self.wake();
        None
    }

    /// What the commands depend on. `asks_for` gives the tool that a session
    /// asks to use.
    pub fn standing(
        &self,
        asks_for: impl FnOnce(&str) -> Option<String>,
        is_feed_open: bool,
    ) -> Standing {
        let selected = self.selection.session().and_then(|id| {
            let session = self.session(id)?;
            Some(Selected {
                title: self.title_of(id).to_owned(),
                asks_for: asks_for(id),
                is_open: self.is_open(id),
                is_working: self.works(id),
                is_pinned: session.pinned,
                has_branch: branch(session).is_some(),
            })
        });
        Standing {
            selected,
            has_open_card: self.has_open_card(),
            filter: self.filter,
            is_feed_open,
            camera: self.map.camera_mode(),
            working: self.all_in(NodeState::Working).count(),
        }
    }

    /// Whether there is a search.
    pub fn is_searched(&self) -> bool {
        self.found.is_some()
    }

    /// Lets the sessions step back that a search doesn't find. `None` once
    /// there is no search any more.
    pub fn show_found(&mut self, found: Option<HashSet<String>>) {
        if self.found != found {
            self.found = found;
            self.redraw();
        }
    }

    /// Whether a node is one that a search or the filter shows.
    pub fn is_kept(&self, node: &Node) -> bool {
        let is_shown = |id: &str, state| match (&self.found, self.filter) {
            (Some(found), _) => found.contains(id),
            (None, Some(filter)) => state == filter,
            (None, None) => true,
        };
        match node {
            Node::Hub => true,
            Node::Card(id) => is_shown(id, self.state_of(id)),
            Node::Head(key) | Node::Fold(key) => self.column(key).is_some_and(|column| {
                let mut sessions = self.map.sessions_of(&column.project);
                sessions.any(|session| is_shown(&session.id, session.state))
            }),
        }
    }

    // ── The keyboard ──

    /// The camera no longer goes to the card that just opened.
    pub fn stop_bringing(&mut self) {
        self.brings = None;
    }

    /// Does what a key is for that is about the map alone. The UI sees to the
    /// others, and calls [`key_used`](Self::key_used) after any of them.
    pub fn key(&mut self, key: MapKey) {
        self.stop_bringing();
        let now = self.now();
        match key {
            MapKey::ZoomIn => self.map.zoom_by(ZOOM_STEP, now),
            MapKey::ZoomOut => self.map.zoom_by(1.0 / ZOOM_STEP, now),
            MapKey::Fit => self.map.fit(now),
            MapKey::ToggleZoom => self.toggle_zoom(),
            MapKey::Walk(step) => self.walk(step),
            MapKey::Waiting { forward } => self.step_waiting(forward),
            MapKey::Hub => self.go_to(Node::Hub, false),
            MapKey::Number(number) => self.numbered(number),
            MapKey::Back => self.back(),
        }
    }

    /// The keyboard was used on the map.
    pub fn key_used(&mut self) {
        self.map.key_pressed(self.now());
        self.keyboard = true;
        self.meanwhile = None;
        self.wake();
        self.redraw();
    }

    /// Escape lets go of one thing after the other. False when there is
    /// nothing left.
    pub fn escape(&mut self) -> bool {
        if !self.picked.is_empty() {
            self.picked.clear();
            self.redraw();
            return true;
        }
        if self.filter.take().is_some() {
            self.redraw();
            return true;
        }
        let has_one = self.selection.current().is_some();
        self.deselect();
        has_one
    }

    // ── Over it ──

    /// The chips for what waits out of sight.
    pub fn chips(&self) -> Vec<EdgeChip> {
        let waits = |id: &str| {
            let node = Node::Card(id.to_owned());
            let at = self.place(&node).filter(|_| self.motion.is_shown(&node))?;
            Some(Waiting {
                id: id.to_owned(),
                is_failed: self.state_of(id) == NodeState::Failed,
                at: self.in_view(at),
            })
        };
        let waiting: Vec<_> = self.map.waiting().filter_map(waits).collect();
        chips(&waiting, self.chip_view(), self.map.camera().2)
    }

    /// The view less what covers its bottom.
    pub fn chip_view(&self) -> Size {
        let view = self.map.open_view();
        Size {
            w: view.w,
            h: view.y + view.h,
        }
    }

    pub fn summary(&self, side: Side) -> SideSummary {
        let placement = self.map.placement();
        let side_of = |key: &str| placement?.sides.get(key).copied();
        SideSummary::of(side, self.map.columns(), side_of, &self.map.standings())
    }

    /// The rows of all stacks, one after the other.
    pub(super) fn rows(&self) -> impl Iterator<Item = &TreeRow> {
        self.map.columns().iter().flat_map(|column| &column.rows)
    }
}

/// The light around a card that just changed its state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub state: NodeState,
    /// How far it goes, px of the map.
    pub width: f64,
    pub strength: f32,
}

/// A node as it is drawn in the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub at: Placed,
    /// How large what is on it is.
    pub scale: f64,
    pub opacity: f64,
}

/// The way up from what is selected.
#[derive(Debug, Clone, PartialEq)]
pub struct WayUp {
    pub name: String,
    pub is_hub: bool,
    /// Where it stands on the map, and whether that is its right end.
    pub at: Point,
    pub ends_there: bool,
}

/// What a key does with the map alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKey {
    ZoomIn,
    ZoomOut,
    Fit,
    ToggleZoom,
    Walk(Step),
    /// To the next that waits for the user, or to the one before.
    Waiting {
        forward: bool,
    },
    Hub,
    Number(usize),
    Back,
}

impl MapKey {
    /// By what the key types, and by its name where it types nothing.
    pub fn of(typed: &str, name: &str) -> Option<Self> {
        Some(match typed {
            "=" | "+" => Self::ZoomIn,
            "-" => Self::ZoomOut,
            "0" => Self::Fit,
            "z" | "Z" => Self::ToggleZoom,
            "k" => Self::Walk(Step::Up),
            "j" => Self::Walk(Step::Down),
            "n" => Self::Waiting { forward: true },
            "N" => Self::Waiting { forward: false },
            "h" | "H" => Self::Hub,
            digit if matches!(digit.as_bytes(), [b'1'..=b'9']) => {
                Self::Number(usize::from(digit.as_bytes()[0] - b'0'))
            }
            _ => match name {
                "up" => Self::Walk(Step::Up),
                "down" => Self::Walk(Step::Down),
                "left" => Self::Walk(Step::Left),
                "right" => Self::Walk(Step::Right),
                "backspace" => Self::Back,
                _ => return None,
            },
        })
    }
}

fn card_of(node: &Node) -> Option<&str> {
    match node {
        Node::Card(id) => Some(id),
        _ => None,
    }
}

/// Where something on the map is in the view while the camera is there.
pub fn seen_by((x, y, s): (f64, f64, f64), at: Placed) -> Placed {
    Placed {
        x: at.x * s + x,
        y: at.y * s + y,
        w: at.w * s,
        h: at.h * s,
    }
}

/// What the row of a project's finished sessions says.
pub fn fold_text(is_unfolded: bool, folded: usize) -> String {
    if is_unfolded {
        "Hide finished".to_owned()
    } else {
        format!("{folded} done")
    }
}
