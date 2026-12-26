//! What Fleet's map shows, and what the user does with it. The views beside
//! this draw it.
//!
//! It moves by frames while something moves, and looks around a few times a
//! second otherwise. Nothing is drawn anew at rest.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_client::protocol::{Metrics, Session};
use fleetify_viewmodel::chat::{ChatTranscriptVm, Transcript};
use fleetify_viewmodel::fleet::control::{About, Since};
use fleetify_viewmodel::fleet::face::{servers_of, Activity, Face, Told};
use fleetify_viewmodel::fleet::feed::{feed, unread, Entry, Source, Trail};
use fleetify_viewmodel::fleet::layout::{NodeState, Placed, Size, TreeSession};
use fleetify_viewmodel::fleet::map::{CameraMode, Node};
use fleetify_viewmodel::fleet::pace::{
    LOADING, LOOK_AROUND, METRICS_EVERY, METRICS_SOON, READ_AGAIN, SAID_FOR, SETTLE, WELCOME_AFTER,
    WELCOME_FOR,
};
use fleetify_viewmodel::fleet::stage::{seen_by, Button, MapKey, Stirred, HEAD_TEXT};
use fleetify_viewmodel::observe::Shown;
use gpui::{
    font, px, App, Context, Entity, EventEmitter, FontWeight, KeyDownEvent, MouseButton,
    MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, SharedString, Task, Window,
};

use super::dive::{Dive, Inside};
use super::open::{Keyed, Told as Tells};
use super::talk::Writes;
use crate::assets::system_ui;
use crate::launch::way_in::WayIn;
use crate::state::{not_here_yet, AppState};
use crate::ui::text::wide_in;

/// Of a wheel's notch of three lines, a browser makes 100 px.
const LINE: f32 = 100.0 / 3.0;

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

/// The map said something new.
pub struct Said(pub SharedString);

impl EventEmitter<Said> for Scene {}

/// The user wants to search the map.
pub struct Searched;

impl EventEmitter<Searched> for Scene {}

/// Measures the names of the projects.
type Ruler = Box<dyn Fn(&str, bool) -> f64>;

pub(super) type Stage = fleetify_viewmodel::fleet::stage::Stage<Ruler>;

pub struct Scene {
    pub state: Entity<AppState>,
    pub stage: Stage,
    /// What it said a moment ago.
    said: Option<SharedString>,
    /// What happened, newest first.
    pub feed: Vec<Entry>,
    pub is_feed_open: bool,
    pub is_help_open: bool,
    /// When the feed was last looked at, in Unix milliseconds.
    looked_at: i64,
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
    pub(super) chats: HashMap<String, Followed>,
    metrics: Metrics,
    /// When they were read, or 0 until they are.
    metrics_at: i64,
    since: Since,
    origin: Point<Pixels>,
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
            this.stage.map.set_focused(window.is_window_active());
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
            stage: Stage::new(&locale, reduced, ruler(window, cx)),
            said: None,
            feed: Vec::new(),
            is_feed_open: false,
            is_help_open: false,
            looked_at: unix_now(),
            keyed: None,
            writes_to_all: false,
            confirms_stop: false,
            confirming: Task::ready(()),
            searches: false,
            has_spoken: false,
            dive: None,
            talks: false,
            chats: HashMap::new(),
            metrics: Metrics::default(),
            metrics_at: 0,
            since: Since::default(),
            origin: Point::default(),
            settling: None,
            metering: Task::ready(()),
            saying: Task::ready(()),
            welcoming: Task::ready(()),
            _looks_around: looks_around,
        };
        scene.stage.map.set_focused(window.is_window_active());
        let camera = scene.state.read(cx).remembered.get().camera;
        scene.stage.map.set_camera_mode(camera.into());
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

    /// Sees to what the map asks for after something happened to it.
    pub(super) fn stir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell();
        let Stirred {
            redraws,
            moves,
            selects,
            says,
        } = self.stage.stirred();
        if redraws {
            cx.notify();
        }
        if moves {
            Self::next_frame(window, cx);
        }
        if let Some(says) = says {
            self.say(says, cx);
        }
        // From inside of an agent the user goes on into the next one.
        let selected = self.stage.selection.session();
        let selected = selected.filter(|_| selects && self.dived().is_some());
        if let Some(id) = selected.map(str::to_owned) {
            self.dive(Inside::Agent(id), window, cx);
        }
    }

    /// Does something to the map, and sees to what it then asks for.
    pub(super) fn with_stage<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        what: impl FnOnce(&mut Stage) -> T,
    ) -> T {
        let done = what(&mut self.stage);
        self.stir(window, cx);
        done
    }

    // ── What is on it ──

    /// What a session is called where it is only named.
    pub fn title_of(&self, id: &str) -> SharedString {
        self.stage.title_of(id).to_owned().into()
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
        self.feed = feed(tree.iter().map(|session| Source {
            id: &session.id,
            created_at: session.created_at,
            state: session.state,
            trail: self.chats.get(&session.id).map(|chat| &chat.trail),
        }));
        let turned = self.with_stage(window, cx, |stage| stage.set_sessions(sessions, tree));
        // The figures follow a turn that starts or ends.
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
                let Ok(is_hidden) = this.read_with(cx, |this, _| this.stage.is_hidden()) else {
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

    pub fn is_in(&self, origin: Point<Pixels>, size: Size) -> bool {
        self.origin == origin && self.stage.field() == size
    }

    /// Where the map's view is in the window, and how large.
    pub fn view(&self) -> (Point<Pixels>, Size) {
        (self.origin, self.stage.field())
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
        self.with_stage(window, cx, |stage| stage.set_field(size));
    }

    /// Keeps what the map shows out of its lowest `covered` px.
    pub fn set_covered(&mut self, covered: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.set_covered(covered));
    }

    /// Reads what the open cards tell, where that is out of date.
    fn tell(&mut self) {
        for id in self.stage.unfolded() {
            if let Some(chat) = self.chats.get_mut(id).filter(|chat| !chat.has_told) {
                chat.told.read(&chat.shown.snapshot);
                chat.has_told = true;
            }
        }
    }

    /// Where something on the map is in the view.
    pub fn in_view(&self, at: Placed) -> Placed {
        seen_by(self.camera(), at)
    }

    // ── Time ──

    /// Draws frames until nothing moves any more.
    pub fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.wake();
        self.stir(window, cx);
    }

    fn next_frame(window: &Window, cx: &Context<Self>) {
        let scene = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = scene.update(cx, |scene, cx| scene.frame(window, cx));
        });
    }

    fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.set_reduced(cx.reduce_motion());
        let is_diving = self.advance_dive(self.stage.now(), cx);
        let mut is_busy = self.stage.frame();
        if is_diving {
            self.stage.stay_awake();
            is_busy = true;
        }
        self.stir(window, cx);
        if is_busy {
            Self::next_frame(window, cx);
        }
    }

    /// What is due without a frame.
    fn look_around(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage.is_hidden() {
            return;
        }
        self.stage.set_reduced(cx.reduce_motion());
        self.with_stage(window, cx, |stage| stage.look_around(unix_now()));
        self.state.update(cx, |state, _| state.need_accounts());
        if self.chats.values().any(Followed::is_due) {
            self.sync(window, cx);
        }
    }

    fn set_visible(&mut self, is_visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was_hidden = self.stage.is_hidden();
        let was_away = self.with_stage(window, cx, |stage| stage.set_visible(is_visible));
        if is_visible && was_hidden {
            self.measure_soon(Duration::ZERO, cx);
        }
        if !was_away {
            return;
        }
        self.welcoming = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(WELCOME_AFTER).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.with_stage(window, cx, Stage::greet);
            });
            cx.background_executor().timer(WELCOME_FOR).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.with_stage(window, cx, Stage::end_greeting);
            });
        });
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
        let at = self.local(at);
        self.with_stage(window, cx, |stage| stage.card_at(at))
    }

    pub fn pressed(
        &mut self,
        button: MouseButton,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.local(at);
        if let Some(button) = button_of(button) {
            self.with_stage(window, cx, |stage| stage.pressed(button, at));
        }
    }

    pub fn moved(
        &mut self,
        at: Point<Pixels>,
        held: Option<MouseButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.local(at);
        let is_held = held.and_then(button_of).is_some();
        self.with_stage(window, cx, |stage| stage.moved(at, is_held));
    }

    pub fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::left);
    }

    pub fn released(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = button_of(event.button) else {
            return;
        };
        let (at, count) = (self.local(event.position), event.click_count);
        let picks = event.modifiers.shift || event.modifiers.secondary(cx);
        self.with_stage(window, cx, |stage| {
            if let Some(click) = stage.released(button, at, count, picks) {
                stage.click(click);
            }
        });
    }

    pub fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(event.position);
        let by = event.delta.pixel_delta(px(LINE));
        let (mut dx, mut dy) = (f64::from(f32::from(by.x)), f64::from(f32::from(by.y)));
        if event.modifiers.control || event.modifiers.platform {
            return self.with_stage(window, cx, |stage| stage.zoomed(at, (0.008 * dy).exp()));
        }
        if event.modifiers.shift && dx == 0.0 {
            (dx, dy) = (dy, 0.0);
        }
        let is_notch = matches!(event.delta, ScrollDelta::Lines(_));
        self.with_stage(window, cx, |stage| stage.scrolled(dx, dy, is_notch));
    }

    // ── What is selected ──

    pub(super) fn choose(
        &mut self,
        node: Option<Node>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_stage(window, cx, |stage| stage.choose(node));
    }

    /// Selects a node and brings it into view, up close.
    pub(super) fn go_to(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.go_to(node, false));
    }

    pub fn deselect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(None, window, cx);
    }

    /// Brings all of the project of this name into view.
    pub fn show_project(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.show_project(name));
    }

    pub fn step_waiting(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.step_waiting(forward));
    }

    /// Goes to the next of these sessions, after the one that is selected.
    pub fn next_of(&mut self, sessions: &[String], window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, |stage| stage.next_of(sessions));
    }

    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::back);
    }

    /// Between a close look at what is selected and all that goes on.
    pub fn toggle_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::toggle_zoom);
    }

    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::go_up);
    }

    /// Goes back to the hub and lets the camera follow the work again.
    pub fn recenter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::recenter);
    }

    /// Has the camera do as much on its own as `mode` says, from now on.
    pub fn set_camera_mode(
        &mut self,
        mode: CameraMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stage.map.set_camera_mode(mode);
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
        if let Some(id) = self.stage.selection.session().map(str::to_owned) {
            self.dive(Inside::Agent(id), window, cx);
        }
    }

    /// Leaves the map for the selected session's own page.
    pub fn open_selected(&self, cx: &mut Context<Self>) {
        if let Some(id) = self.stage.selection.session() {
            self.state
                .update(cx, |state, cx| state.open_session(id, cx));
        }
    }

    // ── What the island asks for ──

    /// Shows only the sessions in this state, or all of them again. The others
    /// step back.
    pub fn filter_by(&mut self, state: NodeState, window: &mut Window, cx: &mut Context<Self>) {
        let state = Some(state).filter(|state| self.stage.filter != Some(*state));
        self.show_only(state, window, cx);
    }

    pub fn show_only(
        &mut self,
        state: Option<NodeState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_stage(window, cx, |stage| stage.show_only(state));
    }

    /// Whether the user searches the map.
    pub fn is_searched(&self) -> bool {
        self.searches || self.stage.is_searched()
    }

    /// Lets the sessions step back that a search doesn't find. `None` once
    /// there is no search any more.
    pub fn show_found(&mut self, found: Option<HashSet<String>>, cx: &mut Context<Self>) {
        self.stage.show_found(found);
        cx.notify();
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
        self.with_stage(window, cx, |stage| stage.go_to_session(id));
    }

    /// Stops every agent that works.
    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        let working = self.stage.all_in(NodeState::Working);
        let ids: Vec<_> = working.map(|session| session.id.clone()).collect();
        self.stop(&ids, cx);
    }

    /// Stops those of these agents that work.
    pub fn stop(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let ids: Vec<_> = ids.iter().filter(|id| self.stage.works(id)).collect();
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
        self.stage.stop_bringing();
        let typed = stroke.key_char.as_deref().unwrap_or(&stroke.key);
        match typed {
            "a" | "A" | "d" | "D" | "l" | "L" | "?" if repeats => {}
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
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.reply_to(&id, window, cx);
                }
            }
            "a" | "A" => self.permit_selected(true, false, window, cx),
            "d" | "D" => self.permit_selected(false, false, window, cx),
            _ => match (&*stroke.key, MapKey::of(typed, &stroke.key)) {
                (_, Some(MapKey::Number(number))) if self.pick_answer(number, cx) => {}
                (_, Some(key)) => self.stage.key(key),
                ("enter", None) if repeats => {}
                ("enter", None) => self.enter(window, cx),
                ("space", None) => self.toggle_selected(window, cx),
                _ => return false,
            },
        }
        self.with_stage(window, cx, Stage::key_used);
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
                    self.with_stage(window, cx, |stage| stage.numbered(number));
                }
            }
            _ if stroke.key == "enter" && !repeats => cx.emit(Writes),
            _ => return stroke.key == "enter",
        }
        self.stage.keyboard = true;
        cx.notify();
        true
    }

    /// Opens or closes what is selected.
    fn toggle_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, Stage::toggle_selected);
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_picked(window, cx) {
            return;
        }
        match self.stage.selection.current().cloned() {
            None => self.step_waiting(true, window, cx),
            Some(Node::Head(key)) => {
                self.with_stage(window, cx, |stage| stage.fit_project(&key));
            }
            Some(Node::Fold(key)) => {
                self.with_stage(window, cx, |stage| stage.toggle_finished(&key));
            }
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
        self.with_stage(window, cx, Stage::escape)
    }
}

/// The button of the map's that a button of the mouse is.
fn button_of(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Middle => Some(Button::Middle),
        _ => None,
    }
}

fn ruler(window: &Window, cx: &App) -> Ruler {
    let system = window.text_system().clone();
    let family = system_ui(cx);
    Box::new(move |text, is_bold| {
        let mut font = font(family.clone());
        if is_bold {
            font.weight = FontWeight::SEMIBOLD;
        }
        f64::from(wide_in(&system, text, font, HEAD_TEXT))
    })
}

/// Now, in Unix milliseconds.
pub fn unix_now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
