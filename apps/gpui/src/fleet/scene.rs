//! What Fleet's map shows, and what the user does with it. The views beside
//! this draw it.
//!
//! It moves by frames while something moves, and looks around a few times a
//! second otherwise. Nothing is drawn anew at rest.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_client::protocol::{Metrics, Session};
use fleetify_viewmodel::chat::{ChatTranscriptVm, Transcript};
use fleetify_viewmodel::fleet::control::{About, Since};
use fleetify_viewmodel::fleet::edges::{chips, EdgeChip, Waiting};
use fleetify_viewmodel::fleet::face::{servers_of, Activity, Face, Told};
use fleetify_viewmodel::fleet::feed::{feed, unread, Entry, Source, Trail};
use fleetify_viewmodel::fleet::layout::{
    card_width, merged, NodeState, Placed, Side, Size, TreeColumn, TreeSession,
};
use fleetify_viewmodel::fleet::lines::{lines, Lines, Lit};
use fleetify_viewmodel::fleet::map::{CameraMode, Node, Sizes, StackStyle, ZOOM_STEP};
use fleetify_viewmodel::fleet::motion::{Cursor, Motion, RING};
use fleetify_viewmodel::fleet::nav::{Step, Walk};
use fleetify_viewmodel::fleet::opened::Opened;
use fleetify_viewmodel::fleet::selection::{numbered, up_from, Selection, SideSummary};
use fleetify_viewmodel::fleet::FleetMapVm;
use fleetify_viewmodel::observe::Shown;
use gpui::{
    font, px, App, Context, Entity, EventEmitter, FontWeight, KeyDownEvent, Modifiers, MouseButton,
    MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, SharedString, Task, Window,
};

use super::dive::{Dive, Inside};
use super::open::{Keyed, Told as Tells, Unfold};
use super::talk::Writes;
use crate::assets::system_ui;
use crate::launch::way_in::WayIn;
use crate::state::{not_here_yet, AppState};
use crate::ui::text::width_of;

/// A closed card's height, px of the map.
pub const CARD_H: f64 = 112.0;
/// The hub's lockup, and the node around it.
pub const HUB: Size = Size { w: 170.0, h: 42.0 };
/// The size of a project's name and of its count, and how high their line is.
pub const HEAD_TEXT: f32 = 11.0;
const HEAD_H: f64 = 21.0;
/// Between the parts of a head.
pub const HEAD_GAP: f32 = 6.0;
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
/// Chats are read a few at a time.
const LOADING: usize = 3;
/// How long after a chat couldn't be read it is tried again.
const READ_AGAIN: Duration = Duration::from_secs(30);
/// Every so often, a few of a chat's changes become one of the map's.
const SETTLE: Duration = Duration::from_millis(100);
const LOOK_AROUND: Duration = Duration::from_millis(250);
const METRICS_EVERY: Duration = Duration::from_secs(15);
/// The figures follow a turn that starts or ends.
const METRICS_SOON: Duration = Duration::from_millis(1200);
/// Of a wheel's notch of three lines, a browser makes 100 px.
const LINE: f32 = 100.0 / 3.0;
/// How long the map is out of sight before it says what happened meanwhile,
/// how long after the return it does, and for how long.
const AWAY: Duration = Duration::from_secs(5);
const WELCOME_AFTER: Duration = Duration::from_millis(350);
const WELCOME_FOR: Duration = Duration::from_secs(6);
const SAID_FOR: Duration = Duration::from_millis(2600);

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

/// The chat of a session on the map.
pub(super) struct Followed {
    /// Keeps the transcript following its session.
    pub chat: ChatTranscriptVm,
    pub shown: Shown<Transcript>,
    activity: Activity,
    /// What it has for the activity feed.
    pub trail: Trail,
    /// What its card tells while it is open. A closed one's isn't kept up.
    pub told: Tells,
    has_told: bool,
    /// What the control centre tells of it, once that is open.
    about: OnceCell<Rc<About>>,
    is_stale: bool,
    opened: Instant,
    _follows: Task<()>,
}

impl Followed {
    pub fn about(&self) -> Rc<About> {
        let about = self
            .about
            .get_or_init(|| Rc::new(About::of(&self.shown.snapshot)));
        about.clone()
    }

    /// Whether its messages couldn't be read, and it is time to try again.
    fn is_due(&self) -> bool {
        let shown = &self.shown.snapshot;
        let has_failed = shown.history.trouble.is_some() && shown.messages.is_empty();
        has_failed && self.opened.elapsed() >= READ_AGAIN
    }
}

struct Drag {
    button: MouseButton,
    from: (f64, f64),
    /// Where it was and when, for the last of its way and the point before.
    way: VecDeque<(f64, (f64, f64))>,
    is_on: bool,
}

impl Drag {
    fn at(&self) -> (f64, f64) {
        self.way.back().map_or(self.from, |(_, at)| *at)
    }

    fn follow(&mut self, at: (f64, f64), now: f64) {
        self.way.push_back((now, at));
        while self.way.get(1).is_some_and(|(then, _)| now - then > TRACED) {
            self.way.pop_front();
        }
    }

    /// How far it went in a frame at the end, in case it ends in a flick. A
    /// mouse can report many times in a frame, and says nothing while it rests.
    fn speed(&self, now: f64) -> (f64, f64) {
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

/// What happened while the window was out of sight.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meanwhile {
    pub needs: usize,
    pub failed: usize,
    pub finished: usize,
}

/// The map said something new.
pub struct Said(pub SharedString);

impl EventEmitter<Said> for Scene {}

/// The user wants to search the map.
pub struct Searched;

impl EventEmitter<Searched> for Scene {}

pub struct Scene {
    pub state: Entity<AppState>,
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
    /// What it said a moment ago.
    said: Option<SharedString>,
    /// The only state whose cards don't step back.
    pub filter: Option<NodeState>,
    /// The sessions that a search finds. While there is one, the others step
    /// back.
    found: Option<HashSet<String>>,
    /// What happened, newest first.
    pub feed: Vec<Entry>,
    pub is_feed_open: bool,
    pub is_help_open: bool,
    /// When the feed was last looked at, in Unix milliseconds.
    looked_at: i64,
    pub meanwhile: Option<Meanwhile>,
    pub(super) opened: Opened,
    pub(super) unfolds: HashMap<String, Unfold>,
    /// The card that is brought into view once it is known how high it gets.
    pub(super) brings: Option<String>,
    /// The answer that was picked by its number.
    pub(super) keyed: Option<Keyed>,
    /// A message for Fleet goes to every agent that works.
    pub(super) writes_to_all: bool,
    /// "Stop all" under the map was pressed once.
    pub(super) confirms_stop: bool,
    pub(super) confirming: Task<()>,
    /// The control centre was opened to search in it.
    pub(super) searches: bool,
    /// Something was said in Fleet's own chat.
    pub(super) has_spoken: bool,
    /// Whose page is in front of the map.
    pub(super) dive: Option<Dive>,
    /// Fleet's own chat is in the map's place.
    pub(super) talks: bool,
    sessions: Vec<Arc<Session>>,
    pub(super) chats: HashMap<String, Followed>,
    pub(super) states: HashMap<String, NodeState>,
    metrics: Metrics,
    /// When they were read, or 0 until they are.
    metrics_at: i64,
    since: Since,
    field: Size,
    origin: Point<Pixels>,
    laid_out: Option<(Vec<TreeColumn>, Sizes, Size)>,
    epoch: Instant,
    frame_at: Option<f64>,
    is_awake: bool,
    drag: Option<Drag>,
    /// What the last click was on, if the map took it. A double click is one on
    /// what its first click was on, which may have moved the map.
    clicked_on: Option<Option<Spot>>,
    /// Where the pointer is while it is on the map.
    pointer: Option<(f64, f64)>,
    /// The clock of the faces, as it was drawn last, in seconds.
    drawn_at: i64,
    /// Since when the window is out of sight, and how the sessions stood then.
    hidden: Option<(Instant, HashMap<String, NodeState>)>,
    settling: Option<Task<()>>,
    metering: Task<()>,
    saying: Task<()>,
    welcoming: Task<()>,
    _looks_around: Task<()>,
}

impl Scene {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reduced = cx.reduce_motion();
        let locale = sys_locale::get_locale().unwrap_or_default();
        cx.observe_in(&state, window, |this, _, window, cx| this.sync(window, cx))
            .detach();
        cx.observe_window_activation(window, |this, window, _| {
            this.map.set_focused(window.is_window_active());
        })
        .detach();
        let seen = cx.weak_entity();
        window
            .observe_window_visibility(move |visibility, window, cx| {
                let is_visible = visibility.is_visible();
                let _ = seen.update(cx, |this, cx| this.set_visible(is_visible, window, cx));
            })
            .detach();
        let looks_around = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(LOOK_AROUND).await;
            if this.update_in(cx, Self::look_around).is_err() {
                return;
            }
        });
        let mut scene = Self {
            state,
            map: FleetMapVm::new(&locale, StackStyle::METRO, reduced),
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
            said: None,
            filter: None,
            found: None,
            feed: Vec::new(),
            is_feed_open: false,
            is_help_open: false,
            looked_at: unix_now(),
            meanwhile: None,
            opened: Opened::default(),
            unfolds: HashMap::new(),
            brings: None,
            keyed: None,
            writes_to_all: false,
            confirms_stop: false,
            confirming: Task::ready(()),
            searches: false,
            has_spoken: false,
            dive: None,
            talks: false,
            sessions: Vec::new(),
            chats: HashMap::new(),
            states: HashMap::new(),
            metrics: Metrics::default(),
            metrics_at: 0,
            since: Since::default(),
            field: Size::default(),
            origin: Point::default(),
            laid_out: None,
            epoch: Instant::now(),
            frame_at: None,
            is_awake: false,
            drag: None,
            clicked_on: None,
            pointer: None,
            drawn_at: 0,
            hidden: None,
            settling: None,
            metering: Task::ready(()),
            saying: Task::ready(()),
            welcoming: Task::ready(()),
            _looks_around: looks_around,
        };
        scene.map.set_focused(window.is_window_active());
        let camera = scene.state.read(cx).remembered.get().camera;
        scene.map.set_camera_mode(camera.into());
        scene.measure_soon(Duration::ZERO, cx);
        scene.sync(window, cx);
        // Another account may be the main one since the map was last open.
        scene.state.update(cx, |state, _| state.read_accounts());
        scene
    }

    /// The way in from the first set-up.
    pub fn way_in(&self, cx: &App) -> Option<WayIn> {
        self.state.read(cx).way_in.clone()
    }

    /// Milliseconds of the map's own clock.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() * 1000.0
    }

    // ── What is on it ──

    pub fn session(&self, id: &str) -> Option<&Arc<Session>> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub fn sessions(&self) -> &[Arc<Session>] {
        &self.sessions
    }

    /// What a session is called where it is only named.
    pub fn title_of(&self, id: &str) -> SharedString {
        let title = self.session(id).map(|session| &session.title);
        let title = title.filter(|title| !title.is_empty());
        title.map_or_else(|| "Session".into(), |title| title.clone().into())
    }

    pub fn state_of(&self, id: &str) -> NodeState {
        self.states.get(id).copied().unwrap_or(NodeState::Done)
    }

    /// Whether an agent works.
    pub fn is_working(&self) -> bool {
        self.states.values().any(|s| *s == NodeState::Working)
    }

    /// How many sessions a project has.
    pub fn count_of(&self, project: &str) -> usize {
        self.map.sessions_of(project).count()
    }

    /// What a session's card says.
    pub fn face(&self, session: &Session, state: NodeState, cx: &App) -> Face {
        let app = self.state.read(cx);
        let idle = Activity::default();
        let activity = self.chats.get(&session.id).map(|chat| &chat.activity);
        let attached = app.attached(&session.id);
        let told = Told {
            session,
            state,
            activity: activity.unwrap_or(&idle),
            metrics: self.metrics.sessions.get(&session.id),
            read_at: self.metrics_at,
            servers: servers_of(session, attached, app.remote.read(cx).known()),
        };
        Face::of(told, unix_now())
    }

    /// Takes the sessions as they are now.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sessions: Vec<_> = self.state.read(cx).agents().cloned().collect();
        let known: HashSet<&str> = sessions.iter().map(|session| &*session.id).collect();
        self.chats.retain(|id, _| known.contains(&**id));
        self.picked.retain(|id| known.contains(&**id));
        self.opened.keep(|id| known.contains(id));
        let is_gone = matches!(self.inside(), Some(Inside::Agent(id)) if !known.contains(&**id));
        if is_gone {
            self.end_dive(cx);
        }
        self.follow_chats(&sessions, window, cx);
        let of = |session: &Arc<Session>| {
            let chat = self.chats.get(&session.id);
            TreeSession::new(session, chat.map(|chat| &chat.shown.snapshot))
        };
        let tree: Vec<_> = sessions.iter().map(of).collect();
        self.sessions = sessions;
        self.note_states(&tree, cx);
        self.feed = feed(tree.iter().map(|session| Source {
            id: &session.id,
            created_at: session.created_at,
            state: session.state,
            trail: self.chats.get(&session.id).map(|chat| &chat.trail),
        }));
        self.map.set_sessions(tree);
        self.arrange(window, cx);
        cx.notify();
    }

    /// Marks the cards that changed their state, and reads the figures anew
    /// when a turn started or ended.
    fn note_states(&mut self, tree: &[TreeSession], cx: &mut Context<Self>) {
        let now = self.now();
        let mut states = HashMap::with_capacity(tree.len());
        let mut turned = false;
        for session in tree {
            let state = session.state;
            let was = self.states.get(&session.id).copied();
            let worked = was == Some(NodeState::Working);
            turned |= worked != (state == NodeState::Working);
            if was.is_some_and(|was| was != state) && !cx.reduce_motion() {
                self.rings.insert(session.id.clone(), (state, now));
            }
            states.insert(session.id.clone(), state);
        }
        self.states = states;
        // With none left in the state that was asked for, all of the map would
        // step back.
        let is_left = |state: &NodeState| self.states.values().any(|of| of == state);
        self.filter = self.filter.filter(is_left);
        if turned {
            self.measure_soon(METRICS_SOON, cx);
        }
    }

    /// Opens the chats that aren't yet, a few at a time.
    fn follow_chats(
        &mut self,
        sessions: &[Arc<Session>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_loading = |chat: &&Followed| !chat.shown.snapshot.history.loaded;
        let loading = self.chats.values().filter(is_loading).count();
        let missing = sessions
            .iter()
            .filter(|session| !self.chats.contains_key(&session.id))
            .take(LOADING.saturating_sub(loading));
        let missing: Vec<_> = missing.map(|session| session.id.clone()).collect();
        for id in missing {
            self.state
                .update(cx, |state, cx| state.need_servers(&id, cx));
            self.follow(id, Shown::default(), window, cx);
        }
        let due = self.chats.iter().filter(|(_, chat)| chat.is_due());
        let due: Vec<_> = due
            .map(|(id, chat)| (id.clone(), chat.shown.clone()))
            .collect();
        for (id, shown) in due {
            self.follow(id, shown, window, cx);
        }
    }

    /// Opens a chat, which reads its messages, and follows it from what is
    /// `shown` of it.
    fn follow(
        &mut self,
        id: String,
        shown: Shown<Transcript>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self.state.read(cx).chats().open(&id);
        let observed = chat.transcript().clone();
        let session = id.clone();
        let follows = cx.spawn_in(window, async move |this, cx| loop {
            let mut changes = observed.subscribe();
            loop {
                let Some(update) = changes.next().await else {
                    return;
                };
                let kept = this.update_in(cx, |this, window, cx| {
                    let Some(chat) = this.chats.get_mut(&session) else {
                        return Ok(());
                    };
                    let kept = chat.shown.update(update);
                    chat.is_stale = true;
                    this.settle_soon(window, cx);
                    kept
                });
                match kept {
                    Ok(Ok(())) => {}
                    // An update was missed: a new subscription starts from the
                    // whole.
                    Ok(Err(_)) => break,
                    Err(_) => return,
                }
            }
        });
        let followed = Followed {
            chat,
            activity: Activity::of(&shown.snapshot),
            trail: Trail::of(&shown.snapshot),
            told: Tells::default(),
            has_told: false,
            about: OnceCell::new(),
            shown,
            is_stale: false,
            opened: Instant::now(),
            _follows: follows,
        };
        self.chats.insert(id, followed);
    }

    fn settle_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settling.is_some() {
            return;
        }
        self.settling = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.settling = None;
                for chat in this.chats.values_mut().filter(|chat| chat.is_stale) {
                    chat.is_stale = false;
                    chat.activity = Activity::of(&chat.shown.snapshot);
                    chat.trail = Trail::of(&chat.shown.snapshot);
                    chat.has_told = false;
                    chat.about.take();
                }
                this.sync(window, cx);
            });
        }));
    }

    /// Reads how the sessions perform after `wait`, and then every so often.
    fn measure_soon(&mut self, wait: Duration, cx: &mut Context<Self>) {
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let since = self.since;
        self.metering = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            loop {
                let Ok(is_hidden) = this.read_with(cx, |this, _| this.hidden.is_some()) else {
                    return;
                };
                if !is_hidden {
                    let client = client.clone();
                    let asked = runtime.spawn(async move { client.metrics(since.id()).await });
                    // Without them the cards leave out their figures.
                    if let Ok(Ok(metrics)) = asked.await {
                        let _ = this.update(cx, |this, cx| {
                            this.metrics = metrics;
                            this.metrics_at = unix_now();
                            cx.notify();
                        });
                    }
                }
                cx.background_executor().timer(METRICS_EVERY).await;
            }
        });
    }

    /// How the sessions perform, and when that was read, once it is.
    pub fn metrics(&self) -> Option<(&Metrics, i64)> {
        (self.metrics_at > 0).then_some((&self.metrics, self.metrics_at))
    }

    /// The time that they are of.
    pub fn since(&self) -> Since {
        self.since
    }

    pub fn measure_since(&mut self, since: Since, cx: &mut Context<Self>) {
        self.since = since;
        self.measure_soon(Duration::ZERO, cx);
    }

    // ── Where it is ──

    /// How large the map's view is.
    pub fn field(&self) -> Size {
        self.field
    }

    pub fn is_in(&self, origin: Point<Pixels>, size: Size) -> bool {
        self.origin == origin && self.field == size
    }

    /// Where the map's view is in the window, and how large.
    pub fn view(&self) -> (Point<Pixels>, Size) {
        (self.origin, self.field)
    }

    /// The map's view is `size` large, from `origin` in the window.
    pub fn set_field(
        &mut self,
        origin: Point<Pixels>,
        size: Size,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.origin = origin;
        if self.field != size {
            self.field = size;
            self.map.set_field(size);
            self.arrange(window, cx);
            cx.notify();
        }
    }

    /// Keeps what the map shows out of its lowest `covered` px.
    pub fn set_covered(&mut self, covered: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.map.set_covered(Some(covered));
        self.arrange(window, cx);
        self.wake(window, cx);
    }

    /// Lays the map out anew if anything on it changed.
    pub(super) fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.w <= 0.0 {
            return;
        }
        self.turn_cards(cx.reduce_motion());
        self.tell();
        let title_of = |id: &str| self.session(id).map(|session| session.title.as_str());
        let merged = merged(self.map.columns(), title_of);
        self.merged = merged;
        let sizes = self.sizes(window, cx);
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
        self.wake(window, cx);
    }

    /// Reads what the open cards tell, where that is out of date.
    fn tell(&mut self) {
        for id in self.unfolds.keys() {
            if let Some(chat) = self.chats.get_mut(id).filter(|chat| !chat.has_told) {
                chat.told.read(&chat.shown.snapshot);
                chat.has_told = true;
            }
        }
    }

    /// What everything on the map measures.
    fn sizes(&self, window: &Window, cx: &App) -> Sizes {
        let family = system_ui(cx);
        let wide = |text: &str, weight: FontWeight| {
            let mut font = font(family.clone());
            font.weight = weight;
            f64::from(width_of(text, font, HEAD_TEXT, window))
        };
        let gap = f64::from(HEAD_GAP);
        let card = |id: &str| Size {
            w: card_width(self.field.w),
            h: self.card_height(id),
        };
        let mut sizes = HashMap::from([(Node::Hub, HUB)]);
        for column in self.map.columns() {
            let key = &column.key;
            if !self.merged.contains(key) {
                let mut w = wide(&column.project, FontWeight::SEMIBOLD) + 4.0;
                if column.lead {
                    let count = self.count_of(&column.project).to_string();
                    w += gap + wide(&count, FontWeight::NORMAL);
                    if super::urgent(self.map.project_state(&column.project)).is_some() {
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
                let w = wide(&text, FontWeight::NORMAL) + icon + 12.0;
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
        Self::seen_by(self.camera(), at)
    }

    fn seen_by((x, y, s): (f64, f64, f64), at: Placed) -> Placed {
        Placed {
            x: at.x * s + x,
            y: at.y * s + y,
            w: at.w * s,
            h: at.h * s,
        }
    }

    fn draw_lines(&mut self) {
        if let Some(placement) = self.map.placement() {
            let at = |node: &Node| self.motion.place(node, placement);
            self.lines = lines(self.map.columns(), placement, &self.merged, at);
        }
    }

    // ── Time ──

    /// Draws frames until nothing moves any more.
    pub fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_awake {
            self.is_awake = true;
            self.frame_at = None;
            Self::next_frame(window, cx);
        }
    }

    fn next_frame(window: &Window, cx: &Context<Self>) {
        let scene = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = scene.update(cx, |scene, cx| scene.frame(window, cx));
        });
    }

    fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now();
        let since = self.frame_at.replace(now);
        let dt = since.map_or(1.0 / 60.0, |since| (now - since) / 1000.0);
        let is_held = !self.map.is_flying() && self.drag.is_none();
        let held = self.selection.current().filter(|_| is_held).cloned();
        let was = held.as_ref().and_then(|node| self.motion.at(node));

        let is_turning = self.is_turning();
        if is_turning {
            self.arrange(window, cx);
        }
        self.note_brought();
        let mut is_busy = self.motion.advance(now, dt) | is_turning;
        // What is selected stays where it is in the view.
        let is = held.as_ref().and_then(|node| self.motion.at(node));
        if let (Some(was), Some(is)) = (was, is) {
            self.map.follow(is.0 - was.0, is.1 - was.1);
        }
        is_busy |= self.advance_dive(now, cx);
        is_busy |= self.map.advance(now, dt);
        let selected = self.selection.current();
        let selected = selected.filter(|node| **node != Node::Hub && self.motion.is_shown(node));
        let card = selected.and_then(|node| self.place(node));
        is_busy |= self.cursor.advance(card, dt, cx.reduce_motion());
        self.rings.retain(|_, (_, since)| now - *since < RING);
        is_busy |= !self.rings.is_empty();

        self.draw_lines();
        cx.notify();
        if is_busy {
            Self::next_frame(window, cx);
        } else {
            self.is_awake = false;
        }
    }

    /// What is due without a frame: the camera's own mind, and the clock on
    /// the cards.
    fn look_around(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden.is_some() {
            return;
        }
        if !self.is_awake {
            let was = self.map.camera();
            let now = self.now();
            if self.map.advance(now, 0.0) || self.map.camera() != was {
                self.wake(window, cx);
            } else if let Some(at) = self.pointer.filter(|_| self.drag.is_none()) {
                // The map may have moved under the pointer.
                self.set_hover(self.spot_at(at), cx);
            }
        }
        self.state.update(cx, |state, _| state.need_accounts());
        if self.chats.values().any(Followed::is_due) {
            self.sync(window, cx);
        }
        let second = unix_now() / 1000;
        let every = if self.is_working() { 1 } else { 30 };
        if second >= self.drawn_at + every {
            self.drawn_at = second;
            cx.notify();
        }
    }

    fn set_visible(&mut self, is_visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.map.set_visible(is_visible, self.now());
        if !is_visible {
            let hidden = || (Instant::now(), self.states.clone());
            if self.hidden.is_none() {
                self.hidden = Some(hidden());
            }
            return;
        }
        let Some((since, before)) = self.hidden.take() else {
            return;
        };
        self.wake(window, cx);
        self.measure_soon(Duration::ZERO, cx);
        if since.elapsed() < AWAY {
            return;
        }
        self.welcoming = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WELCOME_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                this.meanwhile = this.changed_since(&before);
                cx.notify();
            });
            cx.background_executor().timer(WELCOME_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.meanwhile = None;
                cx.notify();
            });
        });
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

    /// Says something for a moment.
    pub(super) fn say(&mut self, what: impl Into<SharedString>, cx: &mut Context<Self>) {
        let what = what.into();
        // Said again while it stands, it only stands longer.
        if self.said.as_ref() != Some(&what) {
            self.said = Some(what.clone());
            cx.emit(Said(what));
        }
        self.saying = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_FOR).await;
            let _ = this.update(cx, |this, _| this.said = None);
        });
    }

    // ── The pointer ──

    fn local(&self, at: Point<Pixels>) -> (f64, f64) {
        let at = at - self.origin;
        (f64::from(f32::from(at.x)), f64::from(f32::from(at.y)))
    }

    /// The session whose card is `at` a point of the window. It is selected.
    pub fn card_at(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let node = self.spot_at(self.local(at))?.node()?;
        let Node::Card(id) = &node else { return None };
        let id = id.clone();
        self.choose(Some(node), window, cx);
        self.wake(window, cx);
        Some(id)
    }

    fn spot_at(&self, (x, y): (f64, f64)) -> Option<Spot> {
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
    fn nodes(&self) -> impl Iterator<Item = Node> + '_ {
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

    pub(super) fn set_hover(&mut self, spot: Option<Spot>, cx: &mut Context<Self>) {
        if self.hover == spot {
            return;
        }
        let node = spot.as_ref().and_then(Spot::node);
        self.map.set_hover(node, self.now());
        self.hover = spot;
        self.light();
        cx.notify();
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

    pub fn pressed(&mut self, button: MouseButton, at: Point<Pixels>, cx: &mut Context<Self>) {
        // One button after the other.
        if self.drag.as_ref().is_some_and(|drag| drag.button != button) {
            return;
        }
        let at = self.local(at);
        self.map.pointer_pressed(self.now());
        self.map.hold();
        self.drag = Some(Drag {
            button,
            from: at,
            way: VecDeque::from([(self.now(), at)]),
            is_on: false,
        });
        self.set_hover(self.spot_at(at), cx);
        cx.notify();
    }

    pub fn moved(
        &mut self,
        at: Point<Pixels>,
        held: Option<MouseButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.local(at);
        let now = self.now();
        let is_held = matches!(held, Some(MouseButton::Left | MouseButton::Middle));
        self.map.set_pointer_in(true);
        self.map.pointer_moved(at.0, at.1, is_held, now);
        self.pointer = Some(at);
        if !is_held {
            // It was let go outside of the window.
            self.drag = None;
        }
        let Some(drag) = &mut self.drag else {
            self.set_hover(self.spot_at(at), cx);
            return self.pointer_used(cx);
        };
        if !drag.is_on && (at.0 - drag.from.0).hypot(at.1 - drag.from.1) < DRAG {
            return;
        }
        drag.is_on = true;
        let before = drag.at();
        drag.follow(at, now);
        self.map.pan(at.0 - before.0, at.1 - before.1, false, now);
        self.set_hover(None, cx);
        self.wake(window, cx);
    }

    /// The pointer moved, so the numbers for the keyboard go.
    fn pointer_used(&mut self, cx: &mut Context<Self>) {
        if self.keyboard || self.meanwhile.is_some() {
            self.keyboard = false;
            self.meanwhile = None;
            cx.notify();
        }
    }

    pub fn left(&mut self, cx: &mut Context<Self>) {
        self.map.set_pointer_in(false);
        self.pointer = None;
        if self.drag.is_none() {
            self.set_hover(None, cx);
        }
    }

    /// The pointer is pressed anew, wherever that is on the map.
    pub fn forget_click(&mut self) {
        self.clicked_on = None;
        self.brings = None;
    }

    pub fn released(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take_if(|drag| drag.button == event.button) else {
            return;
        };
        self.map.pointer_released();
        cx.notify();
        let spot = self.spot_at(self.local(event.position));
        if drag.is_on {
            self.clicked_on = Some(spot);
            let (vx, vy) = drag.speed(self.now());
            self.map.flick(vx, vy);
            return self.wake(window, cx);
        }
        // The middle one only drags.
        if event.button != MouseButton::Left {
            return;
        }
        let keys = event.modifiers;
        if event.click_count == 2 {
            // Something in a card may have taken the first one.
            if let Some(spot) = self.clicked_on.take() {
                return self.double_clicked(spot, window, cx);
            }
        }
        self.clicked_on = Some(spot.clone());
        match spot {
            Some(Spot::Node(node)) => self.clicked(node, true, keys, window, cx),
            Some(Spot::Body(id)) => self.clicked(Node::Card(id), false, keys, window, cx),
            Some(Spot::Station(side)) => {
                self.set_hover(None, cx);
                self.map.fit_side(side, self.now());
                self.wake(window, cx);
            }
            None => {}
        }
    }

    /// A node was pressed: on its `face`, or on what an open card shows under
    /// that.
    fn clicked(
        &mut self,
        node: Node,
        face: bool,
        keys: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Node::Card(id) = &node {
            if keys.shift || keys.secondary(cx) {
                // The first one comes to the one that is selected.
                let selected = self.selection.session().filter(|of| of != id);
                if let Some(selected) = selected.filter(|_| self.picked.is_empty()) {
                    self.picked.insert(selected.to_owned());
                }
                if !self.picked.remove(id) {
                    self.picked.insert(id.clone());
                }
                return cx.notify();
            }
        }
        self.picked.clear();
        // One that waits opens as it is selected, which isn't what the press
        // is to turn around.
        let was_open = matches!(&node, Node::Card(id) if self.is_open(id));
        self.choose(Some(node.clone()), window, cx);
        match &node {
            Node::Hub => self.map.center_hub(self.now()),
            Node::Head(key) => self.fit_project(key),
            Node::Fold(key) => self.toggle_finished(key, window, cx),
            Node::Card(id) if face => self.turn(id, !was_open, window, cx),
            Node::Card(_) => {}
        }
        self.wake(window, cx);
    }

    fn double_clicked(&mut self, spot: Option<Spot>, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now();
        match spot {
            Some(Spot::Node(Node::Card(id))) => {
                self.toggle(&id, window, cx);
                if !self.is_open(&id) {
                    let grows = self.grows(&id);
                    self.map.focus(&Node::Card(id), grows, now);
                }
            }
            Some(Spot::Node(Node::Hub)) => self.toggle_all(window, cx),
            Some(Spot::Node(Node::Head(key))) => self.toggle_project(&key, window, cx),
            // The second press of a double click presses it again.
            Some(Spot::Node(Node::Fold(key))) => return self.toggle_finished(&key, window, cx),
            Some(Spot::Body(_) | Spot::Station(_)) => return,
            None => self.map.fit(now),
        }
        self.wake(window, cx);
    }

    pub fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.brings = None;
        let (now, at) = (self.now(), self.local(event.position));
        let by = event.delta.pixel_delta(px(LINE));
        let (mut dx, mut dy) = (f64::from(f32::from(by.x)), f64::from(f32::from(by.y)));
        if event.modifiers.control || event.modifiers.platform {
            let zoom = self.map.camera().2 * (0.008 * dy).exp();
            self.map.zoom_at(at.0, at.1, zoom, false, now);
        } else {
            if event.modifiers.shift && dx == 0.0 {
                (dx, dy) = (dy, 0.0);
            }
            // A wheel goes in notches, which the camera makes one move of.
            let is_notch = matches!(event.delta, ScrollDelta::Lines(_));
            self.map.pan(dx, dy, is_notch, now);
        }
        self.set_hover(None, cx);
        self.wake(window, cx);
    }

    // ── What is selected ──

    pub(super) fn choose(
        &mut self,
        node: Option<Node>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection.select(node);
        self.chosen(window, cx);
    }

    fn chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.brings = None;
        self.map.pick(self.selection.session().map(str::to_owned));
        // One that waits opens, and one that was open may close.
        self.arrange(window, cx);
        cx.notify();
        // The ring glides there, or fades.
        self.wake(window, cx);
        // From inside of an agent the user goes on into the next one.
        if let Some(id) = self.selection.session().filter(|_| self.dived().is_some()) {
            self.dive(Inside::Agent(id.to_owned()), window, cx);
        }
    }

    /// Selects a node and brings it into view: from up close, or as far as it
    /// takes to see it.
    pub(super) fn go_to(
        &mut self,
        node: Node,
        walks: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection.go_to(node.clone());
        self.chosen(window, cx);
        let now = self.now();
        match (&node, walks) {
            (Node::Hub, _) => self.map.center_hub(now),
            (_, true) => self.map.reveal(&node, now),
            (_, false) => self.map.focus(&node, 0.0, now),
        }
        self.wake(window, cx);
    }

    pub fn deselect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(None, window, cx);
    }

    pub(super) fn fit_project(&mut self, key: &str) {
        let column = self.map.columns().iter().find(|column| column.key == key);
        if let Some(project) = column.map(|column| column.project.clone()) {
            self.map.fit_project(&project, self.now());
        }
    }

    /// The same for the project of this name.
    pub fn show_project(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.map.fit_project(name, self.now());
        self.wake(window, cx);
    }

    fn toggle_finished(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let column = self.map.columns().iter().find(|column| column.key == key);
        if let Some(project) = column.map(|column| column.project.clone()) {
            self.map.toggle_finished(&project);
            self.arrange(window, cx);
            cx.notify();
        }
    }

    fn walk(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(placement) = self.map.placement() else {
            return;
        };
        let walk = Walk::new(self.map.columns(), placement, &self.merged);
        if let Some(node) = walk.step(self.selection.current(), step) {
            self.go_to(node, true, window, cx);
        }
    }

    pub fn step_waiting(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.keyboard = true;
        let waiting: Vec<_> = self.map.waiting().collect();
        match self.selection.step_waiting(&waiting, forward) {
            Some(node) => self.go_to(node, false, window, cx),
            None => self.say("Nothing is waiting on you", cx),
        }
    }

    /// Goes to the next of these sessions, after the one that is selected.
    pub fn next_of(&mut self, sessions: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selection.session();
        let here = sessions.iter().position(|id| Some(&**id) == selected);
        let next = here.map_or(0, |here| (here + 1) % sessions.len());
        if let Some(id) = sessions.get(next) {
            self.go_to(Node::Card(id.clone()), false, window, cx);
        }
    }

    fn numbered(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let cards = numbered(self.map.columns());
        let card = cards.get(number - 1).map(|id| Node::Card((*id).to_owned()));
        let count = cards.len();
        match card {
            Some(card) => self.go_to(card, false, window, cx),
            None if count == 0 => self.say("No cards to jump to", cx),
            None if count == 1 => self.say("Only 1 numbered card", cx),
            None => self.say(format!("Only {count} numbered cards"), cx),
        }
    }

    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let motion = &self.motion;
        let Some(node) = self.selection.back(|node| motion.at(node).is_some()) else {
            return;
        };
        self.chosen(window, cx);
        let now = self.now();
        match node {
            Node::Hub => self.map.center_hub(now),
            node => self.map.focus(&node, 0.0, now),
        }
    }

    /// Between a close look at what is selected and all that goes on.
    pub fn toggle_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now();
        let selected = self.selection.current().filter(|node| **node != Node::Hub);
        match selected.filter(|_| self.map.camera().2 < 0.9).cloned() {
            Some(node) => self.map.focus(&node, 0.0, now),
            None => self.map.show_work(now),
        }
        self.wake(window, cx);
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

    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.up() {
            Some(Node::Hub) => {
                self.deselect(window, cx);
                self.map.center_hub(self.now());
                self.wake(window, cx);
            }
            Some(Node::Head(key)) => {
                self.choose(Some(Node::Head(key.clone())), window, cx);
                self.fit_project(&key);
                self.wake(window, cx);
            }
            Some(node) => self.go_to(node, false, window, cx),
            None => {}
        }
    }

    /// Goes back to the hub and lets the camera follow the work again.
    pub fn recenter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.meanwhile = None;
        self.map.recenter(self.now());
        self.wake(window, cx);
        cx.notify();
    }

    /// Has the camera do as much on its own as `mode` says, from now on.
    pub fn set_camera_mode(
        &mut self,
        mode: CameraMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.map.set_camera_mode(mode);
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| kept.camera = mode.into());
        if mode == CameraMode::Still {
            cx.notify();
        } else {
            self.recenter(window, cx);
        }
    }

    /// Dives into the selected session.
    pub fn dive_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selection.session().map(str::to_owned) {
            self.dive(Inside::Agent(id), window, cx);
        }
    }

    /// Leaves the map for the selected session's own page.
    pub fn open_selected(&self, cx: &mut Context<Self>) {
        if let Some(id) = self.selection.session() {
            self.state
                .update(cx, |state, cx| state.open_session(id, cx));
        }
    }

    // ── What the island asks for ──

    /// Shows only the sessions in this state, or all of them again. The others
    /// step back.
    pub fn filter_by(&mut self, state: NodeState, window: &mut Window, cx: &mut Context<Self>) {
        let state = Some(state).filter(|state| self.filter != Some(*state));
        self.show_only(state, window, cx);
    }

    pub fn show_only(
        &mut self,
        state: Option<NodeState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.filter = state;
        let Some(state) = state else { return };
        let ids: Vec<_> = self.all_in(state).map(|of| of.id.clone()).collect();
        self.map.fit_sessions(&ids, self.now());
        self.wake(window, cx);
    }

    pub fn all_in(&self, state: NodeState) -> impl Iterator<Item = &Arc<Session>> {
        let sessions = self.sessions.iter();
        sessions.filter(move |session| self.state_of(&session.id) == state)
    }

    /// Whether the user searches the map.
    pub fn is_searched(&self) -> bool {
        self.searches || self.found.is_some()
    }

    /// Lets the sessions step back that a search doesn't find. `None` once
    /// there is no search any more.
    pub fn show_found(&mut self, found: Option<HashSet<String>>, cx: &mut Context<Self>) {
        if self.found != found {
            self.found = found;
            cx.notify();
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
            Node::Head(key) | Node::Fold(key) => {
                let column = self.map.columns().iter().find(|column| column.key == *key);
                column.is_some_and(|column| {
                    let mut sessions = self.map.sessions_of(&column.project);
                    sessions.any(|session| is_shown(&session.id, session.state))
                })
            }
        }
    }

    /// How many lines came to the feed since the user last looked.
    pub fn unread(&self) -> usize {
        if self.is_feed_open {
            0
        } else {
            unread(&self.feed, self.looked_at)
        }
    }

    pub fn toggle_feed(&mut self, cx: &mut Context<Self>) {
        self.is_feed_open = !self.is_feed_open;
        self.looked_at = unix_now();
        cx.notify();
    }

    pub fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.is_help_open = !self.is_help_open;
        cx.notify();
    }

    /// Goes to a session, whose card may be folded away with its project's
    /// finished ones.
    pub fn go_to_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
                self.arrange(window, cx);
            }
        }
        self.go_to(node, false, window, cx);
    }

    /// Stops every agent that works.
    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        let working = self.all_in(NodeState::Working);
        let ids: Vec<_> = working.map(|session| session.id.clone()).collect();
        self.stop(&ids, cx);
    }

    /// Stops those of these agents that work.
    pub fn stop(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let ids: Vec<_> = ids.iter().filter(|id| self.works(id)).collect();
        let state = self.state.read(cx);
        for id in &ids {
            state.stop(id);
        }
        match ids.len() {
            0 => self.say("Nothing to stop", cx),
            1 => self.say("Stopping 1 agent", cx),
            count => self.say(format!("Stopping {count} agents"), cx),
        }
    }

    pub fn search(&self, cx: &mut Context<Self>) {
        cx.emit(Searched);
    }

    // ── The keyboard ──

    /// A key was pressed on the map. False when it means nothing there. One
    /// that only `repeats` answers nothing: the next question may have come.
    pub fn key(
        &mut self,
        event: &KeyDownEvent,
        repeats: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        let keys = stroke.modifiers;
        if self.dived().is_some() {
            return self.key_inside(event, repeats, window, cx);
        }
        if keys.secondary(cx) && stroke.key == "enter" {
            self.dive_selected(window, cx);
            return true;
        }
        if keys.secondary(cx) && stroke.key == "f" && !keys.shift && !keys.alt {
            self.search(cx);
            return true;
        }
        if keys.control || keys.platform || keys.alt {
            return false;
        }
        self.brings = None;
        let now = self.now();
        let typed = stroke.key_char.as_deref().unwrap_or(&stroke.key);
        match typed {
            "a" | "A" | "d" | "D" | "l" | "L" | "?" if repeats => {}
            "=" | "+" => self.map.zoom_by(ZOOM_STEP, now),
            "-" => self.map.zoom_by(1.0 / ZOOM_STEP, now),
            "0" => self.map.fit(now),
            "z" | "Z" => self.toggle_zoom(window, cx),
            "k" => self.walk(Step::Up, window, cx),
            "j" => self.walk(Step::Down, window, cx),
            "n" => self.step_waiting(true, window, cx),
            "N" => self.step_waiting(false, window, cx),
            "h" | "H" => self.go_to(Node::Hub, false, window, cx),
            "o" => self.dive_selected(window, cx),
            "O" => self.open_selected(cx),
            "c" | "C" => self.toggle_all(window, cx),
            "l" | "L" => self.toggle_feed(cx),
            "?" => self.toggle_help(cx),
            "/" => {
                self.search(cx);
                return true;
            }
            "r" | "R" if repeats => {}
            "r" | "R" => {
                if let Some(id) = self.selection.session().map(str::to_owned) {
                    self.reply_to(&id, window, cx);
                }
            }
            "a" | "A" => self.permit_selected(true, false, window, cx),
            "d" | "D" => self.permit_selected(false, false, window, cx),
            digit if matches!(digit.as_bytes(), [b'1'..=b'9']) => {
                let number = usize::from(digit.as_bytes()[0] - b'0');
                if !self.pick_answer(number, cx) {
                    self.numbered(number, window, cx);
                }
            }
            _ => match &*stroke.key {
                "up" => self.walk(Step::Up, window, cx),
                "down" => self.walk(Step::Down, window, cx),
                "left" => self.walk(Step::Left, window, cx),
                "right" => self.walk(Step::Right, window, cx),
                "backspace" => self.back(window, cx),
                "enter" if repeats => {}
                "enter" => self.enter(window, cx),
                "space" => self.toggle_selected(window, cx),
                _ => return false,
            },
        }
        self.map.key_pressed(now);
        self.keyboard = true;
        self.meanwhile = None;
        self.wake(window, cx);
        cx.notify();
        true
    }

    /// The same while the user is inside of an agent or of Fleet: what moves the
    /// map means nothing there.
    fn key_inside(
        &mut self,
        event: &KeyDownEvent,
        repeats: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(inside) = self.dived().cloned() else {
            return false;
        };
        let stroke = &event.keystroke;
        let keys = stroke.modifiers;
        if keys.secondary(cx) && stroke.key == "f" && !keys.shift && !keys.alt {
            self.surface(window, cx);
            self.search(cx);
            return true;
        }
        if keys.control || keys.platform || keys.alt {
            return false;
        }
        let agent = match &inside {
            Inside::Fleet => None,
            Inside::Agent(id) => Some(id.clone()),
        };
        let typed = stroke.key_char.as_deref().unwrap_or(&stroke.key);
        match (typed, agent) {
            ("n", _) => self.step_waiting(true, window, cx),
            ("N", _) => self.step_waiting(false, window, cx),
            ("h" | "H", _) => {
                self.surface(window, cx);
                self.choose(Some(Node::Hub), window, cx);
            }
            ("/", _) => {
                self.surface(window, cx);
                self.search(cx);
                return true;
            }
            ("a" | "A" | "d" | "D" | "i" | "I" | "r" | "R", _) if repeats => {}
            ("a" | "A", Some(id)) => self.permit_waiting(id, true, false, window, cx),
            ("d" | "D", Some(id)) => self.permit_waiting(id, false, false, window, cx),
            ("i" | "I", Some(_)) => not_here_yet(&self.state, "The workspace", window, cx),
            ("r" | "R", _) => cx.emit(Writes),
            (digit, agent) if matches!(digit.as_bytes(), [b'1'..=b'9']) => {
                // An agent's question is answered on its own page.
                if agent.is_some_and(|id| self.asks_for_one(&id)) {
                    cx.emit(Writes);
                } else {
                    let number = usize::from(digit.as_bytes()[0] - b'0');
                    self.numbered(number, window, cx);
                }
            }
            _ if stroke.key == "enter" && !repeats => cx.emit(Writes),
            _ => return stroke.key == "enter",
        }
        self.keyboard = true;
        cx.notify();
        true
    }

    /// Opens or closes what is selected.
    fn toggle_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selection.current().cloned() {
            Some(Node::Head(key)) => self.toggle_project(&key, window, cx),
            Some(Node::Fold(key)) => self.toggle_finished(&key, window, cx),
            Some(Node::Card(id)) => self.toggle(&id, window, cx),
            Some(Node::Hub) | None => {}
        }
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_picked(window, cx) {
            return;
        }
        match self.selection.current().cloned() {
            None => self.step_waiting(true, window, cx),
            Some(Node::Head(key)) => self.fit_project(&key),
            Some(Node::Fold(key)) => self.toggle_finished(&key, window, cx),
            Some(Node::Card(_)) => self.dive_selected(window, cx),
            Some(Node::Hub) => self.talk_to_fleet(window, cx),
        }
    }

    /// Escape was pressed. False when there is nothing to let go of.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_help_open {
            self.toggle_help(cx);
            return true;
        }
        if !self.picked.is_empty() {
            self.picked.clear();
            cx.notify();
            return true;
        }
        if self.filter.take().is_some() {
            cx.notify();
            return true;
        }
        let has_one = self.selection.current().is_some();
        self.deselect(window, cx);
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
                is_failed: self.states.get(id) == Some(&NodeState::Failed),
                at: Self::seen_by(self.map.camera(), at),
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
}

/// What the row of a project's finished sessions says.
pub fn fold_text(is_unfolded: bool, folded: usize) -> String {
    if is_unfolded {
        "Hide finished".to_owned()
    } else {
        format!("{folded} done")
    }
}

/// Now, in Unix milliseconds.
pub fn unix_now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
