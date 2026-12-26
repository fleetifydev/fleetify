//! The Fleet map as a screen drives it: the stacks and where they stand, and
//! the camera over them.
//!
//! The camera moves with every frame drawn, so the map belongs to its window's
//! own thread: it has no task and no channel, and the screen passes the time
//! in, in milliseconds of a clock that only goes forward. It calls
//! [`FleetMapVm::advance`] for every frame while that says the camera moves,
//! and by [`FleetMapVm::next_due`] otherwise.
//!
//! What the screen draws between two placements (cards that spring to their
//! new places, lines that grow) is its own.

use std::collections::{HashMap, HashSet};

use fleetify_client::protocol::Session;
use indexmap::IndexMap;

use super::camera::{drifted, wait, Base, CameraEvent, Frame, Moment, Place, Policy};
use super::flight::{Flight, Mover, View};
use super::layout::{
    columns, flat, place, spill, stack_rows, NodeState, Placed, Placement, Side, Size, Stack,
    StackRow, TreeColumn, TreeSession, CARD_H,
};
use super::lines::HUB_MIDDLE;
use crate::chat::Transcript;
use crate::clock;
use crate::collation::Collation;
use crate::sessions::list::folder_name;

/// The camera's range, and how much one press of a zoom key changes.
pub const ZOOM_MIN: f64 = 0.3;
pub const ZOOM_MAX: f64 = 2.0;
pub const ZOOM_STEP: f64 = 1.25;
/// The zoom from which a card can be read.
pub const READ_ZOOM: f64 = 0.8;
/// How close the whole map is shown at most: the cards are drawn for 100 %.
const FIT_MAX: f64 = 1.25;
/// Kept clear along the top, for the toolbars.
const SAFE_TOP: f64 = 16.0;
/// What the composer covers of the bottom until it is measured.
const COMPOSER: f64 = 130.0;
/// Air between what is framed and what covers the bottom.
const AIR: f64 = 24.0;
/// As much of a tall card as counts for whether it is in view.
const CARD_SEEN: f64 = 420.0;
/// How long the window has been back before the camera hears of it.
const RETURN_DELAY: f64 = 350.0;
/// How often a move that was put off is looked at again.
const LOOK_AGAIN: f64 = 250.0;

/// What a look asks of the stacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackStyle {
    /// A closed card's height.
    pub card: f64,
    /// Every card of a stack on one edge, none stepped in under the session
    /// that started it.
    pub flat: bool,
}

impl StackStyle {
    /// Metro's.
    pub const METRO: Self = Self {
        card: 112.0,
        flat: true,
    };
}

impl Default for StackStyle {
    fn default() -> Self {
        Self {
            card: CARD_H,
            flat: false,
        }
    }
}

/// How much the camera does on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraMode {
    /// It shows what needs the user, and the whole fleet otherwise.
    #[default]
    Follow,
    /// It keeps the whole fleet in view.
    Fleet,
    /// It never moves.
    Still,
}

/// One thing on the map.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Node {
    Hub,
    /// The head of a stack, by its key.
    Head(String),
    /// A session's card.
    Card(String),
    /// What stands for a project's finished sessions, by its stack's key.
    Fold(String),
}

/// What everything on the map measures. One that isn't in here has no size.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sizes(pub HashMap<Node, Size>);

impl Sizes {
    fn of(&self, node: &Node) -> Size {
        self.0.get(node).copied().unwrap_or_default()
    }
}

/// What the user is doing, for the camera to stay out of their way.
#[derive(Debug, Clone, PartialEq)]
struct Hands {
    steered: f64,
    pointer: f64,
    input: f64,
    scrolled: f64,
    /// The node the pointer rests on, and since when.
    hover: Option<(Node, f64)>,
    pointer_at: (f64, f64),
    pointer_in: bool,
    pressed: bool,
    typing: bool,
    selecting: bool,
    focused: bool,
    visible: bool,
}

impl Default for Hands {
    fn default() -> Self {
        Self {
            steered: f64::NEG_INFINITY,
            pointer: f64::NEG_INFINITY,
            input: 0.0,
            scrolled: f64::NEG_INFINITY,
            hover: None,
            pointer_at: (0.0, 0.0),
            pointer_in: false,
            pressed: false,
            typing: false,
            selecting: false,
            focused: true,
            visible: true,
        }
    }
}

/// What changed in the fleet, gathered into one decision.
#[derive(Debug, Default)]
struct Changes {
    needs: Vec<String>,
    failed: Vec<String>,
    fresh: Vec<String>,
    resolved: Vec<String>,
    /// When the camera hears of it.
    due: Option<f64>,
}

impl TreeSession {
    /// `session` as the map has it, with its `chat` where one is known.
    pub fn new(session: &Session, chat: Option<&Transcript>) -> Self {
        let pending = chat.is_some_and(|c| c.permission.is_some() || c.questions.is_some());
        let streaming = chat.is_some_and(|c| c.turn.running);
        Self {
            id: session.id.clone(),
            project: match session.project_path.as_str() {
                "" => "No project".to_owned(),
                path => folder_name(path).to_owned(),
            },
            state: NodeState::of(&session.status, pending, streaming),
            parent: session.parent_id.clone(),
            created_at: clock::parse(&session.created_at).unwrap_or(0),
        }
    }
}

/// The map of a window.
pub struct FleetMapVm {
    collation: Collation,
    /// For a user who asked for less motion.
    reduced: bool,
    style: StackStyle,
    field: Size,
    /// How much of the bottom the composer covers.
    covered: f64,
    sessions: Vec<TreeSession>,
    /// The projects whose finished sessions show.
    unfolded: HashSet<String>,
    columns: Vec<TreeColumn>,
    placement: Option<Placement>,
    laid_out_at: f64,
    /// The place the camera is at. `None` until the first placement.
    camera: Option<Place>,
    /// What a flick left it with, px a frame of 1/60 s.
    glide: (f64, f64),
    flight: Option<Flight>,
    mode: CameraMode,
    policy: Policy,
    hands: Hands,
    /// The card the user picked, which holds the camera until they let go.
    picked: Option<String>,
    /// Since when each session waits for the user.
    waiting_since: IndexMap<String, f64>,
    /// The state each session had at the last placement.
    seen: HashMap<String, NodeState>,
    changes: Changes,
    returned: Option<f64>,
    look_again: f64,
    /// A page stands in front of the map.
    behind: bool,
}

impl FleetMapVm {
    /// An empty map in the look `style`, its projects sorted for `locale`
    /// (`tr-TR`). `reduced` is for a user who asked for less motion.
    pub fn new(locale: &str, style: StackStyle, reduced: bool) -> Self {
        Self {
            collation: Collation::new(locale),
            reduced,
            style,
            field: Size::default(),
            covered: COMPOSER,
            sessions: Vec::new(),
            unfolded: HashSet::new(),
            columns: Vec::new(),
            placement: None,
            laid_out_at: 0.0,
            camera: None,
            glide: (0.0, 0.0),
            flight: None,
            mode: CameraMode::default(),
            policy: Policy::default(),
            hands: Hands::default(),
            picked: None,
            waiting_since: IndexMap::new(),
            seen: HashMap::new(),
            changes: Changes::default(),
            returned: None,
            look_again: 0.0,
            behind: false,
        }
    }

    // ── The stacks ──

    /// The stacks, for the screen to measure and [`lay_out`](Self::lay_out).
    pub fn columns(&self) -> &[TreeColumn] {
        &self.columns
    }

    pub fn placement(&self) -> Option<&Placement> {
        self.placement.as_ref()
    }

    /// The sessions the map shows. The columns follow, the placement with the
    /// next [`lay_out`](Self::lay_out).
    pub fn set_sessions(&mut self, sessions: Vec<TreeSession>) {
        if self.sessions != sessions {
            self.sessions = sessions;
            self.stack();
        }
    }

    pub fn set_style(&mut self, style: StackStyle) {
        if self.style != style {
            self.style = style;
            self.stack();
        }
    }

    /// The size of the view.
    pub fn set_field(&mut self, field: Size) {
        if self.field != field {
            self.field = field;
            self.stack();
        }
    }

    /// How much of the view's bottom the composer covers, with its air, or
    /// `None` where it isn't known.
    pub fn set_covered(&mut self, covered: Option<f64>) {
        self.covered = covered.map_or(COMPOSER, |covered| covered.max(60.0));
    }

    /// Shows or folds a project's finished sessions.
    pub fn toggle_finished(&mut self, project: &str) {
        if !self.unfolded.remove(project) {
            self.unfolded.insert(project.to_owned());
        }
        self.stack();
    }

    /// Whether the stack has the row that folds its project's finished
    /// sessions, or shows them.
    pub fn folds(&self, column: &TreeColumn) -> bool {
        column.tail && (column.folded > 0 || self.is_unfolded(&column.project))
    }

    /// Whether a project's finished sessions show.
    pub fn is_unfolded(&self, project: &str) -> bool {
        self.unfolded.contains(project)
    }

    fn stack(&mut self) {
        let mut stacks = columns(&self.sessions, &self.unfolded, &self.collation);
        let Size { w, h } = self.field;
        // Split before the cards go on one edge, so that a session stays in
        // the stack of the one that started it.
        if w > 0.0 && h > 0.0 {
            let total = stacks.iter().map(|column| column.rows.len()).sum();
            let room = (h - COMPOSER).max(200.0);
            stacks = spill(stacks, stack_rows(total, w, room, self.style.card));
        }
        self.columns = if self.style.flat {
            flat(stacks)
        } else {
            stacks
        };
    }

    pub fn sessions(&self) -> &[TreeSession] {
        &self.sessions
    }

    /// The sessions of a project, the folded ones too.
    pub fn sessions_of<'a>(&'a self, project: &'a str) -> impl Iterator<Item = &'a TreeSession> {
        self.sessions.iter().filter(move |s| s.project == project)
    }

    /// Every session's project and state.
    pub fn standings(&self) -> Vec<(&str, NodeState)> {
        let all = self.sessions.iter();
        all.map(|session| (&*session.project, session.state))
            .collect()
    }

    /// The most pressing state of a project's sessions.
    pub fn project_state(&self, project: &str) -> NodeState {
        let of_project = self.sessions.iter().filter(|s| s.project == project);
        let states = of_project.map(|session| session.state);
        states
            .min_by_key(|state| state.rank())
            .unwrap_or(NodeState::Done)
    }

    /// The sessions that wait for the user or failed, in the map's order.
    pub fn waiting(&self) -> impl Iterator<Item = &str> {
        let rows = self.columns.iter().flat_map(|column| &column.rows);
        rows.filter(|row| matches!(row.state, NodeState::Needs | NodeState::Failed))
            .map(|row| row.id.as_str())
    }

    /// The sessions that wait for the user, the one that waits longest first.
    pub fn asking(&self) -> impl Iterator<Item = &str> {
        self.waiting_since.keys().map(String::as_str)
    }

    /// Places everything, by what it measures. Every stack stays where it was
    /// as far as it can. The first time, the camera opens on the overview.
    pub fn lay_out(&mut self, sizes: &Sizes, now: f64) {
        let Size { w, h } = self.field;
        if w <= 0.0 {
            return;
        }
        let stacks: Vec<Stack> = self
            .columns
            .iter()
            .map(|column| Stack {
                key: column.key.clone(),
                head: sizes.of(&Node::Head(column.key.clone())),
                rows: column
                    .rows
                    .iter()
                    .map(|row| StackRow {
                        id: row.id.clone(),
                        depth: row.depth,
                        size: sizes.of(&Node::Card(row.id.clone())),
                    })
                    .collect(),
                fold: self
                    .folds(column)
                    .then(|| sizes.of(&Node::Fold(column.key.clone()))),
            })
            .collect();
        let room = (h - COMPOSER).max(200.0);
        let hub = sizes.of(&Node::Hub);
        let keep = self.placement.as_ref();
        self.placement = Some(place(w, room, hub, self.style.card, &stacks, keep));
        self.laid_out_at = now;
        if self.camera.is_none() {
            self.camera = self.live_view(None);
        }
        self.note_states(now);
    }

    /// Gathers what changed since the last placement for the camera.
    fn note_states(&mut self, now: f64) {
        let rows = self.columns.iter().flat_map(|column| &column.rows);
        let states: HashMap<String, NodeState> = rows
            .clone()
            .map(|row| (row.id.clone(), row.state))
            .collect();
        // The map opened, or its first sessions came.
        let opens = self.seen.is_empty();
        for row in rows {
            if row.state != NodeState::Needs {
                self.waiting_since.shift_remove(&row.id);
            } else if !self.waiting_since.contains_key(&row.id) {
                self.waiting_since.insert(row.id.clone(), now);
            }
            if opens {
                continue;
            }
            let was = self.seen.get(&row.id).copied();
            let mut note = |list: fn(&mut Changes) -> &mut Vec<String>| {
                let list = list(&mut self.changes);
                if !list.contains(&row.id) {
                    list.push(row.id.clone());
                }
            };
            if row.state == NodeState::Needs && was != Some(NodeState::Needs) {
                note(|changes| &mut changes.needs);
            }
            if row.state == NodeState::Failed && was != Some(NodeState::Failed) {
                note(|changes| &mut changes.failed);
            }
            if was.is_none() && row.state != NodeState::Done {
                note(|changes| &mut changes.fresh);
            }
            if was == Some(NodeState::Needs) && row.state != NodeState::Needs {
                note(|changes| &mut changes.resolved);
            }
        }
        let before = std::mem::replace(&mut self.seen, states);
        if opens {
            // The overview, never a question that waited already.
            self.step(&CameraEvent::Enter, now);
            return;
        }
        for (id, state) in before {
            if state == NodeState::Needs && !self.seen.contains_key(&id) {
                self.waiting_since.shift_remove(&id);
                if !self.changes.resolved.contains(&id) {
                    self.changes.resolved.push(id);
                }
            }
        }
        let c = &mut self.changes;
        let lists = [&c.needs, &c.failed, &c.fresh, &c.resolved];
        if lists.iter().any(|list| !list.is_empty()) {
            c.due = Some(now + wait::EVENT_BATCH);
        }
    }

    // ── The time ──

    /// Where the camera is: what is at `(x, y)` on the map shows at
    /// `(camera.0 + x * camera.2, camera.1 + y * camera.2)` in the view.
    pub fn camera(&self) -> Place {
        self.camera.unwrap_or((0.0, 0.0, 1.0))
    }

    /// Whether the camera flies somewhere.
    pub fn is_flying(&self) -> bool {
        self.flight.is_some()
    }

    /// Moves the camera with what it holds still in the view, which moved by
    /// `(dx, dy)` on the map. That isn't the user's doing.
    pub fn follow(&mut self, dx: f64, dy: f64) {
        if let Some((x, y, s)) = &mut self.camera {
            *x -= dx * *s;
            *y -= dy * *s;
        }
    }

    /// The part of the view where a card can be seen: between the toolbars and
    /// the composer.
    pub fn open_view(&self) -> Placed {
        Placed {
            x: 0.0,
            y: SAFE_TOP,
            w: self.field.w,
            h: self.view_h() - SAFE_TOP,
        }
    }

    /// Who has the camera.
    pub fn camera_base(&self) -> Base {
        self.policy.base
    }

    /// Moves on to `now`, `dt` seconds after the frame before. Says whether
    /// the camera moves, and so needs the next frame too.
    pub fn advance(&mut self, now: f64, dt: f64) -> bool {
        if self.changes.due.is_some_and(|due| due <= now) {
            let changes = std::mem::take(&mut self.changes);
            let event = CameraEvent::Changes {
                needs: changes.needs,
                failed: changes.failed,
                fresh: changes.fresh,
                resolved: changes.resolved,
            };
            self.step(&event, now);
        }
        if self.returned.take_if(|due| *due <= now).is_some() {
            self.step(&CameraEvent::Return, now);
        }
        if self.look_again <= now {
            self.look_again = now + LOOK_AGAIN;
            // Out of sight there is nothing to look at.
            if !self.behind {
                self.step(&CameraEvent::Tick, now);
            }
        }
        if self.behind {
            return false;
        }
        self.move_camera(now, dt.min(1.0 / 30.0));
        self.flight.is_some() || self.glide != (0.0, 0.0)
    }

    /// When [`advance`](Self::advance) is due while the camera rests.
    pub fn next_due(&self) -> f64 {
        let soon = [self.changes.due, self.returned].into_iter().flatten();
        soon.fold(self.look_again, f64::min)
    }

    fn move_camera(&mut self, now: f64, dt: f64) {
        let (x, y, s) = self.camera();
        if let Some(flight) = &self.flight {
            let (view, landed) = flight.at(now);
            let s = self.field.w / view.w;
            let x = self.field.w / 2.0 - view.cx * s;
            self.camera = Some((x, self.middle() - view.cy * s, s));
            if landed {
                self.flight = None;
            }
        } else if self.glide != (0.0, 0.0) {
            let frames = dt * 60.0;
            let (vx, vy) = self.glide;
            self.camera = Some((x + vx * frames, y + vy * frames, s));
            let slower = 0.92_f64.powf(frames);
            let (vx, vy) = (vx * slower, vy * slower);
            let stopped = vx.abs() < 0.15 && vy.abs() < 0.15;
            self.glide = if stopped { (0.0, 0.0) } else { (vx, vy) };
        }
    }

    // ── What the user is doing ──

    pub fn pointer_pressed(&mut self, now: f64) {
        self.hands.pressed = true;
        self.hands.input = now;
        self.flight = None;
    }

    pub fn pointer_released(&mut self) {
        self.hands.pressed = false;
    }

    /// The pointer moved over the map to `(x, y)`, with a button `pressed` or
    /// not.
    pub fn pointer_moved(&mut self, x: f64, y: f64, pressed: bool, now: f64) {
        let hands = &mut self.hands;
        hands.pressed &= pressed;
        if (x - hands.pointer_at.0).hypot(y - hands.pointer_at.1) < 4.0 {
            return;
        }
        hands.pointer_at = (x, y);
        hands.pointer = now;
        hands.input = now;
        if let Some((_, since)) = &mut hands.hover {
            *since = now;
        }
    }

    pub fn set_pointer_in(&mut self, inside: bool) {
        self.hands.pointer_in = inside;
        if !inside {
            self.hands.hover = None;
        }
    }

    /// What the pointer rests on.
    pub fn set_hover(&mut self, node: Option<Node>, now: f64) {
        self.hands.hover = node.map(|node| (node, now));
    }

    /// A key was pressed anywhere in the window.
    pub fn key_pressed(&mut self, now: f64) {
        self.hands.input = now;
    }

    /// A card's own list scrolled.
    pub fn card_scrolled(&mut self, now: f64) {
        self.hands.scrolled = now;
    }

    /// Whether a text field has the focus.
    pub fn set_typing(&mut self, typing: bool) {
        self.hands.typing = typing;
    }

    /// Whether text on the map is selected.
    pub fn set_selecting(&mut self, selecting: bool) {
        self.hands.selecting = selecting;
    }

    /// Whether the user asks for less motion.
    pub(super) fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
        if reduced {
            self.glide = (0.0, 0.0);
        }
    }

    /// Whether the window has the focus.
    pub fn set_focused(&mut self, focused: bool) {
        self.hands.focused = focused;
    }

    /// Whether the window can be seen.
    pub fn set_visible(&mut self, visible: bool, now: f64) {
        if std::mem::replace(&mut self.hands.visible, visible) == visible {
            return;
        }
        if visible {
            self.returned = Some(now + RETURN_DELAY);
        } else if let Some(flight) = &self.flight {
            // It lands at once: nothing moves while nobody looks.
            self.move_camera(now + flight.duration(), 0.0);
        }
    }

    /// Whether a page stands in front of the map.
    pub fn set_behind(&mut self, behind: bool) {
        self.behind = behind;
    }

    pub fn camera_mode(&self) -> CameraMode {
        self.mode
    }

    pub fn set_camera_mode(&mut self, mode: CameraMode) {
        self.mode = mode;
    }

    /// The card the user selected or opened, which holds the camera until
    /// they let it go with `None`.
    pub fn pick(&mut self, session_id: Option<String>) {
        self.picked = session_id;
    }

    // ── Moves the user makes ──

    /// Moves the map by `(dx, dy)`, px of the view. With `glide` it gets there
    /// smoothly, as for a mouse wheel's notches.
    pub fn pan(&mut self, dx: f64, dy: f64, glide: bool, now: f64) {
        let (x, y, s) = self.camera();
        self.move_to((x + dx, y + dy, s), glide, Mover::User, now);
    }

    /// A drag ended while it moved by `(vx, vy)` a frame: the map carries on a
    /// little.
    pub fn flick(&mut self, vx: f64, vy: f64) {
        if !self.reduced {
            self.glide = (vx, vy);
        }
    }

    /// The pointer went down on the map: a flick under way ends.
    pub fn hold(&mut self) {
        self.glide = (0.0, 0.0);
    }

    /// Zooms to `zoom` around the point `(x, y)` of the view.
    pub fn zoom_at(&mut self, x: f64, y: f64, zoom: f64, glide: bool, now: f64) {
        let (cx, cy, s) = self.camera();
        let k = clamp_zoom(zoom) / s;
        let to = (x - (x - cx) * k, y - (y - cy) * k, s * k);
        self.move_to(to, glide, Mover::User, now);
    }

    /// Zooms by `factor` around the middle ([`ZOOM_STEP`] for a key).
    pub fn zoom_by(&mut self, factor: f64, now: f64) {
        let zoom = self.camera().2 * factor;
        self.zoom_at(self.field.w / 2.0, self.middle(), zoom, true, now);
    }

    /// Zooms to 100 %.
    pub fn zoom_full(&mut self, now: f64) {
        self.zoom_at(self.field.w / 2.0, self.middle(), 1.0, true, now);
    }

    /// Shows the whole map.
    pub fn fit(&mut self, now: f64) {
        if let Some(view) = self.whole_view() {
            self.move_to(view, true, Mover::User, now);
        }
    }

    /// Shows the hub and every stack on one side of it.
    pub fn fit_side(&mut self, side: Side, now: f64) {
        let Some(placement) = &self.placement else {
            return;
        };
        let stacks = self.columns.iter();
        let on_side = stacks.filter(|column| placement.sides.get(&column.key) == Some(&side));
        let boxes = on_side.flat_map(|column| stack_boxes(placement, column));
        if let Some(bounds) = bounds(boxes.chain([placement.hub])) {
            let zoom = self.zoom_to_hold(bounds).clamp(0.5, 1.0);
            self.move_to(self.framed(bounds, zoom), true, Mover::User, now);
        }
    }

    /// Shows a whole project: every stack it has.
    pub fn fit_project(&mut self, project: &str, now: f64) {
        let Some(placement) = &self.placement else {
            return;
        };
        let stacks = self.columns.iter().filter(|c| c.project == project);
        let Some(bounds) = bounds(stacks.flat_map(|column| stack_boxes(placement, column))) else {
            return;
        };
        let mut zoom = clamp_zoom(self.zoom_to_hold(bounds).min(1.0));
        if zoom < 0.7 {
            zoom = clamp_zoom(((self.field.w - 80.0) / bounds.w).min(1.0));
        }
        self.move_to(self.framed(bounds, zoom), true, Mover::User, now);
    }

    /// Shows the hub and the cards of `sessions`.
    pub fn fit_sessions(&mut self, sessions: &[String], now: f64) {
        let Some(placement) = &self.placement else {
            return;
        };
        let cards = sessions.iter().filter_map(|id| placement.rows.get(id));
        let seen = cards.map(|card| Placed {
            h: card.h.min(CARD_SEEN),
            ..*card
        });
        let Some(cards) = bounds(seen) else {
            return;
        };
        if let Some(bounds) = bounds([cards, placement.hub]) {
            let zoom = self.zoom_to_hold(bounds).clamp(0.45, 1.0);
            self.move_to(self.framed(bounds, zoom), true, Mover::User, now);
        }
    }

    /// Brings a node into view, moving only as far as that takes: the camera
    /// stays where it is for one that is well inside.
    pub fn reveal(&mut self, node: &Node, now: f64) {
        const MARGIN: f64 = 48.0;
        let Some(shown) = self.placement.as_ref().and_then(|p| placed(p, node)) else {
            return;
        };
        let (x, y, s) = self.camera();
        if s < 0.7 {
            self.focus(node, 0.0, now);
            return;
        }
        let (left, right) = (MARGIN, self.field.w - MARGIN);
        let (top, bottom) = (SAFE_TOP + MARGIN, self.view_h() - MARGIN);
        // As far as from `start`..`end` to inside `from`..`to`, its start
        // first.
        let into = |start: f64, end: f64, from: f64, to: f64| {
            if start < from {
                from - start
            } else if end > to {
                to - end
            } else {
                0.0
            }
        };
        let (x0, y0) = (x + shown.x * s, y + shown.y * s);
        let dx = into(x0, x0 + shown.w * s, left, right);
        let dy = into(y0, y0 + (shown.h * s).min(bottom - top), top, bottom);
        if dx.abs() >= 1.0 || dy.abs() >= 1.0 {
            self.move_to((x + dx, y + dy, s), true, Mover::User, now);
        }
    }

    /// Shows one node closely, with the hub where both fit. `grows` is what a
    /// card that is still opening will grow by.
    pub fn focus(&mut self, node: &Node, grows: f64, now: f64) {
        self.focus_as(node, grows, Mover::User, now);
    }

    /// Shows the hub, and hands the camera back.
    pub fn center_hub(&mut self, now: f64) {
        self.picked = None;
        let Some(hub) = self.placement.as_ref().map(|placement| placement.hub) else {
            return;
        };
        let zoom = self.camera().2.clamp(0.7, 1.0);
        let x = self.field.w / 2.0 - (hub.x + hub.w / 2.0) * zoom;
        let y = self.middle() - (hub.y + HUB_MIDDLE) * zoom;
        self.move_to((x, y, zoom), true, Mover::Auto, now);
        self.hands.steered = f64::NEG_INFINITY;
        self.policy.base = Base::Overview;
        self.policy.attending = None;
        self.policy.answered_at = None;
    }

    /// Shows the hub and every agent at work.
    pub fn show_work(&mut self, now: f64) {
        if let Some(view) = self.live_frame() {
            self.move_to(view, true, Mover::Auto, now);
        }
    }

    /// Hands the camera back: it shows what waits, or the work.
    pub fn recenter(&mut self, now: f64) {
        self.picked = None;
        self.hands.steered = f64::NEG_INFINITY;
        self.step(&CameraEvent::Recenter, now);
    }

    // ── The camera ──

    /// The height left above the composer.
    fn view_h(&self) -> f64 {
        (self.field.h - self.covered).max(200.0)
    }

    /// The middle of the room between the toolbars and the composer.
    fn middle(&self) -> f64 {
        SAFE_TOP + (self.view_h() - SAFE_TOP) / 2.0
    }

    /// The height something framed may take.
    fn room(&self) -> f64 {
        self.view_h() - SAFE_TOP - AIR
    }

    fn view_of(&self, (x, y, s): Place) -> View {
        View {
            cx: (self.field.w / 2.0 - x) / s,
            cy: (self.middle() - y) / s,
            w: self.field.w / s,
        }
    }

    /// Where a move really lands: the zoom in its range, and some of the map
    /// always in view.
    fn clamped(&self, (x, y, s): Place) -> Place {
        const SOME: f64 = 120.0;
        let (w, h) = match &self.placement {
            Some(placement) => (placement.width, placement.height),
            None => (0.0, 0.0),
        };
        let s = clamp_zoom(s);
        (
            x.max(SOME - w * s).min(self.field.w - SOME),
            y.max(SOME - h * s).min(self.field.h - SOME),
            s,
        )
    }

    fn move_to(&mut self, to: Place, animate: bool, mover: Mover, now: f64) {
        let from = self.camera();
        let to = self.clamped(to);
        match mover {
            Mover::User => {
                self.hands.steered = now;
                self.hands.input = now;
                self.policy.decide(&CameraEvent::Steer, &Moment::at(now));
            }
            Mover::Auto => {
                let near = (to.0 - from.0).abs() < 24.0
                    && (to.1 - from.1).abs() < 24.0
                    && (to.2 - from.2).abs() < 0.02;
                if self.flight.is_none() && near {
                    return;
                }
            }
        }
        self.glide = (0.0, 0.0);
        if animate {
            let (from, to) = (self.view_of(from), self.view_of(to));
            self.flight = Some(Flight::plan(from, to, mover, now, self.reduced));
        } else {
            self.flight = None;
            self.camera = Some(to);
        }
    }

    /// What an automatic move zooms to. It keeps the zoom there is and only
    /// pans, unless what it shows no longer fits, can't be read, or has shrunk
    /// far into the view: a camera that seeks the perfect zoom every time
    /// pumps in and out.
    fn steady(&self, want: f64) -> f64 {
        let is = self.camera().2;
        let reads = is < READ_ZOOM && want >= READ_ZOOM;
        if want < is - 0.001 || reads || want > is * 1.3 {
            whole_step(want)
        } else {
            is
        }
    }

    /// The largest zoom that shows all of `bounds`.
    fn zoom_to_hold(&self, bounds: Placed) -> f64 {
        ((self.field.w - 80.0) / bounds.w).min(self.room() / bounds.h)
    }

    /// `bounds` at `zoom`, in the middle, or from its top where it is too tall.
    fn framed(&self, bounds: Placed, zoom: f64) -> Place {
        let y = if bounds.h * zoom <= self.room() {
            self.middle() - (bounds.y + bounds.h / 2.0) * zoom
        } else {
            SAFE_TOP - bounds.y * zoom
        };
        let x = self.field.w / 2.0 - (bounds.x + bounds.w / 2.0) * zoom;
        (x, y, zoom)
    }

    /// The whole map, centred on what it holds: the stage around that is at
    /// least as wide as the view.
    fn whole_view(&self) -> Option<Place> {
        let placement = self.placement.as_ref()?;
        let maps = [&placement.heads, &placement.rows, &placement.folds];
        let boxes = maps.into_iter().flat_map(|map| map.values().copied());
        let bounds = bounds(boxes.chain([placement.hub]))?;
        let wide = (self.field.w - 48.0) / bounds.w;
        let zoom = clamp_zoom(FIT_MAX.min(wide).min(self.room() / bounds.h));
        Some(self.framed(bounds, zoom))
    }

    /// The heads and cards of everything still at work.
    fn live_boxes(&self) -> Vec<Placed> {
        let Some(placement) = &self.placement else {
            return Vec::new();
        };
        let mut boxes = Vec::new();
        for column in &self.columns {
            let live = column.rows.iter().filter(|r| r.state != NodeState::Done);
            for row in live {
                boxes.extend(placement.rows.get(&row.id));
                boxes.extend(placement.heads.get(&column.key));
            }
        }
        boxes
    }

    /// The overview: the hub and every agent still at work, or the whole map
    /// with none.
    fn live_view(&self, zoom: Option<f64>) -> Option<Place> {
        let placement = self.placement.as_ref()?;
        let live = self.live_boxes();
        if live.is_empty() {
            return self.whole_view();
        }
        let bounds = bounds(live.into_iter().chain([placement.hub]))?;
        let zoom = zoom.unwrap_or_else(|| self.zoom_to_hold(bounds).clamp(0.5, 1.0));
        Some(self.framed(bounds, zoom))
    }

    /// The overview at a zoom the camera is willing to keep.
    fn live_frame(&self) -> Option<Place> {
        let (_, _, zoom) = self.live_view(None)?;
        self.live_view(Some(clamp_zoom(self.steady(zoom))))
    }

    fn focus_as(&mut self, node: &Node, grows: f64, mover: Mover, now: f64) {
        let Some(placement) = &self.placement else {
            return;
        };
        let Some(mut shown) = placed(placement, node) else {
            return;
        };
        shown.h += grows.max(0.0);
        let room = self.room();
        let across = self.field.w - 80.0;
        if *node != Node::Hub {
            // With the hub's mark and its name, so the way back is in sight.
            let hub = Placed {
                h: HUB_MIDDLE * 2.0 + 30.0,
                ..placement.hub
            };
            if let Some(both) = bounds([shown, hub]) {
                if (across / both.w).min(room / both.h).min(1.0) >= 0.6 {
                    shown = both;
                }
            }
        }
        // An automatic move stays close enough to read a card.
        let least = match mover {
            Mover::Auto => 0.8,
            Mover::User => 0.6,
        };
        let want = (across / shown.w).min((room / shown.h).max(least)).min(1.0);
        let zoom = clamp_zoom(match mover {
            Mover::Auto => self.steady(want),
            Mover::User => whole_step(want),
        });
        let (x, mut y, zoom) = self.framed(shown, zoom);
        if shown.h * zoom <= room {
            // Clear of the composer by the air too.
            y -= AIR / 2.0;
        }
        self.move_to((x, y, zoom), true, mover, now);
    }

    /// Lets the policy decide on `event`, and flies where it says.
    fn step(&mut self, event: &CameraEvent, now: f64) {
        let moment = self.moment(now);
        let frame = self.policy.decide(event, &moment);
        if self.mode == CameraMode::Still {
            return;
        }
        match frame {
            // Keeping the fleet in view, it shows what needs the user where it
            // stands.
            Some(Frame::Card(id)) if self.mode == CameraMode::Follow => {
                self.focus_as(&Node::Card(id), 0.0, Mover::Auto, now);
            }
            Some(_) => {
                if let Some(view) = self.live_frame() {
                    self.move_to(view, true, Mover::Auto, now);
                }
            }
            None => {}
        }
    }

    fn moment(&self, now: f64) -> Moment {
        let hands = &self.hands;
        let rests = |(_, since): &(Node, f64)| now - since >= wait::HOVER_READ;
        let reading = hands.hover.as_ref().is_some_and(rests)
            || now - hands.scrolled < wait::READ_GRACE
            || hands.typing
            || hands.selecting
            || self.picked.is_some();
        let steering = hands.pressed || now - hands.steered < wait::STEER_QUIET;
        let idle_for = now - hands.input;
        let busy = hands.focused && hands.pointer_in && now - hands.pointer < wait::POINTER_QUIET;
        let ambient = hands.visible && (!hands.focused || idle_for >= wait::AMBIENT_IDLE);

        let live = self.live_boxes();
        let on_screen: Vec<Placed> = live.iter().map(|b| self.on_screen(b)).collect();
        let (w, h) = (self.field.w, self.view_h());
        let any_in = on_screen
            .iter()
            .any(|b| b.x + b.w > 0.0 && b.x < w && b.y + b.h > SAFE_TOP && b.y < h);
        let clipped = on_screen.iter().any(|b| {
            b.x < -24.0 || b.x + b.w > w + 24.0 || b.y < SAFE_TOP - 24.0 || b.y + b.h > h + 24.0
        });
        let small = bounds(on_screen.iter().copied())
            .is_some_and(|b| b.w < w * 0.4 && b.h < (h - SAFE_TOP) * 0.4);
        // The window or the map changed size since the overview was framed.
        let drift = self
            .live_frame()
            .is_some_and(|wants| drifted(self.camera(), self.clamped(wants), w, h));

        let mut waiting: Vec<(&String, f64)> = self
            .waiting_since
            .iter()
            .map(|(id, at)| (id, *at))
            .collect();
        waiting.sort_by(|a, b| a.1.total_cmp(&b.1));
        Moment {
            now,
            may_move: self.mode != CameraMode::Still
                && hands.visible
                && !steering
                && !reading
                && (ambient || !busy),
            reading,
            idle_for,
            waiting: waiting.into_iter().map(|(id, _)| id.clone()).collect(),
            in_view: self.in_view(),
            live_out_of_view: !live.is_empty() && !any_in,
            overview_stale: clipped || small || drift,
            layout_still: now - self.laid_out_at,
        }
    }

    /// Where a card shows in the view, as far as it counts.
    fn on_screen(&self, card: &Placed) -> Placed {
        let (x, y, s) = self.camera();
        Placed {
            x: x + card.x * s,
            y: y + card.y * s,
            w: card.w * s,
            h: card.h.min(CARD_SEEN) * s,
        }
    }

    /// The cards fully in view at a zoom they can be read at.
    fn in_view(&self) -> HashSet<String> {
        let Some(placement) = &self.placement else {
            return HashSet::new();
        };
        if self.camera().2 < READ_ZOOM {
            return HashSet::new();
        }
        let shows = |card: &Placed| {
            let b = self.on_screen(card);
            b.x >= 0.0
                && b.x + b.w <= self.field.w
                && b.y >= SAFE_TOP - 4.0
                && b.y + b.h <= self.view_h() + 4.0
        };
        let cards = placement.rows.iter().filter(|(_, card)| shows(card));
        cards.map(|(id, _)| id.clone()).collect()
    }
}

fn clamp_zoom(zoom: f64) -> f64 {
    zoom.clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Automatic moves land on whole steps, so two that show the same ask for the
/// same zoom.
fn whole_step(zoom: f64) -> f64 {
    (zoom * 20.0).round() / 20.0
}

pub(super) fn placed(placement: &Placement, node: &Node) -> Option<Placed> {
    match node {
        Node::Hub => Some(placement.hub),
        Node::Head(key) => placement.heads.get(key).copied(),
        Node::Card(id) => placement.rows.get(id).copied(),
        Node::Fold(key) => placement.folds.get(key).copied(),
    }
}

/// The boxes of a stack: its head, its cards and its fold.
fn stack_boxes<'a>(
    placement: &'a Placement,
    column: &'a TreeColumn,
) -> impl Iterator<Item = Placed> + 'a {
    let rows = column
        .rows
        .iter()
        .filter_map(|row| placement.rows.get(&row.id));
    let ends = [
        placement.heads.get(&column.key),
        placement.folds.get(&column.key),
    ];
    rows.chain(ends.into_iter().flatten()).copied()
}

/// The smallest box around `boxes`.
fn bounds(boxes: impl IntoIterator<Item = Placed>) -> Option<Placed> {
    boxes.into_iter().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Placed {
            x,
            y,
            w: (a.x + a.w).max(b.x + b.w) - x,
            h: (a.y + a.h).max(b.y + b.h) - y,
        }
    })
}
