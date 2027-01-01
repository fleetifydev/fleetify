//! What the parts of the window share: the sessions, where the user is, how
//! the window is set up, and who is signed in.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use fleetify_client::protocol::{Attachment, Session};
use fleetify_client::Client;
use fleetify_content::links::LinkTarget;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::system::link_to_open;
use fleetify_host::agent_setup::{resume_chats, AgentSetup};
use fleetify_host::backend_ready::BackendStart;
use fleetify_host::browser::Browser;
use fleetify_host::github::GitHubSetup;
use fleetify_host::other_devices::OtherDevices;
use fleetify_host::router_services::RouterServices;
use fleetify_host::routines::Routines;
use fleetify_host::session_changes::Viewed;
use fleetify_host::session_files::AllFiles;
use fleetify_host::session_tasks::SessionTasks;
use fleetify_host::side_chat::SideChats;
use fleetify_host::spawn_cards::SpawnCards;
use fleetify_host::ui_state::{FleetView, ThemeMode, UiStateStore};
use fleetify_viewmodel::account::Account;
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::chat::turns::Reads;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::fleet::access::Access;
use fleetify_viewmodel::fleet::pace::ACCOUNTS_HOLD;
use fleetify_viewmodel::fleet::{in_fleet, on_map, panel};
use fleetify_viewmodel::navigation::{History, Location, Page};
use fleetify_viewmodel::observe::{Observable, Shown, Snapshot};
use fleetify_viewmodel::panes::{Panes, Zone};
use fleetify_viewmodel::sessions::list::{folder_name, is_studio_tool};
use fleetify_viewmodel::sessions::used::Used;
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};
use fleetify_viewmodel::settings::routers::Routers;
use fleetify_viewmodel::usage::Usage;
use fleetify_viewmodel::workspace::{View, Workspace, Workspaces};
use gpui::{App, AppContext as _, Context, Entity, Task, Window};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};

use crate::draft::Composing;
use crate::fleet::{Own, Planner};
use crate::launch::way_in::WayIn;
use crate::launch::Launch;
use crate::library::LibraryStore;
use crate::mcp::McpStore;
use crate::overlays::{self, Overlays};
use crate::plugins::PluginStore;
use crate::remote::RemoteServers;
use crate::settings::{Tab, VoiceModels};
use crate::theme::Picked;
use crate::tour::Spots;
use crate::ui::held::Held;

/// The sidebar's width, and how far a drag can take it.
pub const SIDEBAR_WIDTH: f32 = 256.0;
pub const SIDEBAR_WIDTHS: (f32, f32) = (170.0, 360.0);
/// What stays free between a page and the window's right edge.
pub const PAGE_GAP: f32 = 8.0;

/// What the window is made from: the core's side of it.
#[derive(Clone)]
pub struct Core {
    pub account: Account,
    pub sessions: SessionListVm,
    pub chats: ChatsVm,
    pub agents: AgentsVm,
    pub side_chats: SideChats,
    pub tasks: SessionTasks,
    pub viewed: Viewed,
    pub files: AllFiles,
    pub browser: Browser,
    /// The agents' models are asked for while somebody has this.
    pub prepared: watch::Receiver<bool>,
    pub client: Client,
    /// What the desktop services ask of the app, and where its settings are.
    pub services: Arc<dyn DesktopHost>,
    pub setup: AgentSetup,
    pub routing: RouterServices,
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

/// The state behind the window. The views watch it. It is one user's: another
/// sign-in makes another.
pub struct AppState {
    /// The screens around the app.
    pub launch: Entity<Launch>,
    pub vm: SessionListVm,
    pub client: Client,
    pub services: Arc<dyn DesktopHost>,
    chats: ChatsVm,
    pub agents: AgentsVm,
    /// What is asked about the sessions beside their chats.
    pub side_chats: SideChats,
    /// What goes on beside the chats.
    pub tasks: SessionTasks,
    /// The changed files that the user has looked at.
    pub viewed: Viewed,
    pub files: AllFiles,
    pub browser: Browser,
    pub setup: AgentSetup,
    /// Reads the services that route, and changes them.
    pub routing: RouterServices,
    /// The user's GitHub sign-in.
    pub github: GitHubSetup,
    pub routines: Routines,
    pub pulls: broadcast::Sender<Value>,
    pub runtime: Handle,
    pub remembered: UiStateStore,
    reads: Reads,
    pub overlays: Entity<Overlays>,
    /// The way in from the first set-up, if the user came by that.
    pub way_in: Option<WayIn>,
    pub start: BackendStart,
    pub history: History,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    /// Whether Fleet's panel is open beside its page, and how wide the user
    /// made it.
    pub panel_open: bool,
    /// What is open beside a chat, and how much of the window it takes in this
    /// frame. It is as wide as Fleet's panel.
    pub workspaces: Workspaces,
    /// What goes into the message that is being written to this session.
    pub for_composer: Option<(String, String)>,
    /// The session whose composer is to offer other places to work.
    pub to_move: Option<String>,
    /// How often a file was opened beside a chat, for what lies over it to go.
    pub files_opened: usize,
    /// The session whose branch's changes are to show.
    pub for_changes: Option<String>,
    pub workspace_takes: f32,
    /// The chats that are side by side.
    pub panes: Panes,
    pub panel_width: Option<f32>,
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
    /// The models that write down speech on this computer.
    pub voice: Entity<VoiceModels>,
    /// The user's servers.
    pub remote: Entity<RemoteServers>,
    /// The cards on which Fleet asks where a new agent is to work.
    pub spawns: SpawnCards,
    /// The sessions on the account's other devices.
    pub other_devices: OtherDevices,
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
    _tasks: [Task<()>; 8],
    _prepared: watch::Receiver<bool>,
    /// The sessions that are being deleted, which can take git a while.
    pub deleting: HashSet<String>,
}

impl AppState {
    pub fn new(
        core: Core,
        launch: Entity<Launch>,
        overlays: Entity<Overlays>,
        cx: &mut Context<Self>,
    ) -> Self {
        let Core {
            account,
            sessions: vm,
            chats,
            agents,
            side_chats,
            tasks,
            viewed,
            files,
            browser,
            prepared,
            client,
            services,
            setup,
            routing,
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
        let mut routers = routing.routers();
        // These run on the window's thread and only wait there: what they wait
        // for is made on the core's.
        let own_tasks = [
            // Fleetify brings the plugin for GitHub as soon as the user signs in.
            // Its server may be there already, and shows how it stood before.
            crate::github::when_changed(&github, cx, |this, cx| {
                this.plugins.update(cx, PluginStore::set_up_github);
                this.mcp.update(cx, McpStore::probe_github);
            }),
            // A message that waited for a sign-in goes out again.
            cx.background_spawn(resume_chats(setup.sign_ins(), chats.clone())),
            follow(vm.list().clone(), |this| &mut this.list, cx),
            follow(vm.sessions().clone(), |this| &mut this.sessions, cx),
            follow(agents.lineup().clone(), |this| &mut this.lineup, cx),
            follow(chats.usage().clone(), |this| &mut this.usage, cx),
            cx.spawn(async move |this, cx| {
                while routers.changed().await.is_ok() {
                    let now = routers.borrow_and_update().clone();
                    let told = this.update(cx, |this, cx| {
                        this.routers = now;
                        cx.notify();
                    });
                    if told.is_err() {
                        return;
                    }
                }
            }),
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
        let voice = cx.new(|cx| VoiceModels::new(runtime.clone(), cx));
        let remote = cx
            .new(|cx| RemoteServers::new(runtime.clone(), client.clone(), account.id.clone(), cx));
        remote.read(cx).kept().take_old(&remembered);
        let spawns = SpawnCards::new(
            client.clone(),
            remote.read(cx).kept(),
            vm.clone(),
            runtime.clone(),
        );
        let other_devices = OtherDevices::new(&runtime);
        let mcp = cx.new(|cx| McpStore::new(runtime.clone(), client.clone(), cx));
        let library = cx.new(|cx| LibraryStore::new(runtime.clone(), client.clone(), cx));
        let plugins = {
            let (runtime, client) = (runtime.clone(), client.clone());
            let mcp = mcp.read(cx).shared();
            cx.new(|cx| PluginStore::new(runtime, client, mcp, cx))
        };
        let planner = cx.new(|_| {
            let (runtime, client) = (runtime.clone(), client.clone());
            Planner::new(runtime, client, vm.clone(), overlays.clone())
        });
        let mut state = Self {
            launch,
            vm,
            client,
            services,
            chats,
            agents,
            side_chats,
            tasks,
            viewed,
            files,
            browser,
            setup,
            routing,
            github,
            routines,
            pulls,
            runtime,
            reads: remembered.get().reads(),
            remembered,
            overlays,
            way_in: None,
            start,
            history: History::new(Location::default()),
            sidebar_open: true,
            sidebar_width: SIDEBAR_WIDTH,
            panel_open: false,
            workspaces: Workspaces::new(kept.is_shut_inside),
            for_composer: None,
            to_move: None,
            files_opened: 0,
            for_changes: None,
            workspace_takes: 0.0,
            panes: Panes::default(),
            panel_width: None,
            panel_takes: 0.0,
            search_open: false,
            settings: None,
            library_open: false,
            library,
            points_at_bypass: false,
            account,
            routers: None,
            voice,
            spawns,
            remote,
            other_devices,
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
            _tasks: own_tasks,
            _prepared: prepared,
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
                this.put_attached(&id, servers, cx);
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

    /// Takes the servers that a session has from now on.
    pub fn put_attached(&mut self, id: &str, servers: Vec<Attachment>, cx: &mut Context<Self>) {
        self.chats.set_servers(id, servers.clone());
        self.servers.insert(id.to_owned(), servers.into());
        cx.notify();
    }

    /// What a session has used. `is_whole`: with its replies.
    pub fn used(&self, id: &str, is_whole: bool) -> Option<Used> {
        let session = self.session(id)?;
        let chat = is_whole.then(|| self.chats().known(id)).flatten();
        let now = chrono::Utc::now().timestamp_millis();
        Some(Used::of(session, chat.as_ref(), self.usage(), now))
    }

    /// Stops all agents that work on this computer, but for Fleet's own.
    pub fn stop_everything(&self) {
        let works = |session: &&Arc<Session>| {
            let is_live = matches!(&*session.status, "running" | "waiting" | "starting");
            is_live && !self.is_fleets(&session.id)
        };
        for session in self.sessions().filter(works) {
            self.stop(&session.id);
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
        on_map(&self.sessions.snapshot.0, self.list())
    }

    /// The same with Fleet's own session.
    pub fn in_fleet(&self) -> impl Iterator<Item = &Arc<Session>> {
        in_fleet(&self.sessions.snapshot.0, self.list())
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

    /// How the user wants to read the chats.
    pub fn reads(&self) -> Reads {
        self.reads
    }

    pub fn set_reads(&mut self, reads: Reads, cx: &mut Context<Self>) {
        self.reads = reads;
        self.remembered.update(|state| state.set_reads(reads));
        cx.notify();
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

    /// A session was dropped onto the chat of the session `over`.
    pub fn drop_in(&mut self, over: &str, zone: Zone, session: &str, cx: &mut Context<Self>) {
        // Fleet's own has its place on Fleet's page.
        if self.is_fleets(session) {
            return;
        }
        self.panes.drop_on(over, zone, session);
        self.after_panes(cx);
    }

    /// Closes one of the chats that are side by side.
    pub fn close_pane(&mut self, session: &str, cx: &mut Context<Self>) {
        self.panes.close(session);
        self.after_panes(cx);
    }

    /// Closes the chats beside others whose sessions are gone.
    pub(crate) fn close_gone_panes(&mut self, cx: &mut Context<Self>) {
        let known = &self.sessions.snapshot.0;
        let is_there = |id: &str| known.iter().any(|session| session.id == id);
        if self.panes.keep(is_there) {
            if self.history.here().session.is_some() {
                self.after_panes(cx);
            } else {
                self.keep_panes();
            }
        }
    }

    /// The user turns to one of the chats that are side by side.
    pub fn focus_pane(&mut self, session: &str, cx: &mut Context<Self>) {
        if self.panes.is_split() && self.panes.focused() != Some(session) {
            self.panes.focus(session);
            self.after_panes(cx);
        }
    }

    /// Goes to the chat that is focused now.
    fn after_panes(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.panes.focused().map(str::to_owned) {
            if self.panes.is_split() && self.history.here().session.is_some() {
                self.history.turn_to(&session);
                self.moved(cx);
            } else {
                self.open_session(&session, cx);
            }
        }
    }

    /// Leaves a session that is gone.
    pub fn leave_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.panes.sessions.iter().any(|session| session == id) {
            self.panes.close(id);
            if self.history.here().session.is_some() {
                return self.after_panes(cx);
            }
            self.keep_panes();
        }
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

    /// The sessions whose chats show.
    pub fn shown_sessions(&self) -> Vec<String> {
        let Some(open) = self.open().filter(|_| self.draft().is_none()) else {
            return Vec::new();
        };
        if self.panes.is_split() {
            self.panes.sessions.clone()
        } else {
            vec![open.id.clone()]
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
        // Whoever goes elsewhere is inside of no agent on Fleet's map any more.
        if here.session.is_some() || here.page != Page::Fleet {
            self.workspaces.follow(None, false);
        }
        // The other pages have no panel.
        self.panel_open &= here.page == Page::Fleet;
        if here.session.is_none() && here.page != Page::Fleet && !self.panes.is_split() {
            self.workspaces.change(Workspace::close);
        }
        let open = here.session.clone();
        if let Some(open) = &open {
            self.panes.open(open);
        }
        self.keep_panes();
        let open = open.into_iter().collect::<Vec<_>>();
        let is_split = self.panes.is_split() && !open.is_empty();
        self.vm.set_open(if is_split {
            self.panes.sessions.clone()
        } else {
            open
        });
        cx.notify();
    }

    /// One chat alone isn't beside others, and each of several has what is open
    /// beside it.
    fn keep_panes(&mut self) {
        if !self.panes.is_split() {
            self.panes.leave();
        }
        self.workspaces
            .split(&self.panes.sessions, self.panes.focused());
    }

    /// One chat has all of the page again.
    pub(crate) fn leave_panes(&mut self) {
        self.panes.leave();
        self.keep_panes();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    /// Changes what is open beside the chat.
    pub fn change_workspace(
        &mut self,
        change: impl FnOnce(&mut Workspace),
        cx: &mut Context<Self>,
    ) {
        let was_shut = self.workspaces.is_shut_inside();
        if self.workspaces.change(change) {
            cx.notify();
        }
        let is_shut = self.workspaces.is_shut_inside();
        if is_shut != was_shut {
            self.remembered.update(|kept| kept.is_shut_inside = is_shut);
        }
    }

    /// Changes what is open beside the chat of a session, which the user may not
    /// be in.
    pub fn change_beside(
        &mut self,
        session: &str,
        change: impl FnOnce(&mut Workspace),
        cx: &mut Context<Self>,
    ) {
        if self.panes.is_split() {
            if self.workspaces.change_beside(session, change) {
                cx.notify();
            }
        } else {
            self.change_workspace(change, cx);
        }
    }

    /// Shows what the branch of a session changed beside its chat.
    pub fn show_branch_changes(&mut self, session: String, cx: &mut Context<Self>) {
        self.for_changes = Some(session);
        self.change_workspace(|open| open.open(View::Changes), cx);
        cx.notify();
    }

    /// The user is inside of the agent that works in this session, or of none.
    pub fn follow_inside(&mut self, session: Option<&str>, is_there: bool, cx: &mut Context<Self>) {
        // Fleet's page tells it once more as it goes.
        let is_on_map = self.open().is_none() && self.history.here().page == Page::Fleet;
        if self
            .workspaces
            .follow(session.filter(|_| is_on_map), is_there)
        {
            cx.notify();
        }
    }

    /// The session that something can be open beside: the one whose chat shows,
    /// or that of the agent that the user is inside of on Fleet's map.
    pub fn beside(&self) -> Option<&Session> {
        let inside = self.workspaces.inside();
        inside.map_or_else(|| self.open(), |id| self.session(id))
    }

    /// Whether what is open beside the chat has the sidebar's room too.
    pub fn has_wide_workspace(&self) -> bool {
        self.workspaces.now().is_wide() && self.open().is_some()
    }

    /// Shows the run of the agent `agent` that the one of `session` started.
    /// Only a chat's own page has a place for it: whether this one has.
    pub fn open_run(&mut self, session: &str, agent: &str, cx: &mut Context<Self>) -> bool {
        if self.beside().is_none() {
            return false;
        }
        self.chats.look_at(session, agent);
        self.change_workspace(|workspace| workspace.open(View::Agent), cx);
        true
    }

    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.panel_open = !self.panel_open;
        cx.notify();
    }

    /// How wide Fleet's panel is in a window `whole` px wide, whose page keeps
    /// some room too.
    pub fn panel_in(&self, whole: f32) -> f32 {
        self.panel_as(self.panel_width, whole)
    }

    fn panel_as(&self, wanted: Option<f32>, whole: f32) -> f32 {
        let sidebar = if self.sidebar_open {
            self.sidebar_width
        } else {
            0.0
        };
        panel::width(wanted, whole, sidebar)
    }

    /// Makes Fleet's panel `by` px wider, in a window `whole` px wide.
    pub fn widen_panel(&mut self, by: f32, whole: f32, cx: &mut Context<Self>) {
        let wanted = self.panel_in(whole) + by;
        self.panel_width = Some(self.panel_as(Some(wanted), whole));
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
        pick_theme(&self.remembered, mode, window, cx);
    }

    pub fn sign_out(&self, cx: &App) {
        self.launch.read(cx).sign_out();
    }

    fn remember_list(&self) {
        let options = &self.list().options;
        if self.list().loaded {
            self.remembered
                .update(|state| state.set_list_options(options));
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

/// Has the app look as `mode` says from now on.
pub fn pick_theme(remembered: &UiStateStore, mode: ThemeMode, window: &mut Window, cx: &mut App) {
    remembered.update(|state| state.theme = mode);
    cx.set_global(Picked(mode));
    window.refresh();
}

/// Shows a file that belongs to a session beside its chat.
pub fn open_file(
    state: &Entity<AppState>,
    session: &str,
    path: &str,
    line: Option<u32>,
    window: &mut Window,
    cx: &mut App,
) {
    // Fleet's map and a routine's run have nothing beside them.
    if state.read(cx).beside().is_none() {
        return not_here_yet(state, "Opening files from here", window, cx);
    }
    state.update(cx, |state, cx| {
        state.files.of(session).open(path, line);
        state.change_workspace(|open| open.open(View::Files), cx);
        state.files_opened += 1;
        cx.notify();
    });
}

/// Goes where a link in a text of a session leads.
pub fn follow_link(
    state: &Entity<AppState>,
    session: &str,
    link: &LinkTarget,
    window: &mut Window,
    cx: &mut App,
) {
    match link {
        LinkTarget::External(url) => {
            open_page(url, cx);
        }
        LinkTarget::File(file) => open_file(state, session, &file.path, file.line, window, cx),
        LinkTarget::Anchor(_) | LinkTarget::Blocked => {}
    }
}

/// Opens a page on the web, or a mail to write, and says so if `url` leads to
/// neither.
pub fn open_page(url: &str, cx: &mut App) -> bool {
    let opened = open_link(url, cx);
    if let Err(why) = opened {
        overlays::tell_in_window("Couldn't open the link", why, cx);
    }
    opened.is_ok()
}

/// The same for whoever says themselves that it didn't open. `Err` has why, for the
/// user.
pub fn open_link(url: &str, cx: &App) -> Result<(), &'static str> {
    let url = link_to_open(url)?;
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place that hands an address to the system, which was checked"
    )]
    cx.open_url(&url);
    Ok(())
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
                this.remembered.remember_usage(this.usage());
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
