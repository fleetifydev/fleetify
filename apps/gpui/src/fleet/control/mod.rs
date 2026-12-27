//! The control centre: the island opened (`fleet/fleet-island-panel.tsx`).
//!
//! It is one list at a time beside the picked row's details, and all of it is
//! at hand from its search field. What it shows is made in
//! `fleetify_viewmodel::fleet::control`; it is drawn anew when that changes.

mod blocks;
pub(super) mod parts;
mod show;
mod tiles;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::KeyCheck;
use fleetify_desktop::config::{self, SessionDefault};
use fleetify_desktop::git_host::host_get_pr_status;
use fleetify_desktop::system::on_the_clock;
use fleetify_viewmodel::fleet::camera::Base;
use fleetify_viewmodel::fleet::control::find::commands;
use fleetify_viewmodel::fleet::control::{
    About, Act, Agent, Block, Checks, Controls, Deed, Fleet, Group, Pull, Row, Rules, Section,
    Subject,
};
use fleetify_viewmodel::fleet::map::CameraMode;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, ScrollHandle, SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState, TextareaState};
use tokio::sync::mpsc::{self, UnboundedSender};

use self::tiles::Tiles;
use super::scene::{unix_now, Scene};
use crate::settings::Tab;
use crate::state::AppState;
use crate::ui::field::{area, field};
use crate::ui::scroll::SmoothScroll;

pub use self::show::{HEIGHT, WIDTH};

/// How long after a change on the map it is looked at. The map changes with
/// every frame that it moves by.
const LOOKS: Duration = Duration::from_millis(100);
/// How often the times on it are looked at.
const TICKS: Duration = Duration::from_secs(1);
/// How often the picked project's pull request is asked for.
const PULLS: Duration = Duration::from_secs(30);

/// It wants to close.
pub struct Closed;

impl EventEmitter<Closed> for Control {}

/// The user is at work in it, so it stays open until it is closed.
pub struct Held;

impl EventEmitter<Held> for Control {}

/// What the sections say of themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Badges {
    urgent: usize,
    agents: usize,
    projects: usize,
    troubles: usize,
}

/// What its foot shows of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Foot {
    mode: CameraMode,
    /// The user holds the camera, so it doesn't follow the work.
    is_steered: bool,
    /// In percent.
    zoom: i32,
    has_open_card: bool,
    unread: usize,
}

impl Foot {
    fn of(scene: &Scene) -> Self {
        let mode = scene.stage.map.camera_mode();
        Self {
            mode,
            is_steered: scene.stage.map.camera_base() == Base::User && mode != CameraMode::Still,
            zoom: (scene.stage.map.camera().2 * 100.0).round() as i32,
            has_open_card: scene.stage.has_open_card(),
            unread: scene.unread(),
        }
    }
}

/// `FLEET.md`, as far as it is known.
enum Known {
    Reading,
    Unreadable,
    Read(String),
}

/// What it shows, but for its foot.
#[derive(Default, PartialEq)]
struct Shown {
    badges: Badges,
    groups: Vec<Group>,
    blocks: Vec<Block>,
}

pub struct Control {
    scene: Entity<Scene>,
    state: Entity<AppState>,
    section: Section,
    field: Entity<InputState>,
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
    foot: Foot,

    // What it reads itself.
    keys: Option<BTreeMap<String, KeyCheck>>,
    default: SessionDefault,
    /// Writes one after the other what new sessions start with.
    saves: Option<UnboundedSender<SessionDefault>>,
    rules: Known,
    /// Where `FLEET.md` is edited, once it is shown.
    editor: Option<Entity<TextareaState>>,
    /// Its last change couldn't be saved.
    has_unsaved: bool,
    /// The folder whose pull request is asked for, and that once it is known.
    pull: Option<(String, Option<Pull>)>,
    pulling: Task<()>,
    tiles: Option<Entity<Tiles>>,

    tabs: ScrollHandle,
    list: SmoothScroll,
    details: SmoothScroll,
    /// The picked row has yet to come into view.
    reveals: Rc<Cell<bool>>,
    looking: Option<Task<()>>,
    _ticks: Task<()>,
}

/// How many lines the editor of the rules has room for.
const LINES: usize = 12;

impl Control {
    /// Opens on what waits for the user, else on the agents.
    pub fn new(scene: Entity<Scene>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        const HINT: &str = "Search agents, projects, settings, commands";
        let state = scene.read(cx).state.clone();
        let field = field(HINT, window, cx);
        cx.subscribe_in(&field, window, Self::typed).detach();
        cx.observe_in(&scene, window, |this, _, window, cx| {
            this.look_soon(window, cx)
        })
        .detach();
        let mcp = state.read(cx).mcp.clone();
        cx.observe_in(&mcp, window, |this, _, window, cx| {
            this.look_soon(window, cx)
        })
        .detach();
        mcp.update(cx, |mcp, cx| mcp.read_quietly(cx));

        let shared = state.read(cx);
        let dir = shared.services.data_dir();
        let default = dir.as_deref().map(|dir| {
            let config = config::load_config_from(dir);
            config::session_default_from(&config)
        });
        let saves = dir.map(|dir| {
            let (saves, mut to_save) = mpsc::unbounded_channel::<SessionDefault>();
            shared.runtime.spawn_blocking(move || {
                while let Some(default) = to_save.blocking_recv() {
                    if let Err(error) = config::save_session_default(&dir, &default) {
                        tracing::warn!(%error, "the session default couldn't be saved");
                    }
                }
            });
            saves
        });
        let ticks = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICKS).await;
            if this.update_in(cx, Self::look).is_err() {
                return;
            }
        });
        let foot = Foot::of(scene.read(cx));
        let mut control = Self {
            scene,
            state,
            section: Section::Agents,
            field,
            query: String::new(),
            pick: None,
            act: None,
            asked: None,
            shown: Shown::default(),
            foot,
            keys: None,
            default: default.unwrap_or_default(),
            saves,
            rules: Known::Reading,
            editor: None,
            has_unsaved: false,
            pull: None,
            pulling: Task::ready(()),
            tiles: None,
            tabs: ScrollHandle::new(),
            list: SmoothScroll::default(),
            details: SmoothScroll::default(),
            reveals: Rc::default(),
            looking: None,
            _ticks: ticks,
        };
        control.look(window, cx);
        if control.shown.badges.urgent > 0 {
            control.section = Section::Overview;
            control.look(window, cx);
        }
        control.show_tab();
        control.check_keys(window, cx);
        control.read_rules(window, cx);
        control
    }

    /// Gives the keyboard to its search field.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    // ── What it shows ──

    fn look_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let foot = Foot::of(self.scene.read(cx));
        if self.foot != foot {
            self.foot = foot;
            cx.notify();
        }
        if self.looking.is_some() {
            return;
        }
        self.looking = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LOOKS).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.looking = None;
                this.look(window, cx);
            });
        }));
    }

    /// Whether the editor holds something else than the file, or will.
    fn is_edited(&self, cx: &Context<Self>) -> bool {
        match (&self.rules, &self.editor) {
            (Known::Read(saved), Some(editor)) => *editor.read(cx).value() != **saved,
            // It is about to be made, with what was written before.
            (Known::Read(saved), None) => {
                let draft = self.state.read(cx).rules_draft.as_ref();
                draft.is_some_and(|draft| draft != saved)
            }
            _ => false,
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_edited = self.is_edited(cx);
        let scene = self.scene.read(cx);
        let state = self.state.read(cx);
        let query = self.query.trim();
        let idle = Rc::new(About::default());
        let abouts: Vec<_> = scene
            .stage
            .map
            .sessions()
            .iter()
            .map(|of| {
                let chat = scene.chats.get(&of.id);
                chat.map_or_else(|| idle.clone(), |chat| chat.about())
            })
            .collect();
        let agents = scene.stage.map.sessions().iter().zip(&abouts);
        let agents = agents.filter_map(|(of, about)| {
            let session = scene.stage.session(&of.id)?;
            let chat = scene.chats.get(&of.id);
            let shown = chat.map(|chat| &chat.shown.snapshot);
            let last = chat.and_then(|chat| chat.trail.last_at);
            Some(Agent {
                session,
                state: of.state,
                project: match session.project_path.as_str() {
                    "" => "",
                    _ => &of.project,
                },
                about,
                at: last.or(Some(of.created_at)),
                live: shown.and_then(|shown| shown.live.as_ref()),
                context: shown.and_then(|shown| shown.context),
            })
        });
        let lineup = state.lineup();
        let model = self.default.model.as_ref();
        let pull = self.pull.as_ref().and_then(|(_, pull)| pull.as_ref());
        let fleet = Fleet {
            now: unix_now(),
            clock: &on_the_clock,
            agents: agents.collect(),
            usage: state.usage(),
            metrics: scene.metrics(),
            since: scene.since(),
            servers: state.mcp.read(cx).known().all(),
            keys: self.keys.as_ref(),
            camera: scene.stage.map.camera_mode(),
            effort: self.default.effort.as_deref(),
            model: model.map(|(agent, model)| (agent.as_str(), model.as_str())),
            rules: match &self.rules {
                Known::Reading => Rules::Reading,
                Known::Unreadable => Rules::Unreadable,
                Known::Read(text) => Rules::Read {
                    text,
                    is_changed: is_edited,
                },
            },
            pull,
            catalogue: &lineup.agents,
            bypass_allowed: lineup.bypass_allowed,
        };
        let (groups, found) = if query.is_empty() {
            (fleet.groups(self.section), None)
        } else {
            let found = fleet.found(query).into_iter().map(str::to_owned);
            let groups = fleet.search(query, commands(&scene.standing()));
            (groups, Some(found.collect()))
        };
        let picked = picked(&groups, self.pick.as_ref());
        let blocks = fleet.detail(picked);
        let folder = picked.and_then(|row| match &row.about {
            Subject::Project(_) => folder_of(row),
            _ => None,
        });
        let shown = Shown {
            badges: Badges {
                urgent: fleet.urgent(),
                agents: fleet.agents.len(),
                projects: fleet.project_count(),
                troubles: fleet.troubles(),
            },
            blocks,
            groups,
        };
        drop(fleet);
        self.scene
            .update(cx, |scene, cx| scene.show_found(found, cx));
        self.follow_pull(folder, window, cx);
        self.set_controls(controls_in(&shown.blocks).cloned(), window, cx);
        if self.editor.is_none() && has_rules(&shown.blocks) {
            self.edit_rules(window, cx);
        }
        if self.shown != shown {
            self.shown = shown;
            self.keep_acts();
            cx.notify();
        }
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.shown.groups.iter().flat_map(|group| &group.rows)
    }

    /// The picked row: the first if that isn't there any more.
    fn row(&self) -> Option<&Row> {
        picked(&self.shown.groups, self.pick.as_ref())
    }

    fn acts(&self) -> &[Act] {
        self.row().map_or(&[], |row| &row.acts)
    }

    /// Where the action is that has the keys.
    fn act_at(&self) -> Option<usize> {
        self.place_of(self.act.as_ref()?)
    }

    fn place_of(&self, deed: &Deed) -> Option<usize> {
        self.acts().iter().position(|act| act.does.is_same(deed))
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

    fn go_to_act(&mut self, nth: usize, cx: &mut Context<Self>) {
        self.pin();
        let last = self.acts().len().saturating_sub(1);
        let act = self.acts().get(nth.min(last));
        self.act = act.map(|act| act.does.clone());
        cx.notify();
    }

    fn set_controls(
        &mut self,
        controls: Option<Controls>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(controls) = controls else {
            self.settle(cx);
            self.tiles = None;
            return;
        };
        let known = self.tiles.as_ref();
        if let Some(tiles) = known.filter(|tiles| tiles.read(cx).is_of(&controls)) {
            tiles.update(cx, |tiles, cx| tiles.take(controls, window, cx));
        } else {
            self.settle(cx);
            let state = self.state.clone();
            let tiles = cx.new(|cx| Tiles::new(state, controls, window, cx));
            cx.subscribe(&tiles, |_, _, _: &Held, cx| cx.emit(Held))
                .detach();
            self.tiles = Some(tiles);
        }
    }

    /// Keeps the cap that is typed, before its field goes.
    pub fn settle(&self, cx: &mut Context<Self>) {
        if let Some(tiles) = &self.tiles {
            tiles.update(cx, |tiles, cx| tiles.set_cap(cx));
        }
    }

    // ── What it reads ──

    fn check_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let client = state.client.clone();
        let asked = state
            .runtime
            .spawn(async move { client.check_keys().await });
        cx.spawn_in(window, async move |this, cx| {
            // Without an answer, what was known before stays.
            if let Ok(Ok(keys)) = asked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.keys = Some(keys.into_iter().collect());
                    this.look(window, cx);
                });
            }
        })
        .detach();
    }

    fn read_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let client = state.client.clone();
        let asked = state
            .runtime
            .spawn(async move { client.fleet_rules().await });
        cx.spawn_in(window, async move |this, cx| {
            let read = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.rules = match read {
                    Ok(Ok(Some(rules))) => Known::Read(rules),
                    _ => Known::Unreadable,
                };
                this.look(window, cx);
            });
        })
        .detach();
    }

    /// Makes the editor of `FLEET.md`, once that is read.
    fn edit_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const HINT: &str = "What every agent should know and keep to…";
        let Known::Read(saved) = &self.rules else {
            return;
        };
        // What was written before, but not saved.
        let draft = self.state.read(cx).rules_draft.clone();
        let text = SharedString::from(draft.unwrap_or_else(|| saved.clone()));
        let editor = cx.new(|cx| area(window, cx).rows(LINES).placeholder(HINT));
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.has_unsaved = false;
                this.keep_draft(cx);
                this.look(window, cx);
                cx.notify();
            }
            InputEvent::Focus => {
                cx.emit(Held);
                cx.notify();
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => cx.notify(),
        })
        .detach();
        self.editor = Some(editor);
    }

    /// Keeps what is written but not saved, for when it opens again.
    fn keep_draft(&self, cx: &mut Context<Self>) {
        let editor = self.editor.as_ref().filter(|_| self.is_edited(cx));
        let draft = editor.map(|editor| editor.read(cx).value().to_string());
        self.state.update(cx, |state, _| state.rules_draft = draft);
    }

    fn save_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone().filter(|_| self.is_edited(cx)) else {
            return;
        };
        let rules = editor.read(cx).value().to_string();
        let shared = self.state.clone();
        let state = shared.read(cx);
        let client = state.client.clone();
        let sent = rules.clone();
        let asked = state
            .runtime
            .spawn(async move { client.set_fleet_rules(&sent).await });
        cx.spawn_in(window, async move |this, cx| {
            let saved = asked.await;
            // It may be closed by now.
            shared.update(cx, |state, _| {
                if matches!(saved, Ok(Ok(_))) && state.rules_draft.as_ref() == Some(&rules) {
                    state.rules_draft = None;
                }
            });
            let _ = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(Ok(rules)) => {
                        this.rules = Known::Read(rules);
                        this.has_unsaved = false;
                    }
                    _ => this.has_unsaved = true,
                }
                this.keep_draft(cx);
                this.look(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks every so often for the pull request of the branch in `folder`,
    /// while a project is picked.
    fn follow_pull(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pull.as_ref().map(|(of, _)| of) == folder.as_ref() {
            return;
        }
        self.pull = folder.clone().map(|folder| (folder, None));
        let Some(folder) = folder.map(PathBuf::from) else {
            self.pulling = Task::ready(());
            return;
        };
        let runtime = self.state.read(cx).runtime.clone();
        self.pulling = cx.spawn_in(window, async move |this, cx| loop {
            let folder = folder.clone();
            let asked = runtime
                .spawn(async move { host_get_pr_status(&folder, None, None, None).await })
                .await;
            let pull = asked.ok().as_ref().and_then(pull_in);
            let kept = this.update_in(cx, |this, window, cx| {
                if let Some((_, known)) = &mut this.pull {
                    *known = pull;
                }
                this.look(window, cx);
            });
            if kept.is_err() {
                return;
            }
            cx.background_executor().timer(PULLS).await;
        });
    }

    fn save_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(saves) = &self.saves {
            // It only fails once the app ends.
            let _ = saves.send(self.default.clone());
        }
        self.look(window, cx);
    }

    // ── What the user does in it ──

    fn typed(
        &mut self,
        field: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Focus => cx.emit(Held),
            InputEvent::Change => {
                let text = field.read(cx).value();
                let query: String = text.chars().filter(|c| !c.is_control()).collect();
                if *text != *query {
                    let query = query.clone();
                    field.update(cx, |field, cx| field.set_value(query, window, cx));
                }
                if self.query != query {
                    self.query = query;
                    self.pick = None;
                    self.leave_acts();
                    self.changed(window, cx);
                }
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => {}
        }
    }

    /// Something else is listed, or picked.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick.is_none() {
            self.list.reset();
        }
        self.reveals.set(true);
        self.details.reset();
        self.look(window, cx);
        cx.notify();
    }

    fn leave_acts(&mut self) {
        self.act = None;
        self.asked = None;
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.field
            .update(cx, |field, cx| field.set_value("", window, cx));
    }

    fn show_tab(&self) {
        let at = Section::ALL.iter().position(|of| *of == self.section);
        // Beside the last one is the room that the row ends with.
        let is_last = at == Some(Section::ALL.len() - 1);
        self.tabs
            .scroll_to_item(at.unwrap_or(0) + usize::from(is_last));
    }

    pub fn go(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.pick = None;
        self.leave_acts();
        self.clear(window, cx);
        self.show_tab();
        self.focus(window, cx);
        self.changed(window, cx);
    }

    fn pick(&mut self, about: Subject, window: &mut Window, cx: &mut Context<Self>) {
        if self.row().is_some_and(|row| row.about == about) {
            self.pick = Some(about);
            return;
        }
        self.pick = Some(about);
        self.leave_acts();
        self.changed(window, cx);
    }

    /// Picks the row that is this many further.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(act) = self.act_at() {
            return self.go_to_act(act.saturating_add_signed(by), cx);
        }
        let picked = self.row().map(|row| &row.about);
        let at = self.rows().position(|row| Some(&row.about) == picked);
        let last = self.rows().count().saturating_sub(1);
        let to = at.unwrap_or(0).saturating_add_signed(by).min(last);
        let about = self.rows().nth(to).map(|row| row.about.clone());
        if let Some(about) = about {
            self.pick(about, window, cx);
        }
    }

    /// The right arrow key. False when it is for the field.
    fn further(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(act) = self.act_at() {
            self.go_to_act(act + 1, cx);
            return true;
        }
        let field = self.field.read(cx);
        let (at, end) = (field.selected_range(), field.value().len());
        if at != (end..end) || self.acts().is_empty() {
            return false;
        }
        self.go_to_act(0, cx);
        true
    }

    /// The left arrow key. False when it is for the field.
    fn nearer(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(act) = self.act_at() else {
            return false;
        };
        match act.checked_sub(1) {
            Some(before) => self.go_to_act(before, cx),
            None => {
                self.act = None;
                cx.notify();
            }
        }
        true
    }

    /// One step back: from the actions, then from the search, then out.
    fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.act.take().is_some() {
            cx.notify();
        } else if self.query.is_empty() {
            cx.emit(Closed);
        } else {
            self.pick = None;
            self.clear(window, cx);
            self.changed(window, cx);
        }
    }

    fn enter(&mut self, dives: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A key that is held down answers once.
        if self.state.read(cx).held.is_repeated() {
            return;
        }
        let Some(row) = self.row() else { return };
        if let Some(dive) = row.dive.clone().filter(|_| dives) {
            return self.carry_out(dive, window, cx);
        }
        match (self.act_at(), &row.primary) {
            (Some(act), _) => self.press(act, window, cx),
            (None, Some(primary)) => self.carry_out(primary.clone(), window, cx),
            (None, None) => self.press(0, window, cx),
        }
    }

    /// A double click on the picked row.
    fn dive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let deed = self
            .row()
            .and_then(|row| row.dive.clone().or(row.primary.clone()));
        if let Some(deed) = deed {
            self.carry_out(deed, window, cx);
        }
    }

    /// Presses the action at `nth`, which may want that twice.
    fn press(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(act) = self.acts().get(nth).cloned() else {
            return;
        };
        let is_asked = self.asked.as_ref().is_some_and(|of| act.does.is_same(of));
        if act.asks && !is_asked {
            self.pin();
            self.asked = Some(act.does);
            return cx.notify();
        }
        self.asked = None;
        self.carry_out(act.does, window, cx);
        cx.notify();
    }

    /// Whether a session still asks for what is shown of it. It may ask for the
    /// next thing since a moment ago.
    fn is_asked(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.scene.read(cx).asks_as_told(id) {
            return false;
        }
        let was = self.row().map(|row| (row.about.clone(), row.sub.clone()));
        self.look(window, cx);
        was == self.row().map(|row| (row.about.clone(), row.sub.clone()))
    }

    fn carry_out(&mut self, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        if let Deed::Allow { id, .. } | Deed::Deny(id) | Deed::Answer { id, .. } = &deed {
            let id = id.clone();
            if !self.is_asked(&id, window, cx) {
                return;
            }
        }
        if deed.closes() {
            cx.emit(Closed);
        }
        let scene = self.scene.clone();
        let open = |tab: Tab, cx: &mut Context<Self>| {
            let state = self.state.clone();
            state.update(cx, |state, cx| state.open_settings(tab, cx));
        };
        match deed {
            Deed::OpenAccounts | Deed::OpenProviders => open(Tab::Providers, cx),
            Deed::CheckSignIn => self.state.update(cx, |state, _| state.read_accounts()),
            Deed::SaveRules => self.save_rules(window, cx),
            Deed::Effort(effort) => {
                self.default.effort = Some(effort.to_owned());
                self.save_default(window, cx);
            }
            Deed::CheckServer(name) => {
                let mcp = self.state.read(cx).mcp.clone();
                // It goes on without being waited for.
                drop(mcp.update(cx, |mcp, cx| mcp.probe(&name, cx)));
            }
            Deed::CheckKeys => self.check_keys(window, cx),
            deed => scene.update(cx, |scene, cx| scene.carry_deed(deed, window, cx)),
        }
        self.look(window, cx);
    }
}

fn picked<'a>(groups: &'a [Group], pick: Option<&Subject>) -> Option<&'a Row> {
    let rows = || groups.iter().flat_map(|group| &group.rows);
    let picked = pick.and_then(|pick| rows().find(|row| row.about == *pick));
    picked.or_else(|| rows().next())
}

/// The folder of a project's row: where a new session for it starts.
fn folder_of(row: &Row) -> Option<String> {
    row.acts.iter().find_map(|act| match &act.does {
        Deed::New(folder) => folder.clone(),
        _ => None,
    })
}

/// The agent's controls among the details, if they are there.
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

/// The pull request in what GitHub was found to say of a branch.
fn pull_in(status: &serde_json::Value) -> Option<Pull> {
    if status["ok"] != true {
        return None;
    }
    let pull = &status["pr"];
    let text = |of: &str| pull[of].as_str().unwrap_or_default().to_owned();
    let count = |of: &serde_json::Value| of.as_u64().unwrap_or_default();
    let checks = &pull["checks"];
    Some(Pull {
        number: pull["number"].as_u64()?,
        is_draft: pull["isDraft"] == true,
        state: text("state"),
        head: text("headRefName"),
        base: text("baseRefName"),
        checks: Checks {
            total: count(&checks["total"]),
            passing: count(&checks["passing"]),
            failing: count(&checks["failing"]),
            pending: count(&checks["pending"]),
        },
        has_conflicts: pull["mergeable"] == "CONFLICTING",
        comments: count(&pull["commentsCount"]),
    })
}
