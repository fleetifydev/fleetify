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
use fleetify_viewmodel::fleet::control::desk::{Back, Desk, Foot, HINT, RULES_HINT};
use fleetify_viewmodel::fleet::control::{
    About, Agent, Controls, Deed, Fleet, Pull, Rules, Section, Subject,
};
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

/// `FLEET.md`, as far as it is known.
enum Known {
    Reading,
    Unreadable,
    Read(String),
}

pub struct Control {
    scene: Entity<Scene>,
    state: Entity<AppState>,
    field: Entity<InputState>,
    /// What the user is at.
    desk: Desk,
    foot: Foot,

    // What it reads itself.
    keys: Option<BTreeMap<String, KeyCheck>>,
    default: SessionDefault,
    /// Writes one after the other what new sessions start with.
    saves: Option<UnboundedSender<SessionDefault>>,
    rules: Known,
    /// Where `FLEET.md` is edited, once it is shown.
    editor: Option<Entity<TextareaState>>,
    /// Saves it, one time after the other.
    rules_saves: UnboundedSender<String>,
    /// What it is to say, until it was saved.
    saving: Option<String>,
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
        let rules_saves = Self::saving_rules(&state, window, cx);
        let ticks = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICKS).await;
            if this.update_in(cx, Self::look).is_err() {
                return;
            }
        });
        let foot = foot_of(scene.read(cx));
        let mut control = Self {
            scene,
            state,
            field,
            desk: Desk::default(),
            foot,
            keys: None,
            default: default.unwrap_or_default(),
            saves,
            rules: Known::Reading,
            editor: None,
            rules_saves,
            saving: None,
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
        if control.desk.go_to_urgent() {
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
        let foot = foot_of(self.scene.read(cx));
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
            let chat = chat.map(|chat| (&chat.shown.snapshot, &chat.trail));
            Some(Agent::new(session, of, about, chat))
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
            mode: state.remembered.get().fleet_mode,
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
        let looked = self.desk.look(&fleet, || scene.standing());
        drop(fleet);
        self.scene
            .update(cx, |scene, cx| scene.show_found(looked.found, cx));
        let folder = self.desk.folder().map(str::to_owned);
        self.follow_pull(folder, window, cx);
        let controls = self.desk.shown().controls().cloned();
        self.set_controls(controls, window, cx);
        if self.editor.is_none() && self.desk.shown().has_rules() {
            self.edit_rules(window, cx);
        }
        if looked.is_new {
            cx.notify();
        }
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
        let Known::Read(saved) = &self.rules else {
            return;
        };
        // What was written before, but not saved.
        let draft = self.state.read(cx).rules_draft.clone();
        let text = SharedString::from(draft.unwrap_or_else(|| saved.clone()));
        let editor = cx.new(|cx| area(window, cx).rows(LINES).placeholder(RULES_HINT));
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
        // What was read is about to be something else while it is saved.
        let is_kept = self.saving.is_some() || self.is_edited(cx);
        let editor = self.editor.as_ref().filter(|_| is_kept);
        let draft = editor.map(|editor| editor.read(cx).value().to_string());
        self.state.update(cx, |state, _| state.rules_draft = draft);
    }

    /// Has what is written saved, if `FLEET.md` won't say that already.
    fn save_rules(&mut self, cx: &Context<Self>) {
        let (Known::Read(saved), Some(editor)) = (&self.rules, &self.editor) else {
            return;
        };
        let rules = editor.read(cx).value().to_string();
        if rules != *self.saving.as_ref().unwrap_or(saved) {
            self.saving = Some(rules.clone());
            // It only fails once the app ends.
            let _ = self.rules_saves.send(rules);
        }
    }

    /// Saves what comes, one time after the other so that `FLEET.md` ends up
    /// with what was written last.
    fn saving_rules(
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> UnboundedSender<String> {
        let (saves, mut to_save) = mpsc::unbounded_channel::<String>();
        let shared = state.clone();
        let state = state.read(cx);
        let (client, runtime) = (state.client.clone(), state.runtime.clone());
        cx.spawn_in(window, async move |this, cx| {
            while let Some(mut rules) = to_save.recv().await {
                while let Ok(newer) = to_save.try_recv() {
                    rules = newer;
                }
                let (client, sent) = (client.clone(), rules.clone());
                let saved = runtime
                    .spawn(async move { client.set_fleet_rules(&sent).await })
                    .await;
                let saved = saved.ok().and_then(Result::ok);
                // It may be closed by now.
                shared.update(cx, |state, _| {
                    let draft = &mut state.rules_draft;
                    draft.take_if(|draft| saved.is_some() && *draft == rules);
                });
                let _ = this.update_in(cx, |this, window, cx| {
                    this.saving.take_if(|saving| *saving == rules);
                    this.has_unsaved = saved.is_none();
                    if let Some(rules) = saved {
                        this.rules = Known::Read(rules);
                    }
                    this.keep_draft(cx);
                    this.look(window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
        saves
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
            let pull = asked.ok().as_ref().and_then(Pull::of);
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
                if self.desk.search(&query) {
                    self.changed(window, cx);
                }
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => {}
        }
    }

    /// Something else is listed, or picked.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.desk.has_pick() {
            self.list.reset();
        }
        self.reveals.set(true);
        self.details.reset();
        self.look(window, cx);
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field
            .update(cx, |field, cx| field.set_value("", window, cx));
    }

    fn show_tab(&self) {
        let at = Section::ALL
            .iter()
            .position(|of| *of == self.desk.section());
        // Beside the last one is the room that the row ends with.
        let is_last = at == Some(Section::ALL.len() - 1);
        self.tabs
            .scroll_to_item(at.unwrap_or(0) + usize::from(is_last));
    }

    pub fn go(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.desk.go(section);
        self.clear(window, cx);
        self.show_tab();
        self.focus(window, cx);
        self.changed(window, cx);
    }

    fn pick(&mut self, about: Subject, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.pick(about) {
            self.changed(window, cx);
        }
    }

    /// Picks the row that is this many further, or the action.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.step(by) {
            self.changed(window, cx);
        }
        cx.notify();
    }

    /// The right arrow key. False when it is for the field.
    fn further(&mut self, cx: &mut Context<Self>) -> bool {
        let field = self.field.read(cx);
        let (at, end) = (field.selected_range(), field.value().len());
        cx.notify();
        self.desk.further(at == (end..end))
    }

    /// The left arrow key. False when it is for the field.
    fn nearer(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.desk.nearer()
    }

    /// One step back: from the actions, then from the search, then out.
    fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.desk.step_back() {
            Back::Acts => cx.notify(),
            Back::Search => {
                self.clear(window, cx);
                self.changed(window, cx);
            }
            Back::Control => cx.emit(Closed),
        }
    }

    fn enter(&mut self, dives: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A key that is held down answers once.
        if !self.state.read(cx).held.is_repeated() {
            let deed = self.desk.enter(dives);
            self.follow(deed, window, cx);
        }
    }

    /// A double click on the picked row.
    fn dive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(self.desk.dive(), window, cx);
    }

    /// Presses the action at `nth`, which may want that twice.
    fn press(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let deed = self.desk.press(nth);
        self.follow(deed, window, cx);
    }

    fn follow(&mut self, deed: Option<Deed>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(deed) = deed {
            self.carry_out(deed, window, cx);
        }
        cx.notify();
    }

    /// Whether a session still asks for what is shown of it. It may ask for the
    /// next thing since a moment ago.
    fn is_asked(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.scene.read(cx).asks_as_told(id) {
            return false;
        }
        let says = |desk: &Desk| desk.row().map(|row| (row.about.clone(), row.sub.clone()));
        let was = says(&self.desk);
        self.look(window, cx);
        was == says(&self.desk)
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
            Deed::SaveRules => self.save_rules(cx),
            Deed::Mode(mode) => self.state.update(cx, |state, cx| {
                state.remembered.update(|kept| kept.fleet_mode = mode);
                cx.notify();
            }),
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

fn foot_of(scene: &Scene) -> Foot {
    Foot::of(&scene.stage, scene.unread())
}
