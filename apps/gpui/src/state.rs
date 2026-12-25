//! What the parts of the window share: the sessions, where the user is, how
//! the window is set up, and who is signed in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_client::protocol::{Attachment, Session};
use fleetify_client::Client;
use fleetify_content::links::{link_target, LinkTarget};
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::routers::list_routers;
use fleetify_host::agent_setup::AgentSetup;
use fleetify_host::backend_ready::BackendStart;
use fleetify_host::github::GitHubSetup;
use fleetify_host::routines::Routines;
use fleetify_host::ui_state::{FleetView, ThemeMode, UiStateStore};
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::navigation::{History, Location, Page};
use fleetify_viewmodel::observe::{Observable, Shown, Snapshot};
use fleetify_viewmodel::sessions::list::{folder_name, is_studio_tool};
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};
use fleetify_viewmodel::settings::routers::Routers;
use fleetify_viewmodel::usage::Usage;
use gpui::{App, AppContext as _, Context, Entity, Task, Window};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};

use crate::draft::Composing;
use crate::fleet::{Access, Own, Planner};
use crate::library::LibraryStore;
use crate::mcp::McpStore;
use crate::overlays::Overlays;
use crate::plugins::PluginStore;
use crate::remote::RemoteServers;
use crate::settings::{Tab, VoiceModels};
use crate::theme::Picked;
use crate::tour::Spots;
use crate::ui::held::Held;

/// The sidebar's width, and how far a drag can take it.
pub const SIDEBAR_WIDTH: f32 = 256.0;
pub const SIDEBAR_WIDTHS: (f32, f32) = (170.0, 360.0);
/// How wide Fleet's panel is at first, how wide at least, and what it leaves
/// the page beside it.
const PANEL_WIDTH: f32 = 580.0;
const PANEL_LEAST: f32 = 280.0;
const PANEL_LEAVES: f32 = 360.0 + 24.0;
/// What stays free between a page and the window's right edge.
pub const PAGE_GAP: f32 = 8.0;
/// How long what the agents say of their accounts holds.
const ACCOUNTS_HOLD: Duration = Duration::from_secs(15 * 60);

/// What the window is made from: the core's side of it.
pub struct Core {
    pub sessions: SessionListVm,
    pub chats: ChatsVm,
    pub agents: AgentsVm,
    pub client: Client,
    /// What the desktop services ask of the app, and where its settings are.
    pub services: Arc<dyn DesktopHost>,
    pub setup: AgentSetup,
    /// The user's GitHub sign-in.
    pub github: GitHubSetup,
    /// The routines, and what runs them.
    pub routines: Routines,
    /// What the pulls of models say.
    pub pulls: broadcast::Sender<Value>,
    pub started: watch::Receiver<BackendStart>,
    /// The core's threads, for what waits on the network, git or a file.
    pub runtime: Handle,
    pub remembered: UiStateStore,
}

/// Who is signed in, as the account row says it.
#[derive(Debug, Clone, Default)]
pub struct Account {
    pub id: Option<String>,
    /// What the account itself has.
    pub own_name: Option<String>,
    pub email: Option<String>,
}

impl Account {
    fn from_user(user: &Value) -> Self {
        let text = |key: &str| user[key].as_str().map(str::to_owned);
        Self {
            id: text("sub").or_else(|| text("id")),
            own_name: text("name"),
            email: text("email"),
        }
    }

    pub fn name(&self) -> &str {
        match (&self.own_name, &self.email) {
            (Some(name), _) => name,
            (None, Some(email)) => email.split('@').next().unwrap_or(email),
            (None, None) => "User",
        }
    }

    /// The first letters of the name's first two words.
    pub fn initials(&self) -> String {
        let words = self.name().split_whitespace();
        let letters: String = words
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        if letters.is_empty() {
            "U".to_owned()
        } else {
            letters
        }
    }
}

/// The state behind the window. The views watch it.
pub struct AppState {
    pub vm: SessionListVm,
    pub client: Client,
    pub services: Arc<dyn DesktopHost>,
    chats: ChatsVm,
    pub agents: AgentsVm,
    pub setup: AgentSetup,
    /// The user's GitHub sign-in.
    pub github: GitHubSetup,
    pub routines: Routines,
    pub pulls: broadcast::Sender<Value>,
    pub runtime: Handle,
    pub remembered: UiStateStore,
    pub overlays: Entity<Overlays>,
    pub start: BackendStart,
    pub history: History,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    /// Whether Fleet's panel is open beside its page, and how wide it is then.
    pub panel_open: bool,
    pub panel_width: f32,
    /// How much of the window it takes in the frame that is being drawn.
    pub panel_takes: f32,
    pub search_open: bool,
    /// The settings are over the window, at this page of theirs.
    pub settings: Option<Tab>,
    /// The library is over the window, and the settings over that while they
    /// are open too.
    pub library_open: bool,
    /// What the user wrote for the agents.
    pub library: Entity<LibraryStore>,
    /// They are to point the user at the switch for the modes that never ask.
    pub points_at_bypass: bool,
    pub account: Account,
    /// The services that route, once they were asked for.
    pub routers: Option<Arc<Routers>>,
    /// How often they were.
    routers_asked: usize,
    /// Those that were connected for the first time and haven't accepted a key
    /// yet: they are still to be put to use.
    pub unproven_routers: HashSet<String>,
    /// The models that write down speech on this computer.
    pub voice: Entity<VoiceModels>,
    /// The user's servers.
    pub remote: Entity<RemoteServers>,
    /// The MCP servers that every agent gets.
    pub mcp: Entity<McpStore>,
    /// The plugins, and where they come from.
    pub plugins: Entity<PluginStore>,
    /// The goal that Fleet plans.
    pub planner: Entity<Planner>,
    /// What is written in the editor of Fleet's rules and isn't saved.
    pub rules_draft: Option<String>,
    /// Whether the last key was held down.
    pub held: Held,
    /// Where the parts are that the first launch's tour shows.
    pub spots: Spots,
    /// The session that isn't started yet, while its chat shows.
    pub(crate) composing: Option<Composing>,
    /// How many there were.
    pub(crate) drafts: usize,
    /// The chat of the session that was started from it, until the session is
    /// in the list and its chat shows.
    pub(crate) handed_over: Option<ChatTranscriptVm>,
    /// Fleet's own session while there is none yet.
    pub(crate) fleet_own: Option<Own>,
    /// The chat of the one that was started, until the map shows it.
    pub(crate) fleet_started: Option<ChatTranscriptVm>,
    pub(crate) fleet_access: Access,
    list: Shown<SessionList>,
    sessions: Shown<Sessions>,
    lineup: Shown<Lineup>,
    usage: Shown<Usage>,
    /// When the agents were last asked how their accounts are paid for.
    accounts_read: Option<Instant>,
    /// The servers attached to each session whose chat was opened.
    servers: HashMap<String, Arc<[Attachment]>>,
    _tasks: [Task<()>; 6],
    /// Asks who is signed in.
    signing: Task<()>,
    /// The sessions that are being deleted, which can take git a while.
    pub deleting: HashSet<String>,
}

impl AppState {
    pub fn new(core: Core, overlays: Entity<Overlays>, cx: &mut Context<Self>) -> Self {
        let Core {
            sessions: vm,
            chats,
            agents,
            client,
            services,
            setup,
            github,
            routines,
            pulls,
            mut started,
            runtime,
            remembered,
        } = core;
        let start = started.borrow_and_update().clone();
        let kept = remembered.get();
        chats.restore_usage(kept.plans, kept.runs);
        // These run on the window's thread and only wait there: what they wait
        // for is made on the core's.
        let tasks = [
            // Fleetify brings the plugin for GitHub as soon as the user signs in.
            // Its server may be there already, and shows how it stood before.
            crate::github::when_changed(&github, cx, |this, cx| {
                this.plugins.update(cx, PluginStore::set_up_github);
                this.mcp.update(cx, McpStore::probe_github);
            }),
            follow(vm.list().clone(), |this| &mut this.list, cx),
            follow(vm.sessions().clone(), |this| &mut this.sessions, cx),
            follow(agents.lineup().clone(), |this| &mut this.lineup, cx),
            follow(chats.usage().clone(), |this| &mut this.usage, cx),
            cx.spawn(async move |this, cx| {
                while started.changed().await.is_ok() {
                    let start = started.borrow_and_update().clone();
                    let told = this.update(cx, |this, cx| {
                        this.start = start;
                        this.has_started(cx);
                        cx.notify();
                    });
                    if told.is_err() {
                        return;
                    }
                }
            }),
        ];
        let signing = who_is_signed_in(&runtime, cx);
        let voice = cx.new(|_| VoiceModels::new(runtime.clone()));
        let remote = cx.new(|_| RemoteServers::new(runtime.clone(), client.clone()));
        let mcp = cx.new(|_| McpStore::new(runtime.clone(), client.clone()));
        let library = cx.new(|_| LibraryStore::new(runtime.clone(), client.clone()));
        let plugins = {
            let (runtime, client, mcp) = (runtime.clone(), client.clone(), mcp.clone());
            cx.new(|_| PluginStore::new(runtime, client, mcp))
        };
        let planner = cx.new(|_| {
            let (runtime, client) = (runtime.clone(), client.clone());
            Planner::new(runtime, client, vm.clone(), overlays.clone())
        });
        let mut state = Self {
            vm,
            client,
            services,
            chats,
            agents,
            setup,
            github,
            routines,
            pulls,
            runtime,
            remembered,
            overlays,
            start,
            history: History::new(Location::default()),
            sidebar_open: true,
            sidebar_width: SIDEBAR_WIDTH,
            panel_open: false,
            panel_width: PANEL_WIDTH,
            panel_takes: 0.0,
            search_open: false,
            settings: None,
            library_open: false,
            library,
            points_at_bypass: false,
            account: Account::default(),
            routers: None,
            routers_asked: 0,
            unproven_routers: HashSet::new(),
            voice,
            remote,
            mcp,
            plugins,
            planner,
            rules_draft: None,
            held: Held::default(),
            spots: Spots::default(),
            composing: None,
            drafts: 0,
            handed_over: None,
            fleet_own: None,
            fleet_started: None,
            fleet_access: Access::default(),
            list: Shown::default(),
            sessions: Shown::default(),
            lineup: Shown::default(),
            usage: Shown::default(),
            accounts_read: None,
            servers: HashMap::new(),
            _tasks: tasks,
            signing,
            deleting: HashSet::new(),
        };
        state.has_started(cx);
        state
    }

    /// Once the backend answers, looks what the plugins' sources have now, and
    /// puts in the updates that need no asking. The backend also has to know
    /// which GitHub sign-in the user chose.
    fn has_started(&mut self, cx: &mut Context<Self>) {
        if matches!(self.start, BackendStart::Bound) {
            self.plugins.update(cx, PluginStore::start);
            let github = self.github.clone();
            self.runtime.spawn(async move { github.tell().await });
        }
    }

    pub fn list(&self) -> &SessionList {
        &self.list.snapshot
    }

    /// Every session there is.
    pub fn sessions(&self) -> impl Iterator<Item = &Arc<Session>> {
        self.sessions.snapshot.0.iter()
    }

    /// The session `id`, which may be the one that isn't started yet.
    pub fn session(&self, id: &str) -> Option<&Session> {
        self.find(id).map(|session| &**session)
    }

    fn find(&self, id: &str) -> Option<&Arc<Session>> {
        if id == draft::ID {
            return self.draft().map(|draft| draft.session());
        }
        if id == draft::FLEET_ID {
            return self.fleet_draft().map(|draft| draft.session());
        }
        self.sessions().find(|session| session.id == id)
    }

    /// As [`session`](Self::session), to keep.
    pub fn session_row(&self, id: &str) -> Option<Arc<Session>> {
        self.find(id).cloned()
    }

    /// The agents and models to pick from.
    pub fn lineup(&self) -> &Lineup {
        &self.lineup.snapshot
    }

    /// How the agents are paid for, and what is used of their plans.
    pub fn usage(&self) -> &Usage {
        &self.usage.snapshot
    }

    /// Asks the agents how their accounts are paid for. It starts the agents'
    /// own programs.
    pub fn read_accounts(&mut self) {
        self.accounts_read = Some(Instant::now());
        self.chats.read_accounts();
    }

    /// Asks them again once what they said is old.
    pub fn need_accounts(&mut self) {
        let is_fresh = |read: Instant| read.elapsed() < ACCOUNTS_HOLD;
        if !self.accounts_read.is_some_and(is_fresh) {
            self.read_accounts();
        }
    }

    /// Every session's title and its folder's name.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let all = self.sessions.snapshot.0.iter();
        all.flat_map(|session| [&*session.title, folder_name(&session.project_path)])
    }

    /// The chat of a session, to show it.
    pub fn chat(&mut self, id: &str, cx: &mut Context<Self>) -> ChatTranscriptVm {
        if id == draft::ID {
            return self.draft_chat();
        }
        self.ask_for_servers(id, cx);
        let handed_over = self.handed_over.take();
        let handed_over = handed_over.filter(|chat| chat.session_id() == id);
        handed_over.unwrap_or_else(|| self.chats.open(id))
    }

    pub(crate) fn chats(&self) -> &ChatsVm {
        &self.chats
    }

    fn ask_for_servers(&self, id: &str, cx: &mut Context<Self>) {
        let (client, id) = (self.client.clone(), id.to_owned());
        let asked = self.runtime.spawn(async move {
            let servers = client.attached_servers(&id).await;
            (id, servers)
        });
        cx.spawn(async move |this, cx| {
            let Ok((id, Ok(servers))) = asked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.chats.set_servers(&id, servers.clone());
                this.servers.insert(id, servers.into());
                cx.notify();
            });
        })
        .detach();
    }

    /// As [`ask_for_servers`](Self::ask_for_servers), once for each session.
    pub fn need_servers(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.servers.contains_key(id) {
            self.servers.insert(id.to_owned(), Arc::default());
            self.ask_for_servers(id, cx);
        }
    }

    /// The servers attached to a session, as far as they were asked for.
    pub fn attached(&self, id: &str) -> &[Attachment] {
        self.servers.get(id).map_or(&[], |servers| &**servers)
    }

    /// The name of the server that the session's tools call `slug`.
    pub fn server_name(&self, session_id: &str, slug: &str) -> String {
        let servers = self.servers.get(session_id);
        let mut servers = servers.into_iter().flat_map(|servers| servers.iter());
        let server = servers.find(|server| server.slug == slug);
        server.map_or_else(|| slug.to_owned(), |server| server.server.name.clone())
    }

    /// How many agents there are, whatever the list is searched for.
    pub fn agent_count(&self) -> usize {
        self.sessions
            .snapshot
            .0
            .iter()
            .filter(|session| {
                !is_studio_tool(&session.tool)
                    && !self.list().options.hidden.contains(&session.id)
                    && !self.is_fleets(&session.id)
            })
            .count()
    }

    /// The sessions on Fleet's map: not Fleet's own, and none that is archived
    /// or wasn't given a task yet.
    pub fn agents(&self) -> impl Iterator<Item = &Arc<Session>> {
        let hidden = &self.list().options.hidden;
        self.sessions().filter(move |session| {
            session.archived_at.is_none()
                && session.title.trim() != "New chat"
                && !hidden.contains(&session.id)
                && !self.is_fleets(&session.id)
        })
    }

    /// Whether one of the sessions works.
    pub fn is_fleet_working(&self) -> bool {
        let all = &self.sessions.snapshot.0;
        all.iter()
            .any(|session| matches!(&*session.status, "running" | "starting"))
    }

    pub fn fleet_view(&self) -> FleetView {
        self.remembered.get().fleet_view
    }

    /// Goes to a page.
    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page,
            session: None,
        });
        self.moved(cx);
    }

    /// Shows Fleet, the one way or the other.
    pub fn show_fleet(&mut self, view: FleetView, cx: &mut Context<Self>) {
        self.remembered.update(|state| state.fleet_view = view);
        self.show(Page::Fleet, cx);
        cx.notify();
    }

    /// Opens a session's chat.
    pub fn open_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page: Page::Fleet,
            session: Some(id.to_owned()),
        });
        self.moved(cx);
    }

    /// Opens the chat of a session, which Fleet has on its own page.
    pub fn open_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_fleets(id) {
            self.show_fleet(FleetView::Chat, cx);
        } else {
            self.open_session(id, cx);
        }
    }

    /// Leaves a session that is gone.
    pub fn leave_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.history.here().session.as_deref() == Some(id) {
            self.show(Page::Fleet, cx);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let known = &self.sessions.snapshot.0;
        self.history
            .back(|id| known.iter().any(|session| session.id == id));
        self.moved(cx);
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        let known = &self.sessions.snapshot.0;
        self.history
            .forward(|id| known.iter().any(|session| session.id == id));
        self.moved(cx);
    }

    /// The session whose chat shows, the one that isn't started yet too. One
    /// that is gone doesn't.
    pub fn open(&self) -> Option<&Session> {
        match self.draft() {
            Some(draft) => Some(draft.session()),
            None => self.session(self.history.here().session.as_deref()?),
        }
    }

    /// The page that shows, when no session does. A session that isn't started
    /// yet is Fleet's.
    pub fn page(&self) -> Option<Page> {
        let has_page = self.draft().is_some() || self.open().is_none();
        has_page.then(|| self.history.here().page)
    }

    pub(crate) fn moved(&mut self, cx: &mut Context<Self>) {
        self.drop_draft();
        let here = self.history.here();
        // The other pages have no panel.
        self.panel_open &= here.page == Page::Fleet;
        let open = here.session.clone();
        self.vm.set_open(open.into_iter().collect());
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.panel_open = !self.panel_open;
        cx.notify();
    }

    /// How wide Fleet's panel is in a window `whole` px wide, whose page keeps
    /// some room too.
    pub fn panel_in(&self, whole: f32) -> f32 {
        self.panel_width.min(self.widest_panel(whole))
    }

    fn widest_panel(&self, whole: f32) -> f32 {
        let sidebar = if self.sidebar_open {
            self.sidebar_width
        } else {
            0.0
        };
        (whole - sidebar - PANEL_LEAVES).max(PANEL_LEAST)
    }

    /// Makes Fleet's panel `by` px wider, in a window `whole` px wide.
    pub fn widen_panel(&mut self, by: f32, whole: f32, cx: &mut Context<Self>) {
        let most = self.widest_panel(whole);
        self.panel_width = (self.panel_in(whole) + by).clamp(PANEL_LEAST, most);
        cx.notify();
    }

    /// Opens the search field, in a sidebar that shows, or closes it.
    pub fn toggle_search(&mut self, cx: &mut Context<Self>) {
        let open = !self.search_open;
        self.sidebar_open |= open;
        self.set_search(open, cx);
    }

    pub fn set_search(&mut self, open: bool, cx: &mut Context<Self>) {
        self.search_open = open;
        if !open {
            self.vm.search("");
        }
        cx.notify();
    }

    /// Opens the settings, or another page of theirs.
    pub fn open_settings(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.settings = Some(tab);
        cx.notify();
    }

    /// Shows the switch that allows the modes that never ask.
    pub fn point_at_bypass(&mut self, cx: &mut Context<Self>) {
        self.points_at_bypass = true;
        self.open_settings(Tab::General, cx);
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.points_at_bypass = false;
        cx.notify();
    }

    pub fn open_library(&mut self, cx: &mut Context<Self>) {
        self.library_open = true;
        cx.notify();
    }

    /// Whether something takes the whole window: the settings or the library.
    pub fn is_covered(&self) -> bool {
        self.settings.is_some() || self.library_open
    }

    /// Leaves it for a page of the window.
    pub fn lead_to(&mut self, page: Page, cx: &mut Context<Self>) {
        self.uncover_all(cx);
        self.show(page, cx);
    }

    /// Leaves the settings and the library.
    pub fn uncover_all(&mut self, cx: &mut Context<Self>) {
        self.close_settings(cx);
        self.library_open = false;
    }

    /// Leaves it. The settings lead back to the library where they were opened
    /// from it.
    pub fn uncover(&mut self, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_settings(cx);
        } else {
            self.library_open = false;
            cx.notify();
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        self.remembered.update(|state| state.theme = mode);
        cx.set_global(Picked(mode));
        window.refresh();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let done = self
            .runtime
            .spawn(fleetify_desktop::auth::sign_out_and_forget());
        cx.spawn(async move |this, cx| {
            let _ = done.await;
            let _ = this.update(cx, Self::ask_who_is_signed_in);
        })
        .detach();
    }

    /// Reads the services that route again. Done once they are here.
    pub fn read_routers(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.routers_asked += 1;
        let asked = self.routers_asked;
        let services = self.services.clone();
        let listed = self
            .runtime
            .spawn(async move { list_routers(&*services).await });
        cx.spawn(async move |this, cx| {
            let answer = listed.await.unwrap_or_default();
            let routers = serde_json::from_value(answer).unwrap_or_else(|error| {
                tracing::warn!(%error, "the routers can't be read");
                Routers::default()
            });
            let _ = this.update(cx, |this, cx| {
                // One that was asked for later knows more.
                if this.routers_asked == asked {
                    this.routers = Some(Arc::new(routers));
                    cx.notify();
                }
            });
        })
    }

    /// Asks again who is signed in, after something may have changed it.
    pub fn ask_who_is_signed_in(&mut self, cx: &mut Context<Self>) {
        self.signing = who_is_signed_in(&self.runtime.clone(), cx);
    }

    fn remember_list(&self) {
        let options = &self.list().options;
        if self.list().loaded {
            self.remembered
                .update(|state| state.set_list_options(options));
        }
    }

    /// Keeps what is used of the plans, and how the agents ran, for the next
    /// launch.
    fn remember_usage(&self) {
        let plans = self.usage().accounts();
        // Before the first answer, what was kept isn't in it yet.
        if !plans.is_empty() {
            self.remembered.update(|state| {
                if state.plans != plans {
                    state.plans = plans.to_vec();
                }
            });
        }
        let runs = self.usage().runs();
        if !runs.is_empty() {
            self.remembered.update(|state| {
                if !Arc::ptr_eq(&state.runs, runs) {
                    state.runs = runs.clone();
                }
            });
        }
    }
}

/// Says that a screen isn't in this app yet.
pub fn not_here_yet(state: &Entity<AppState>, what: &str, window: &mut Window, cx: &mut App) {
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| {
        overlays.tell(
            format!("{what} isn't here yet"),
            "This part of Fleetify hasn't moved to the native app so far.",
            window,
            cx,
        );
    });
}

/// Goes where a link in a text leads.
pub fn follow_link(state: &Entity<AppState>, link: &LinkTarget, window: &mut Window, cx: &mut App) {
    match link {
        LinkTarget::External(url) => cx.open_url(url),
        LinkTarget::File(_) => not_here_yet(state, "The editor", window, cx),
        LinkTarget::Anchor(_) | LinkTarget::Blocked => {}
    }
}

/// Opens a page on the web, if `url` leads to one. The address is not the
/// user's own: another scheme could start a program.
pub fn open_page(url: &str, cx: &App) -> bool {
    let target = link_target(url);
    if let LinkTarget::External(url) = &target {
        cx.open_url(url);
    }
    matches!(target, LinkTarget::External(_))
}

fn who_is_signed_in(runtime: &Handle, cx: &mut Context<AppState>) -> Task<()> {
    let asked = runtime.spawn(fleetify_desktop::auth::get_state());
    cx.spawn(async move |this, cx| {
        let Ok(check) = asked.await else { return };
        let _ = this.update(cx, |this, cx| {
            this.account = Account::from_user(&check.state["user"]);
            let id = this.account.id.clone();
            this.remote.update(cx, |remote, cx| remote.follow(id, cx));
            cx.notify();
        });
    })
}

/// Keeps `shown` as `observed` is, until the state is gone.
fn follow<S: Snapshot + Default>(
    observed: Observable<S>,
    shown: fn(&mut AppState) -> &mut Shown<S>,
    cx: &mut Context<AppState>,
) -> Task<()> {
    cx.spawn(async move |this, cx| loop {
        let mut changes = observed.subscribe();
        loop {
            let Some(update) = changes.next().await else {
                return;
            };
            let kept = this.update(cx, |this, cx| {
                cx.notify();
                let kept = shown(this).update(update);
                this.look_at_draft(cx);
                this.look_at_fleet();
                this.remember_list();
                this.remember_usage();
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
    })
}
