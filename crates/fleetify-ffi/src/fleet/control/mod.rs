//! The control centre: the island opened. Swift holds one while it is open. It
//! has it [`look`](FleetControl::look) whenever something may have changed, and
//! after everything that the user does in it.
//!
//! What is done to the map's sessions happens here. What is left to the app,
//! such as to go to another page, is told in what the calls return.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleetify_client::protocol::{KeyCheck, SessionChange};
use fleetify_client::Client;
use fleetify_desktop::config::{self, SessionDefault};
use fleetify_desktop::git_host::host_get_pr_status;
use fleetify_desktop::system::on_the_clock;
use fleetify_host::mcp_servers::{Known as KnownServers, McpStore};
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::chat::asking::{choice, one_choice};
use fleetify_viewmodel::chat::{ChatsVm, Transcript};
use fleetify_viewmodel::fleet::answer::{answered, permitted};
use fleetify_viewmodel::fleet::branch;
use fleetify_viewmodel::fleet::control::desk::{Back, Desk, Foot, HINT, RULES_HINT};
use fleetify_viewmodel::fleet::control::find::{camera_says, Order, SessionOrder};
use fleetify_viewmodel::fleet::control::{About, Agent, Deed, Fleet, Pull, Rules, Section};
use fleetify_viewmodel::fleet::map::CameraMode;
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::sessions::CommandError;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;

use self::shown::{key_of, FleetDesk, FleetFoot, FleetFootButton};
use super::dive::FleetInside;
use super::open::FleetDeed;
use super::{unix_now, FleetMap, Seat};
use crate::core::Core;

pub(crate) mod shown;

/// How often the picked project's pull request is asked for.
const PULLS: Duration = Duration::from_secs(30);

/// What was written of `FLEET.md` but not saved, for when it opens again.
pub(crate) type RulesDraft = Arc<Mutex<Option<String>>>;

/// What the search field says while it is empty.
#[uniffi::export]
pub fn fleet_search_hint() -> String {
    HINT.to_owned()
}

/// The same of the one where `FLEET.md` is written.
#[uniffi::export]
pub fn fleet_rules_hint() -> String {
    RULES_HINT.to_owned()
}

/// A limit in dollars as it is written in its field. Nothing for none.
#[uniffi::export]
pub fn fleet_limit(limit: Option<f64>) -> String {
    let limit = limit.filter(|limit| *limit > 0.0);
    limit.map_or_else(String::new, |limit| limit.to_string())
}

/// What a step back led out of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetDeskBack {
    Acts,
    Search,
    /// It is to be closed.
    Desk,
}

/// What is left to do once something was pressed.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetDeskOutcome {
    /// The control centre closes.
    pub closes: bool,
    pub errand: Option<FleetDeskErrand>,
}

/// What the app has to do itself.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FleetDeskErrand {
    OpenProviders,
    /// Goes to the page of a session.
    OpenSession {
        id: String,
    },
    /// Opens the composer to write to a session.
    Write {
        id: String,
    },
    /// The same to all that work.
    WriteAll,
    /// Opens the page for a new session, in a folder.
    New {
        folder: Option<String>,
    },
    Archive {
        ids: Vec<String>,
    },
    CarryOut {
        id: String,
        deed: FleetDeed,
    },
    /// Fleet does so much on its own from now on, which the composer says too.
    TellMode {
        mode: FleetMode,
    },
    /// Copies the name of a branch.
    CopyBranch {
        name: String,
    },
}

impl From<SessionOrder> for FleetDeed {
    fn from(order: SessionOrder) -> Self {
        match order {
            SessionOrder::Stop => Self::Stop,
            SessionOrder::Restart => Self::Restart,
            SessionOrder::Fork => Self::Fork,
            SessionOrder::Pin(true) => Self::Pin,
            SessionOrder::Pin(false) => Self::Unpin,
        }
    }
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct FleetControl {
    map: Arc<FleetMap>,
    mcp: McpStore,
    servers: watch::Receiver<KnownServers>,
    agents: AgentsVm,
    chats: ChatsVm,
    remembered: UiStateStore,
    /// Writes one after the other what new sessions start with.
    saves: UnboundedSender<SessionDefault>,
    /// The same for `FLEET.md`.
    rules_saves: UnboundedSender<String>,
    follows: AbortHandle,
    inside: Arc<Inside>,
}

/// What it shares with those who read for it.
struct Inside {
    state: Mutex<State>,
    draft: RulesDraft,
    has_news: Notify,
    is_over: AtomicBool,
    client: Client,
    runtime: Handle,
}

struct State {
    desk: Desk,
    keys: Option<BTreeMap<String, KeyCheck>>,
    default: SessionDefault,
    rules: Known,
    /// What `FLEET.md` is to say, until it was saved.
    saving: Option<String>,
    /// The last change of `FLEET.md` couldn't be saved.
    is_unsaved: bool,
    /// The folder whose pull request is asked for, and that once it is known.
    pull: Option<(String, Option<Pull>)>,
    pulling: Option<AbortHandle>,
    /// What each chat says, and the one that it is from.
    abouts: HashMap<String, (Arc<Transcript>, Arc<About>)>,
    /// What Swift was told.
    given: Option<FleetDesk>,
}

/// `FLEET.md`, as far as it is known.
enum Known {
    Reading,
    Unreadable,
    Read(String),
}

impl Drop for FleetControl {
    fn drop(&mut self) {
        self.end();
    }
}

#[uniffi::export]
impl Core {
    /// Opens the control centre of a map: on what waits for the user, else on
    /// the agents.
    pub fn fleet_control(&self, map: Arc<FleetMap>) -> Arc<FleetControl> {
        Arc::new(FleetControl::open(self, map))
    }
}

#[uniffi::export]
impl FleetControl {
    // ── What it shows ──

    /// Returns once something came that [`look`](Self::look) may show, other
    /// than from the map. False once this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let inside = &self.inside;
        if !inside.is_over.load(Ordering::Acquire) {
            inside.has_news.notified().await;
        }
        !inside.is_over.load(Ordering::Acquire)
    }

    /// Lets go of the map, and ends the wait of whoever waits.
    pub fn close(&self) {
        if self.end() {
            let mut seat = self.map.seat();
            seat.stage.show_found(None);
            seat.top.come_back();
        }
    }

    /// What it shows now, if that is something new.
    pub fn look(&self) -> Option<FleetDesk> {
        let mut state = self.inside.state();
        if self.inside.is_over.load(Ordering::Acquire) {
            return None;
        }
        self.read(&mut state);
        let desk = FleetDesk::of(&state.desk, state.is_unsaved);
        if state.given.as_ref() == Some(&desk) {
            return None;
        }
        state.given = Some(desk.clone());
        Some(desk)
    }

    pub fn foot(&self) -> FleetFoot {
        Foot::of(&self.map.seat().stage, 0).into()
    }

    // ── What the user does in it ──
    //
    // Those that return true list or pick something else. It is shown from its
    // top then.

    pub fn go(&self, section: Section) {
        self.inside.state().desk.go(section);
    }

    /// Goes to the section that is so many further, round and round.
    pub fn go_by(&self, steps: i32) {
        let desk = &mut self.inside.state().desk;
        desk.go(desk.section().step(steps as isize));
    }

    pub fn search(&self, query: String) -> bool {
        self.inside.state().desk.search(&query)
    }

    pub fn pick(&self, row: String) -> bool {
        let desk = &mut self.inside.state().desk;
        let about = desk.rows().map(|row| &row.about);
        let about = about.into_iter().find(|about| key_of(about) == row);
        let about = about.cloned();
        about.is_some_and(|about| desk.pick(about))
    }

    /// Lets go of the actions, which the user turned from.
    pub fn leave_acts(&self) {
        self.inside.state().desk.leave_acts();
    }

    /// Whether it is a row that the user picked, rather than the first.
    pub fn has_pick(&self) -> bool {
        self.inside.state().desk.has_pick()
    }

    /// Picks the row that is this many further, or the action, while they have
    /// the keys.
    pub fn step(&self, by: i32) -> bool {
        self.inside.state().desk.step(by as isize)
    }

    /// The pointer moved to the action at `nth` while they have the keys.
    pub fn go_to_act(&self, nth: u32) {
        self.inside.state().desk.go_to_act(nth as usize);
    }

    /// The right arrow key, where the field `ends`. False when it is for the
    /// field.
    pub fn further(&self, ends: bool) -> bool {
        self.inside.state().desk.further(ends)
    }

    /// The left arrow key. False when it is for the field.
    pub fn nearer(&self) -> bool {
        self.inside.state().desk.nearer()
    }

    pub fn step_back(&self) -> FleetDeskBack {
        match self.inside.state().desk.step_back() {
            Back::Acts => FleetDeskBack::Acts,
            Back::Search => FleetDeskBack::Search,
            Back::Control => FleetDeskBack::Desk,
        }
    }

    /// Enter was pressed, which `dives` with the command key.
    pub fn enter(&self, dives: bool) -> FleetDeskOutcome {
        let mut state = self.inside.state();
        let deed = state.desk.enter(dives);
        self.carry_out(&mut state, deed)
    }

    /// The picked row was clicked twice.
    pub fn dive(&self) -> FleetDeskOutcome {
        let mut state = self.inside.state();
        let deed = state.desk.dive();
        self.carry_out(&mut state, deed)
    }

    /// The action at `nth` was pressed, which may want that twice.
    pub fn press(&self, nth: u32) -> FleetDeskOutcome {
        let mut state = self.inside.state();
        let deed = state.desk.press(nth as usize);
        self.carry_out(&mut state, deed)
    }

    /// An agent in the details of something else was pressed.
    pub fn go_to(&self, session_id: String) -> FleetDeskOutcome {
        self.carry_out(&mut self.inside.state(), Some(Deed::Go(session_id)))
    }

    pub fn press_foot(&self, button: FleetFootButton) {
        let mut seat = self.map.seat();
        let order = match button {
            FleetFootButton::Camera => {
                let turns = Foot::of(&seat.stage, 0).held.turns_to();
                return match turns {
                    Some(mode) => self.turn_camera(&mut seat, mode),
                    None => seat.stage.recenter(),
                };
            }
            FleetFootButton::ZoomOut => Order::ZoomOut,
            FleetFootButton::FullSize => Order::FullSize,
            FleetFootButton::ZoomIn => Order::ZoomIn,
            FleetFootButton::Fit => Order::Fit,
            FleetFootButton::Cards => Order::ToggleCards,
        };
        // The map does each of them on its own.
        seat.stage.run(order);
    }

    // ── `FLEET.md` ──

    /// What its editor starts with: what was written before, but not saved, or
    /// what the file says. `None` until that is read.
    pub fn rules(&self) -> Option<String> {
        let state = self.inside.state();
        let Known::Read(saved) = &state.rules else {
            return None;
        };
        let draft = self.inside.draft().clone();
        Some(draft.unwrap_or_else(|| saved.clone()))
    }

    pub fn write_rules(&self, text: String) {
        let mut state = self.inside.state();
        if let Known::Read(saved) = &state.rules {
            // What was read is about to be something else while it is saved.
            let is_kept = state.saving.is_some() || text != *saved;
            *self.inside.draft() = is_kept.then_some(text);
            state.is_unsaved = false;
        }
    }

    pub fn save_rules(&self) {
        self.save_written(&mut self.inside.state());
    }

    // ── How an agent works ──
    //
    // Each returns why it didn't work. They are the caller's to do one after
    // the other.

    pub async fn set_mode(&self, session_id: String, mode: String) -> Option<String> {
        let change = SessionChange {
            permission_mode: Some(mode),
            ..SessionChange::default()
        };
        let changes = self.map.follower.vm.set_up(&session_id, change);
        self.changed(changes).await
    }

    pub async fn set_effort(&self, session_id: String, level: String) -> Option<String> {
        let change = SessionChange {
            effort: Some(level),
            ..SessionChange::default()
        };
        let changes = self.map.follower.vm.set_up(&session_id, change);
        self.changed(changes).await
    }

    /// Lets it spend up to `limit` dollars, or as much as it takes.
    pub async fn set_limit(&self, session_id: String, limit: Option<f64>) -> Option<String> {
        let changes = self.map.follower.vm.set_budget(&session_id, limit);
        self.changed(changes).await
    }
}

impl FleetControl {
    fn open(core: &Core, map: Arc<FleetMap>) -> Self {
        let runtime = core.link.handle().clone();
        let config = config::load_config_from(&core.data_dir);
        let inside = Arc::new(Inside {
            state: Mutex::new(State {
                desk: Desk::default(),
                keys: None,
                default: config::session_default_from(&config),
                rules: Known::Reading,
                saving: None,
                is_unsaved: false,
                pull: None,
                pulling: None,
                abouts: HashMap::new(),
                given: None,
            }),
            draft: core.rules_draft.clone(),
            has_news: Notify::new(),
            is_over: AtomicBool::new(false),
            client: core.link.client().clone(),
            runtime: runtime.clone(),
        });
        core.mcp.read_quietly();
        let servers = core.mcp.watch();
        let follows = runtime.spawn(follow_servers(servers.clone(), inside.clone()));
        let (saves, to_save) = mpsc::unbounded_channel();
        runtime.spawn(save_defaults(to_save, core.data_dir.clone()));
        let (rules_saves, to_save) = mpsc::unbounded_channel();
        runtime.spawn(save_rules(to_save, inside.clone()));
        let control = Self {
            map,
            mcp: core.mcp.clone(),
            servers,
            agents: core.view_models.agents.clone(),
            chats: core.view_models.chats.clone(),
            remembered: core.remembered.clone(),
            saves,
            rules_saves,
            follows: follows.abort_handle(),
            inside,
        };
        {
            let mut state = control.inside.state();
            control.read(&mut state);
            state.desk.go_to_urgent();
        }
        control.inside.check_keys();
        control.inside.read_rules();
        control
    }

    /// False when it was over already.
    fn end(&self) -> bool {
        let was_over = self.inside.is_over.swap(true, Ordering::AcqRel);
        self.inside.has_news.notify_one();
        self.follows.abort();
        if let Some(pulling) = self.inside.state().pulling.take() {
            pulling.abort();
        }
        !was_over
    }

    /// Takes the fleet as it is now.
    fn read(&self, state: &mut State) {
        let mut seat = self.map.seat();
        let facts = self.map.follower.board.facts();
        let State {
            desk,
            keys,
            default,
            rules,
            pull,
            abouts,
            ..
        } = state;
        abouts.retain(|id, _| facts.talks.contains_key(id));
        for (id, talk) in &facts.talks {
            let known = abouts.get(id);
            if !known.is_some_and(|(of, _)| Arc::ptr_eq(of, &talk.shown)) {
                let about = Arc::new(About::of(&talk.shown));
                abouts.insert(id.clone(), (talk.shown.clone(), about));
            }
        }
        let idle = About::default();
        let stage = &seat.stage;
        let agents = stage.map.sessions().iter().filter_map(|of| {
            let session = stage.session(&of.id)?;
            let about = abouts.get(&of.id).map_or(&idle, |(_, about)| about);
            let talk = facts.talks.get(&of.id);
            let talk = talk.map(|talk| (&*talk.shown, &*talk.trail));
            Some(Agent::new(session, of, about, talk))
        });
        let lineup = self.agents.lineup().snapshot();
        let model = default.model.as_ref();
        let known = self.servers.borrow();
        let fleet = Fleet {
            now: unix_now(),
            clock: &on_the_clock,
            agents: agents.collect(),
            usage: &facts.usage,
            metrics: (facts.metrics_at > 0).then_some((&*facts.metrics, facts.metrics_at)),
            since: facts.since,
            servers: known.servers.all(),
            keys: keys.as_ref(),
            camera: stage.map.camera_mode(),
            mode: self.remembered.get().fleet_mode,
            effort: default.effort.as_deref(),
            model: model.map(|(agent, model)| (agent.as_str(), model.as_str())),
            rules: match rules {
                Known::Reading => Rules::Reading,
                Known::Unreadable => Rules::Unreadable,
                Known::Read(text) => Rules::Read {
                    is_changed: self.inside.draft().as_ref().is_some_and(|new| new != text),
                    text,
                },
            },
            pull: pull.as_ref().and_then(|(_, pull)| pull.as_ref()),
            catalogue: &lineup.agents,
            bypass_allowed: lineup.bypass_allowed,
        };
        let asks_for = |id: &str| abouts.get(id)?.1.tool.clone();
        let is_feed_open = seat.top.is_feed_open();
        let looked = desk.look(&fleet, || stage.standing(asks_for, is_feed_open));
        drop(fleet);
        drop((known, facts));
        seat.stage.show_found(looked.found);
        drop(seat);
        let folder = state.desk.folder().map(str::to_owned);
        self.follow_pull(state, folder);
    }

    /// Has what is written saved, if `FLEET.md` won't say that already.
    fn save_written(&self, state: &mut State) {
        let (Known::Read(saved), Some(draft)) = (&state.rules, self.inside.draft().clone()) else {
            return;
        };
        if draft != *state.saving.as_ref().unwrap_or(saved) {
            state.saving = Some(draft.clone());
            // It only fails once the app ends.
            let _ = self.rules_saves.send(draft);
        }
    }

    /// Asks every so often for the pull request of the branch in `folder`,
    /// while a project is picked.
    fn follow_pull(&self, state: &mut State, folder: Option<String>) {
        if state.pull.as_ref().map(|(of, _)| of) == folder.as_ref() {
            return;
        }
        if let Some(pulling) = state.pulling.take() {
            pulling.abort();
        }
        state.pull = folder.clone().map(|folder| (folder, None));
        state.pulling = folder.map(|folder| {
            let pulls = follow_pull(folder, self.inside.clone());
            self.inside.runtime.spawn(pulls).abort_handle()
        });
    }

    /// How a change went that is waited for, or not any more.
    async fn changed(
        &self,
        changes: impl std::future::Future<Output = Result<(), CommandError>> + Send + 'static,
    ) -> Option<String> {
        match self.inside.runtime.spawn(changes).await {
            Ok(done) => done.err().map(|error| error.to_string()),
            Err(error) => {
                tracing::error!(%error, "a command ended");
                Some("That did not work".to_owned())
            }
        }
    }

    // ── What its buttons do ──

    fn carry_out(&self, state: &mut State, deed: Option<Deed>) -> FleetDeskOutcome {
        let nothing = FleetDeskOutcome {
            closes: false,
            errand: None,
        };
        let Some(deed) = deed else {
            return nothing;
        };
        if let Deed::Allow { id, .. } | Deed::Deny(id) | Deed::Answer { id, .. } = &deed {
            if !self.is_asked(state, id) {
                return nothing;
            }
        }
        FleetDeskOutcome {
            closes: deed.closes(),
            errand: self.does(state, deed),
        }
    }

    fn does(&self, state: &mut State, deed: Deed) -> Option<FleetDeskErrand> {
        match deed {
            Deed::OpenAccounts | Deed::OpenProviders => {
                return Some(FleetDeskErrand::OpenProviders)
            }
            Deed::Dive(id) => self.map.dive(FleetInside::Agent { session_id: id }),
            Deed::Write(id) => return Some(FleetDeskErrand::Write { id }),
            Deed::MessageAll => return Some(FleetDeskErrand::WriteAll),
            Deed::New(folder) => return Some(FleetDeskErrand::New { folder }),
            Deed::Session { id, order } => {
                let deed = order.into();
                return Some(FleetDeskErrand::CarryOut { id, deed });
            }
            Deed::Archive(ids) => {
                let s = if ids.len() == 1 { "" } else { "s" };
                let says = format!("Archived {} agent{s}", ids.len());
                self.map.seat().stage.say(says);
                return Some(FleetDeskErrand::Archive { ids });
            }
            Deed::Run(order) => return self.run(state, order),
            Deed::CheckSignIn => self.chats.read_accounts(),
            Deed::SaveRules => self.save_written(state),
            Deed::Mode(mode) => {
                self.remembered.update(|kept| kept.fleet_mode = mode);
                return Some(FleetDeskErrand::TellMode { mode });
            }
            Deed::Effort(effort) => {
                state.default.effort = Some(effort.to_owned());
                // It only fails once the app ends.
                let _ = self.saves.send(state.default.clone());
            }
            // It goes on without being waited for.
            Deed::CheckServer(name) => drop(self.mcp.probe(&name)),
            Deed::CheckKeys => self.inside.check_keys(),
            Deed::Since(since) => self.map.follower.measure_since(since),
            Deed::Go(id) => self.map.seat().stage.go_to_session(&id),
            Deed::ShowProject(name) => self.map.seat().stage.show_project(&name),
            Deed::Fit => {
                self.map.seat().stage.run(Order::Fit);
            }
            Deed::ShowFeed => self.map.seat().top.toggle_feed(),
            Deed::Stop(ids) => self.map.stop_these(&mut self.map.seat(), &ids),
            Deed::Follow(follows) => {
                let mode = if follows {
                    CameraMode::Follow
                } else {
                    CameraMode::Still
                };
                self.turn_camera(&mut self.map.seat(), mode);
            }
            Deed::Allow { id, always } => self.permit(state, &id, true, always),
            Deed::Deny(id) => self.permit(state, &id, false, false),
            Deed::Answer { id, label } => self.answer(&id, &label),
        }
        None
    }

    /// Carries out a command. One for a session is for the selected one.
    fn run(&self, state: &State, order: Order) -> Option<FleetDeskErrand> {
        let mut seat = self.map.seat();
        let selected = seat.stage.selection.session().map(str::to_owned);
        match (seat.stage.run(order)?, selected) {
            (Order::New, _) => return Some(FleetDeskErrand::New { folder: None }),
            (Order::MessageAll, _) => return Some(FleetDeskErrand::WriteAll),
            (Order::StopAll, _) => self.map.stop_all(&mut seat),
            (Order::ToggleFeed, _) => seat.top.toggle_feed(),
            (Order::Keys, _) => seat.top.toggle_keys(),
            (Order::Camera(mode), _) => {
                self.turn_camera(&mut seat, mode);
                seat.stage.say(camera_says(mode));
            }
            (Order::Dive, Some(_)) => seat.dive_selected(),
            (Order::OpenPage, Some(id)) => return Some(FleetDeskErrand::OpenSession { id }),
            (Order::Talk, Some(id)) => return Some(FleetDeskErrand::Write { id }),
            (Order::Session(SessionOrder::Stop), Some(id)) => {
                self.map.stop_these(&mut seat, &[id]);
            }
            (Order::Session(order), Some(id)) => {
                let deed = order.into();
                return Some(FleetDeskErrand::CarryOut { id, deed });
            }
            (Order::CopyBranch, Some(id)) => {
                let name = seat
                    .stage
                    .session(&id)
                    .and_then(|session| branch(session))?;
                let name = name.to_owned();
                return Some(FleetDeskErrand::CopyBranch { name });
            }
            (Order::Allow { always }, Some(id)) => {
                drop(seat);
                self.permit(state, &id, true, always);
            }
            (Order::Deny, Some(id)) => {
                drop(seat);
                self.permit(state, &id, false, false);
            }
            // There is no session that it is for, or the map did it.
            _ => {}
        }
        None
    }

    /// Has the camera do as much on its own as `mode` says, from now on.
    fn turn_camera(&self, seat: &mut Seat, mode: CameraMode) {
        self.remembered.update(|kept| kept.camera = mode.into());
        seat.stage.set_camera_mode(mode);
    }

    // ── Answers ──

    /// What a session asks for now, if that is what is shown of it. It may ask
    /// for the next thing since a moment ago.
    fn asks(&self, state: &State, id: &str) -> Option<Transcript> {
        let facts = self.map.follower.board.facts();
        let chat = facts.talks.get(id)?.vm.transcript().snapshot();
        let (_, about) = state.abouts.get(id)?;
        about.asks_as(&About::of(&chat)).then_some(chat)
    }

    /// Whether a session still asks for what the picked row says.
    fn is_asked(&self, state: &mut State, id: &str) -> bool {
        if self.asks(state, id).is_none() {
            return false;
        }
        let says = |desk: &Desk| desk.row().map(|row| (row.about.clone(), row.sub.clone()));
        let was = says(&state.desk);
        self.read(state);
        was == says(&state.desk)
    }

    fn permit(&self, state: &State, id: &str, allow: bool, always: bool) {
        let asked = self.asks(state, id).and_then(|chat| chat.permission);
        let Some(request) = asked else {
            return;
        };
        if let Some(tool) = self.map.permitted(id, &request.id, allow, always) {
            let mut seat = self.map.seat();
            seat.stage.say(permitted(&tool, allow, always));
            seat.answered = Some(id.to_owned());
        }
    }

    /// Answers the one question that a session asks with the option `label`.
    fn answer(&self, id: &str, label: &str) {
        let is_sent = {
            let facts = self.map.follower.board.facts();
            facts.talks.get(id).is_some_and(|talk| {
                let chat = talk.vm.transcript().snapshot();
                let request = chat.questions.as_ref();
                let asked = request.and_then(|request| Some((request, one_choice(request)?)));
                if let Some((request, question)) = asked {
                    let answers = vec![choice(question, label)];
                    talk.vm.answer_questions(&request.id, Some(answers));
                }
                asked.is_some()
            })
        };
        if is_sent {
            let mut seat = self.map.seat();
            seat.stage.say(answered(label));
            seat.answered = Some(id.to_owned());
        }
    }
}

impl Inside {
    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn draft(&self) -> MutexGuard<'_, Option<String>> {
        self.draft.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.has_news.notify_one();
    }

    fn check_keys(self: &Arc<Self>) {
        let this = self.clone();
        self.runtime.spawn(async move {
            // Without an answer, what was known before stays.
            if let Ok(keys) = this.client.check_keys().await {
                this.change(|state| state.keys = Some(keys.into_iter().collect()));
            }
        });
    }

    fn read_rules(self: &Arc<Self>) {
        let this = self.clone();
        self.runtime.spawn(async move {
            let read = this.client.fleet_rules().await;
            this.change(|state| {
                state.rules = match read {
                    Ok(Some(rules)) => Known::Read(rules),
                    _ => Known::Unreadable,
                };
            });
        });
    }
}

async fn follow_servers(mut servers: watch::Receiver<KnownServers>, inside: Arc<Inside>) {
    while servers.changed().await.is_ok() {
        inside.has_news.notify_one();
    }
}

async fn follow_pull(folder: String, inside: Arc<Inside>) {
    loop {
        let status = host_get_pr_status(Path::new(&folder), None, None, None).await;
        inside.change(|state| {
            // Another project may be picked by now.
            if let Some((_, known)) = state.pull.as_mut().filter(|(of, _)| *of == folder) {
                *known = Pull::of(&status);
            }
        });
        tokio::time::sleep(PULLS).await;
    }
}

/// Saves `FLEET.md`, one time after the other so that it ends up with what was
/// written last, for as long as the control centre is open and until all of it
/// is.
async fn save_rules(mut to_save: UnboundedReceiver<String>, inside: Arc<Inside>) {
    while let Some(mut text) = to_save.recv().await {
        while let Ok(newer) = to_save.try_recv() {
            text = newer;
        }
        let saved = inside.client.set_fleet_rules(&text).await;
        inside.change(|state| {
            let is_last = state.saving.as_ref() == Some(&text);
            let mut draft = inside.draft();
            match saved {
                Ok(rules) => {
                    // More may have been written since.
                    draft.take_if(|draft| is_last && *draft == text);
                    state.rules = Known::Read(rules);
                    state.is_unsaved = false;
                }
                Err(_) => state.is_unsaved = true,
            }
            if is_last {
                state.saving = None;
                if let Known::Read(saved) = &state.rules {
                    draft.take_if(|draft| draft == saved);
                }
            }
        });
    }
}

/// Saves what new sessions start with, for as long as the control centre is
/// open and until all of it is.
async fn save_defaults(mut to_save: UnboundedReceiver<SessionDefault>, dir: PathBuf) {
    while let Some(default) = to_save.recv().await {
        let dir = dir.clone();
        let saves = move || config::save_session_default(&dir, &default);
        let saved = tokio::task::spawn_blocking(saves).await;
        if let Ok(Err(error)) = saved {
            tracing::warn!(%error, "the session default couldn't be saved");
        }
    }
}
