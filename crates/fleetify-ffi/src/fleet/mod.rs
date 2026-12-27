//! Fleet's map. Swift holds one while it shows it: it draws what the map says
//! it looks like, gives it frames while something moves, and passes on what the
//! pointer and the keys do. All of that happens on its main thread, and what
//! the map is drawn from is followed here.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use fleetify_viewmodel::fleet::answer::Keyed;
use fleetify_viewmodel::fleet::edges::EdgeChip;
use fleetify_viewmodel::fleet::face::{
    servers_of, text_size, Activity, Face, Room, Told, OPEN_TEXT, ROOM,
};
use fleetify_viewmodel::fleet::layout::{Side, Size, TreeColumn};
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::pace;
use fleetify_viewmodel::fleet::selection::numbered;
use fleetify_viewmodel::fleet::stage::{self, fold_text, Button, MapKey, Spot, CARD_H, HUB_HINT};
use fleetify_viewmodel::fleet::wires::Wires;

use crate::core::Core;
use below::Below;
use card::FleetCard;
use dive::Fore;
use following::Follower;
use own::Own;
use planner::Planning;
use state::{
    counted, FleetBox, FleetCamera, FleetCardSpot, FleetChip, FleetCursor, FleetDrawing, FleetFold,
    FleetHand, FleetHead, FleetHub, FleetHubBar, FleetKey, FleetMeanwhile, FleetNode, FleetOpening,
    FleetSide, FleetStir, FleetWiring,
};
use top::Top;

pub(crate) mod below;
pub(crate) mod card;
pub(crate) mod control;
pub(crate) mod dive;
pub(crate) mod following;
pub(crate) mod open;
pub(crate) mod own;
pub(crate) mod panel;
pub(crate) mod planner;
pub(crate) mod state;
pub(crate) mod top;
pub(crate) mod welcome;
pub(crate) mod work;

/// Measures texts for the map, which can't do it without a UI.
#[uniffi::export(with_foreign)]
pub trait FleetRuler: Send + Sync {
    /// How wide the text is in the system's font, px, at the size of a
    /// project's name: semibold, or as its count.
    fn head(&self, text: String, is_bold: bool) -> f64;

    /// The same for the text of a chip.
    fn chip(&self, text: String) -> f64;
}

type Ruler = Box<dyn Fn(&str, bool) -> f64 + Send>;
type Stage = stage::Stage<Ruler>;

/// The keys that jump to a card go to nine of them.
const NUMBERS: usize = 9;

/// See the module's words. After each call that does something to it,
/// [`stirred`](FleetMap::stirred) says what is left to do.
#[derive(uniffi::Object)]
pub struct FleetMap {
    seat: Mutex<Seat>,
    follower: Follower,
    ruler: Arc<dyn FleetRuler>,
    pub(crate) own: Arc<Own>,
    /// Takes the user's goals.
    pub(crate) planning: Arc<Planning>,
}

struct Seat {
    stage: Stage,
    wires: Wires,
    /// What the cards say, for the second and the room it was made for.
    faces: HashMap<String, Arc<Face>>,
    is_stale: bool,
    /// The clock that they show.
    clock: i64,
    /// What Swift was told of them.
    told: HashMap<String, FleetCard>,
    /// Those that are open, or were.
    cards: HashMap<String, open::Card>,
    /// An answer that was picked with a key, which Enter sends.
    keyed: Option<Keyed>,
    /// The session that a key answered.
    answered: Option<String>,
    top: Top,
    below: Below,
    fore: Fore,
}

/// Now, in Unix milliseconds.
pub(crate) fn unix_now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

impl FleetMap {
    pub(crate) fn open(core: &Core, ruler: Arc<dyn FleetRuler>, reduced: bool) -> Self {
        let measures = ruler.clone();
        let measures: Ruler = Box::new(move |text, is_bold| measures.head(text.into(), is_bold));
        let mut stage = Stage::new(&core.locale, reduced, measures);
        let camera = core.remembered.get().camera;
        stage.map.set_camera_mode(camera.into());
        Self {
            seat: Mutex::new(Seat {
                stage,
                wires: Wires::default(),
                faces: HashMap::new(),
                is_stale: true,
                clock: 0,
                told: HashMap::new(),
                cards: HashMap::new(),
                keyed: None,
                answered: None,
                top: Top::new(),
                below: Below::default(),
                fore: Fore::default(),
            }),
            follower: Follower::start(core),
            ruler,
            own: core.fleets_own.clone(),
            planning: core.planning.clone(),
        }
    }

    fn seat(&self) -> MutexGuard<'_, Seat> {
        // Whole between any two calls, whoever panicked with it.
        self.seat.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with_stage<T>(&self, what: impl FnOnce(&mut Stage) -> T) -> T {
        what(&mut self.seat().stage)
    }

    fn chip(&self, stage: &Stage, chip: &EdgeChip) -> FleetChip {
        let name = chip.sessions.first().map(|id| stage.title_of(id));
        let name = name.unwrap_or_default().to_owned();
        let others = chip.sessions.len().saturating_sub(1);
        let more = (others > 0).then(|| format!("+{others}"));
        let wide = |text: &str| self.ruler.chip(text.to_owned()).ceil();
        let width = EdgeChip::width(wide(&name), more.as_deref().map(wide));
        FleetChip {
            edge: chip.edge.into(),
            sessions: chip.sessions.clone(),
            name,
            more,
            is_failed: chip.is_failed,
            middle: chip.middle(width, stage.chip_view()).into(),
            width,
        }
    }
}

#[uniffi::export]
impl FleetMap {
    // ── What it is drawn from ──

    /// Returns once there is something new for [`look`](Self::look). False once
    /// the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        self.follower.board.news().await
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.follower.board.end();
    }

    /// Takes what is new.
    pub fn look(&self) {
        let mut seat = self.seat();
        let seat = &mut *seat;
        let facts = self.follower.board.facts();
        let (sessions, tree) = (facts.sessions.clone(), facts.tree.clone());
        seat.is_stale = true;
        let known: HashSet<&str> = sessions.iter().map(|session| &*session.id).collect();
        seat.told.retain(|id, _| known.contains(&**id));
        seat.fore
            .front
            .keep(&mut seat.stage, |id| known.contains(id));
        // The figures follow a turn that starts or ends.
        if seat.stage.set_sessions(sessions, tree) {
            self.follower.measure(false);
        }
        seat.top.take(&facts, &seat.stage);
        seat.below.is_due();
        seat.fore.is_due = true;
    }

    // ── How it looks ──

    /// What is left to do since this was asked last.
    pub fn stirred(&self) -> FleetStir {
        let mut seat = self.seat();
        let seat = &mut *seat;
        let mut stirred = seat.stage.stirred();
        // From inside of an agent the user goes on into the next one.
        if stirred.selects && seat.is_dived() {
            seat.dive_selected();
            let more = seat.stage.stirred();
            stirred.redraws |= more.redraws;
            stirred.moves |= more.moves;
        }
        if let Some(says) = stirred.says {
            seat.top.say(says);
        }
        FleetStir {
            answered: seat.answered.take(),
            redraws: stirred.redraws,
            moves: stirred.moves,
            top: seat.top.news(&seat.stage),
            below: self.below(seat, stirred.redraws),
            front: self.fore(seat, stirred.redraws),
        }
    }

    /// The map but for its lines, as it is now.
    pub fn drawing(&self) -> FleetDrawing {
        let mut seat = self.seat();
        let seat = &mut *seat;
        let camera = seat.stage.map.camera();
        let now = seat.stage.now();
        let text = text_size(camera.2);
        self.read_faces(seat);
        self.read_works(seat);
        let faces = seat.new_faces(Room::of(text, ROOM), camera, now);
        let works = seat.new_works(camera, now);
        let stage = &seat.stage;
        let chips = stage.chips();
        FleetDrawing {
            camera: FleetCamera {
                x: camera.0,
                y: camera.1,
                zoom: camera.2,
            },
            text,
            hub: seat.spot(&Node::Hub, camera, now),
            heads: seat.heads(camera, now),
            folds: seat.folds(camera, now),
            cards: seat.cards(text, camera, now),
            faces,
            works,
            unfolded: stage.unfolded().map(str::to_owned).collect(),
            cursor: seat.cursor(camera.2),
            chips: chips.iter().map(|chip| self.chip(stage, chip)).collect(),
            up: stage.way_up().map(Into::into),
            station: seat.station(),
            meanwhile: stage.meanwhile.map(|all| FleetMeanwhile {
                needs: counted(all.needs),
                failed: counted(all.failed),
                finished: counted(all.finished),
            }),
            hand: match &stage.hover {
                _ if stage.is_dragging() => FleetHand::Closed,
                None | Some(Spot::Body(_)) => FleetHand::Open,
                Some(_) => FleetHand::Points,
            },
            hint: (stage.hover == Some(Spot::Node(Node::Hub))).then(|| HUB_HINT.to_owned()),
        }
    }

    /// Its lines, as they are now.
    pub fn wiring(&self) -> FleetWiring {
        let mut seat = self.seat();
        let Seat { stage, wires, .. } = &mut *seat;
        let look = wires.at(stage, stage.now());
        let hub = stage.place(&Node::Hub).map(|at| FleetHub {
            middle: (at.x + at.w / 2.0, at.y + at.h / 2.0).into(),
            scale: look.hub.scale,
            opacity: f64::from(look.hub.opacity),
            bars: look
                .hub
                .bars
                .iter()
                .map(|(width, y, opacity)| FleetHubBar {
                    width: *width,
                    y: *y,
                    opacity: f64::from(*opacity),
                })
                .collect(),
            word: f64::from(look.hub.word),
            glow: f64::from(look.hub.glow),
        });
        FleetWiring {
            strokes: look.strokes.into_iter().map(Into::into).collect(),
            stations: look.stations.into_iter().map(Into::into).collect(),
            hub,
            is_moving: wires.is_moving(),
            breathes: stage.is_working() && !stage.is_reduced(),
        }
    }

    // ── Time ──

    /// Moves on by a frame. False once nothing moves any more.
    pub fn frame(&self) -> bool {
        let seat = &mut *self.seat();
        seat.fore.front.frame(&mut seat.stage)
    }

    /// Sees to what is due without a frame. Swift calls it a few times a second.
    pub fn look_around(&self) {
        let mut seat = self.seat();
        seat.stage.look_around(unix_now());
        seat.top.tick();
    }

    /// The window came into sight or went out of it. True when the map has to
    /// [`greet`](Self::greet) the user.
    pub fn set_visible(&self, is_visible: bool) -> bool {
        let is_hidden = &self.follower.board.is_hidden;
        let was_hidden = is_hidden.swap(!is_visible, Ordering::Relaxed);
        let was_away = self.with_stage(|stage| stage.set_visible(is_visible));
        if is_visible && was_hidden {
            self.follower.measure(true);
        }
        was_away
    }

    /// Shows what happened while the window was out of sight.
    pub fn greet(&self) {
        self.with_stage(Stage::greet);
    }

    /// Takes that away again.
    pub fn end_greeting(&self) {
        self.with_stage(Stage::end_greeting);
    }

    /// Whether the window is the one that is used.
    pub fn set_focused(&self, is_focused: bool) {
        self.with_stage(|stage| stage.map.set_focused(is_focused));
    }

    pub fn set_reduced(&self, is_reduced: bool) {
        self.with_stage(|stage| stage.set_reduced(is_reduced));
    }

    /// How large the map's view is.
    pub fn set_field(&self, width: f64, height: f64) {
        self.with_stage(|stage| {
            stage.set_field(Size {
                w: width,
                h: height,
            });
        });
    }

    // ── The pointer, whose places are from the view's corner ──

    /// A button was pressed. The middle one only drags.
    pub fn pressed(&self, is_middle: bool, x: f64, y: f64) {
        self.with_stage(|stage| stage.pressed(button(is_middle), (x, y)));
    }

    /// The pointer moved, with a button held down or not.
    pub fn moved(&self, x: f64, y: f64, is_held: bool) {
        self.with_stage(|stage| stage.moved((x, y), is_held));
    }

    /// The pointer left the map.
    pub fn left(&self) {
        self.with_stage(Stage::left);
    }

    /// A button was let go, as the `count`th click in a row. `picks` when the
    /// card is to join those that are picked.
    pub fn released(&self, is_middle: bool, x: f64, y: f64, count: u32, picks: bool) {
        self.with_stage(|stage| {
            let click = stage.released(button(is_middle), (x, y), count as usize, picks);
            if let Some(click) = click {
                stage.click(click);
            }
        });
    }

    /// Moves the map by so many px. A wheel goes in notches, which the camera
    /// makes one move of.
    pub fn scrolled(&self, dx: f64, dy: f64, is_notch: bool) {
        self.with_stage(|stage| stage.scrolled(dx, dy, is_notch));
    }

    /// Makes the map `factor` times as large around the pointer.
    pub fn zoomed(&self, x: f64, y: f64, factor: f64) {
        self.with_stage(|stage| stage.zoomed((x, y), factor));
    }

    /// Does what a click on a node does.
    pub fn press(&self, node: FleetNode) {
        self.with_stage(|stage| stage.press(&node.into()));
    }

    /// Goes to the next of these sessions, after the one that is selected.
    pub fn next_of(&self, sessions: Vec<String>) {
        self.with_stage(|stage| stage.next_of(&sessions));
    }

    /// Goes where the way up leads.
    pub fn go_up(&self) {
        self.with_stage(Stage::go_up);
    }

    /// Goes back to the hub and lets the camera follow the work again.
    pub fn recenter(&self) {
        self.with_stage(Stage::recenter);
    }

    // ── The keyboard ──

    /// A key was pressed, by what it types, and by its name where that says
    /// more: `up`, `down`, `left`, `right`, `backspace`, `enter`, `tab`,
    /// `backtab`, `space`. It `repeats` while it is held down.
    pub fn key(&self, typed: String, name: String, with_command: bool, repeats: bool) -> FleetKey {
        let mut seat = self.seat();
        let seat = &mut *seat;
        if with_command {
            let is_dived = seat.is_dived();
            match (&*typed, &*name) {
                (_, "enter") if !is_dived => seat.dive_selected(),
                ("f", _) => {
                    seat.surface();
                    return FleetKey::Finds;
                }
                _ => return FleetKey::Unused,
            }
            return FleetKey::Used;
        }
        if let "tab" | "backtab" = &*name {
            seat.stage.step_waiting(name == "tab");
            return FleetKey::Used;
        }
        if seat.is_dived() {
            return self.key_inside(seat, &typed, &name, repeats);
        }
        seat.stage.stop_bringing();
        let mut done = FleetKey::Used;
        match (&*typed, &*name) {
            ("a" | "A" | "d" | "D" | "r" | "R", _) | (_, "enter") if repeats => {}
            ("a" | "A", _) => self.permit_selected(seat, true, false),
            ("d" | "D", _) => self.permit_selected(seat, false, false),
            ("r" | "R", _) => done = seat.reply_here(),
            ("o", _) => seat.dive_selected(),
            ("O", _) => done = seat.opens(),
            ("c" | "C", _) => seat.stage.toggle_all(),
            ("l" | "L" | "?", _) if repeats => {}
            ("l" | "L", _) => seat.top.toggle_feed(),
            ("?", _) => seat.top.toggle_keys(),
            ("/", _) => done = FleetKey::Finds,
            (_, "enter") => {
                if !self.send_picked(seat) {
                    done = seat.enter();
                }
            }
            (_, "space") => seat.stage.toggle_selected(),
            _ => match MapKey::of(&typed, &name) {
                Some(MapKey::Number(number)) if self.pick_answer(seat, number) => {}
                Some(key) => seat.stage.key(key),
                None => return FleetKey::Unused,
            },
        }
        seat.stage.key_used();
        done
    }

    /// Escape was pressed. False when there is nothing to let go of.
    pub fn escape(&self) -> bool {
        let mut seat = self.seat();
        seat.surface() || seat.top.close_keys() || seat.stage.escape()
    }

    /// The keyboard came back to the map from the composer.
    pub fn took_keyboard(&self) {
        let mut seat = self.seat();
        seat.stage.keyboard = true;
        seat.is_stale = true;
    }
}

impl FleetMap {
    /// Has the cards say what there is to say now, where that may be something
    /// new.
    fn read_faces(&self, seat: &mut Seat) {
        let clock = seat.stage.clock();
        if !std::mem::take(&mut seat.is_stale) && seat.clock == clock {
            return;
        }
        seat.clock = clock;
        seat.work_is_due();
        let facts = self.follower.board.facts();
        let known = self.follower.servers.borrow();
        let (idle, now) = (Activity::default(), unix_now());
        let stage = &seat.stage;
        let faces = stage.sessions().iter().map(|session| {
            let id = &session.id;
            let attached = facts.attached.get(id).map_or(&[][..], Vec::as_slice);
            let told = Told {
                session,
                state: stage.state_of(id),
                activity: facts.activities.get(id).map_or(&idle, |of| &**of),
                metrics: facts.metrics.sessions.get(id),
                read_at: facts.metrics_at,
                servers: servers_of(session, attached, &known.servers),
            };
            (id.clone(), Arc::new(Face::of(told, now)))
        });
        seat.faces = faces.collect();
    }
}

type Camera = (f64, f64, f64);

impl Seat {
    /// The page of the session that is selected.
    fn opens(&self) -> FleetKey {
        self.selected()
            .map_or(FleetKey::Used, |session_id| FleetKey::Opens { session_id })
    }

    /// Goes into what is selected.
    fn enter(&mut self) -> FleetKey {
        let stage = &mut self.stage;
        match stage.selection.current().cloned() {
            None => stage.step_waiting(true),
            Some(Node::Head(key)) => stage.fit_project(&key),
            Some(Node::Fold(key)) => stage.toggle_finished(&key),
            Some(Node::Hub) => return self.talk_to_fleet(),
            Some(Node::Card(_)) => self.dive_selected(),
        }
        FleetKey::Used
    }

    /// Where a node is drawn, or `None` for one that isn't to be seen.
    fn spot(&self, node: &Node, camera: Camera, now: f64) -> Option<state::FleetSpot> {
        self.stage.drawn(node, camera, now)?;
        let drawn = self.stage.drawn_on_map(node, camera.2, now)?;
        Some(state::FleetSpot::new(drawn, self.stage.is_kept(node)))
    }

    fn columns(&self) -> &[TreeColumn] {
        self.stage.map.columns()
    }

    /// What the cards in sight say that Swift doesn't know yet.
    fn new_faces(&mut self, room: Room, camera: Camera, now: f64) -> Vec<FleetCard> {
        let mut new = Vec::new();
        for id in self
            .columns()
            .iter()
            .flat_map(|c| &c.rows)
            .map(|row| &row.id)
        {
            let is_seen = self.stage.drawn(&Node::Card(id.clone()), camera, now);
            let Some(face) = self.faces.get(id).filter(|_| is_seen.is_some()) else {
                continue;
            };
            // An open card tells the rest under its face.
            let room = if self.is_open(id) {
                Room::default()
            } else {
                room
            };
            let card = FleetCard::of(id, face, room, self.hint_of(id));
            if self.told.get(id) != Some(&card) {
                new.push(card);
            }
        }
        self.told
            .extend(new.iter().map(|card| (card.id.clone(), card.clone())));
        new
    }

    fn is_open(&self, id: &str) -> bool {
        self.stage.unfold(id).is_some_and(|unfold| unfold.is_open)
    }

    /// How far a card is open, if it is at all. `text` is how large the text
    /// of a closed one is.
    fn opening(&self, id: &str, text: f64, scale: f64, now: f64) -> Option<FleetOpening> {
        let unfold = self.stage.unfold(id)?;
        let shown = unfold.shown(now);
        let face = self.faces.get(id).filter(|_| unfold.is_open);
        Some(FleetOpening {
            is_open: unfold.is_open,
            is_whole: unfold.is_whole(now),
            text: if unfold.is_open { OPEN_TEXT } else { text },
            face: face.map_or(CARD_H, |face| face.open_height()) * scale,
            body: unfold.body() * shown.height * scale,
            opacity: shown.opacity,
        })
    }

    fn hint_of(&self, id: &str) -> String {
        let session = self.stage.session(id);
        let parent = session.and_then(|session| session.parent_id.as_deref());
        let parent = parent.and_then(|id| self.stage.session(id));
        match parent.map(|parent| &parent.title) {
            Some(parent) if !parent.is_empty() => format!("Started by {parent}"),
            _ => session.map_or_else(String::new, |session| session.title.clone()),
        }
    }

    fn heads(&self, camera: Camera, now: f64) -> Vec<FleetHead> {
        let stage = &self.stage;
        let shown = self.columns().iter();
        let shown = shown.filter(|column| !stage.merged.contains(&column.key));
        let heads = shown.filter_map(|column| {
            let node = Node::Head(column.key.clone());
            let project = stage.map.project_state(&column.project);
            let side = stage
                .map
                .placement()
                .and_then(|of| of.sides.get(&column.key));
            Some(FleetHead {
                key: column.key.clone(),
                spot: self.spot(&node, camera, now)?,
                name: column.project.clone(),
                count: column
                    .lead
                    .then(|| counted(stage.count_of(&column.project))),
                waits: (column.lead && project.is_urgent()).then(|| project.into()),
                is_left: side == Some(&Side::Left),
                is_lit: stage.selection.current() == Some(&node)
                    || stage.hover == Some(Spot::Node(node)),
            })
        });
        heads.collect()
    }

    fn folds(&self, camera: Camera, now: f64) -> Vec<FleetFold> {
        let map = &self.stage.map;
        let shown = self.columns().iter().filter(|column| map.folds(column));
        let folds = shown.filter_map(|column| {
            let node = Node::Fold(column.key.clone());
            let is_unfolded = map.is_unfolded(&column.project);
            Some(FleetFold {
                key: column.key.clone(),
                spot: self.spot(&node, camera, now)?,
                text: fold_text(is_unfolded, column.folded),
                is_unfolded,
                is_hovered: self.stage.hover == Some(Spot::Node(node)),
            })
        });
        folds.collect()
    }

    fn cards(&self, text: f64, camera: Camera, now: f64) -> Vec<FleetCardSpot> {
        let stage = &self.stage;
        let numbers = numbered(self.columns());
        let rows = self.columns().iter().flat_map(|column| &column.rows);
        let cards = rows.filter_map(|row| {
            let node = Node::Card(row.id.clone());
            let number = numbers.iter().position(|id| *id == row.id);
            let number = number.map(|at| at + 1);
            let number = number.filter(|number| stage.keyboard && *number <= NUMBERS);
            let spot = self.spot(&node, camera, now)?;
            Some(FleetCardSpot {
                id: row.id.clone(),
                open: self.opening(&row.id, text, spot.scale, now),
                spot,
                is_selected: stage.selection.current() == Some(&node),
                is_hovered: match &stage.hover {
                    Some(Spot::Body(id)) => *id == row.id,
                    hover => *hover == Some(Spot::Node(node.clone())),
                },
                is_face_hovered: stage.hover == Some(Spot::Node(node)),
                is_picked: stage.picked.contains(&row.id),
                number: number.map(counted),
                ring: stage.ring(&row.id, now).map(Into::into),
            })
        });
        let mut cards: Vec<_> = cards.collect();
        cards.sort_by_key(|card| card.is_selected);
        cards
    }

    fn cursor(&self, zoom: f64) -> FleetCursor {
        let stage = &self.stage;
        let at = stage.cursor.at();
        // Only a card lies over the ring's shadow, which would show through.
        let card = stage.selection.current();
        let card = card.filter(|node| matches!(node, Node::Card(_)));
        let card = card.and_then(|node| stage.place(node));
        FleetCursor {
            at: at.map(|at| FleetBox {
                x: at.x * zoom,
                y: at.y * zoom,
                w: at.w * zoom,
                h: at.h * zoom,
            }),
            is_on: stage.cursor.is_on(),
            has_arrived: card.zip(at).is_some_and(|(card, at)| {
                (card.x - at.x).abs() < 1.0
                    && (card.y - at.y).abs() < 1.0
                    && (card.w - at.w).abs() < 1.0
                    && (card.h - at.h).abs() < 1.0
            }),
        }
    }

    fn station(&self) -> Option<FleetSide> {
        let Some(Spot::Station(side)) = self.stage.hover else {
            return None;
        };
        let mut stations = self.stage.lines.stations.iter();
        let (_, at) = stations.find(|(of, _)| *of == side)?;
        let summary = self.stage.summary(side);
        Some(FleetSide::of(summary, *at, side == Side::Left))
    }
}

fn button(is_middle: bool) -> Button {
    if is_middle {
        Button::Middle
    } else {
        Button::Left
    }
}

/// How the map keeps time in the UI, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FleetPace {
    /// How often it looks around.
    pub look_around: f64,
    /// How long after the return it greets the user, and for how long.
    pub welcome_after: f64,
    pub welcome_for: f64,
    /// How long after an answer from the keyboard it goes on to the next.
    pub after_answer: f64,
    /// How long the button of a message that was sent says so.
    pub sent_for: f64,
}

#[uniffi::export]
pub fn fleet_pace() -> FleetPace {
    FleetPace {
        look_around: pace::LOOK_AROUND.as_secs_f64(),
        welcome_after: pace::WELCOME_AFTER.as_secs_f64(),
        welcome_for: pace::WELCOME_FOR.as_secs_f64(),
        after_answer: pace::AFTER_ANSWER.as_secs_f64(),
        sent_for: pace::SENT_FOR.as_secs_f64(),
    }
}
