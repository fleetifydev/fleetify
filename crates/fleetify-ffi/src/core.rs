//! The running core.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fleetify_host::agent_setup::{resume_chats, AgentSetup};
use fleetify_host::backend_ready::{BackendStart, StartFailure};
use fleetify_host::github::GitHubSetup;
use fleetify_host::library::LibraryStore;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::other_devices::OtherDevices;
use fleetify_host::plugins::PluginStore;
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::router_services::RouterServices;
use fleetify_host::routines::{Routines, Running};
use fleetify_host::spawn_cards::SpawnCards;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::voice::WhisperModels;
use fleetify_host::{Link, ViewModels};
use fleetify_viewmodel::account::Account;
use fleetify_viewmodel::chat::turns::Reads;
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::SessionListVm;
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::chat::Chat;
use crate::draft::LastDraft;
use crate::fleet::control::RulesDraft;
use crate::fleet::following::AccountsRead;
use crate::fleet::own::Own;
use crate::fleet::planner::Planning;
use crate::fleet::{FleetMap, FleetRuler};
use crate::launch::Boot;
use crate::navigation::Navigation;
use crate::sessions::SessionList;

/// Why there is no running core. `reason` is for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    /// The app runs already, and shows itself now. This process is to end.
    #[error("Fleetify is already running")]
    HandedOver,
    /// It didn't boot: another app runs on its home, or the home can't be used.
    #[error("{reason}")]
    NotBooted { reason: String },
    /// It booted, and its backend didn't start.
    #[error("{reason}")]
    NoBackend { reason: String },
}

/// What ends with the user's [`Core`].
#[derive(Default)]
struct Work {
    /// Runs the routines until it is dropped.
    _runs: Option<Running>,
    followers: Vec<AbortHandle>,
}

impl Drop for Work {
    fn drop(&mut self) {
        for follower in &self.followers {
            follower.abort();
        }
    }
}

/// Makes what the app shows of the user who is signed in now. All of it ends once
/// it is let go of.
pub(crate) fn enter(boot: &Boot) -> Core {
    let (link, remembered) = (boot.link.clone(), boot.remembered.clone());
    let kept = remembered.get();
    let view_models = link.view_models(&boot.locale, kept.list_options());
    let reads = watch::Sender::new(kept.reads());
    view_models.chats.restore_usage(kept.plans, kept.runs);
    let (client, services) = (link.client().clone(), link.services());
    let runtime = link.handle().clone();
    let (sessions, chats) = (view_models.sessions.clone(), view_models.chats.clone());
    let mcp = McpStore::new(client.clone(), runtime.clone());
    let plugins = PluginStore::new(client.clone(), runtime.clone(), mcp.clone());
    let github = GitHubSetup::new(
        client.clone(),
        services.clone(),
        remembered.clone(),
        runtime.clone(),
    );
    let routines = Routines::new(
        client.clone(),
        &view_models,
        remembered.clone(),
        runtime.clone(),
    );
    let runs = routines.start(link.started());
    let agent_setup = AgentSetup::new(client.clone(), services.clone(), runtime.clone());
    let followers = [
        // A message that waited for a sign-in goes out again.
        runtime.spawn(resume_chats(agent_setup.sign_ins(), chats.clone())),
        runtime.spawn(remember_list(sessions.clone(), remembered.clone())),
        runtime.spawn(remember_usage(chats.clone(), remembered.clone())),
        runtime.spawn(follow_github(github.clone(), plugins.clone(), mcp.clone())),
    ];
    let servers = RemoteServers::new(client.clone(), runtime.clone());
    servers.take_old(&remembered);
    let spawns = SpawnCards::new(
        client.clone(),
        servers.clone(),
        sessions.clone(),
        runtime.clone(),
    );
    let core = Core {
        planning: Arc::new(Planning::new(&link, sessions.clone())),
        fleets_own: Arc::new(Own::new(&link, sessions, chats)),
        servers,
        spawns,
        plugins,
        github,
        routines,
        work: Mutex::new(Work {
            _runs: Some(runs),
            followers: followers.map(|task| task.abort_handle()).into(),
        }),
        is_over: AtomicBool::new(false),
        mcp,
        other_devices: OtherDevices::new(link.handle()),
        library: LibraryStore::new(client.clone(), runtime.clone()),
        agent_setup,
        routing: RouterServices::new(client, services, runtime.clone()),
        whisper: WhisperModels::new(runtime),
        pulls: boot.pulls.clone(),
        link,
        view_models,
        reads,
        remembered,
        accounts_read: AccountsRead::default(),
        last_draft: LastDraft::default(),
        rules_draft: RulesDraft::default(),
        data_dir: boot.data_dir.clone(),
        locale: boot.locale.clone(),
    };
    core.follow_servers();
    core
}

/// Fleetify brings the plugin for GitHub as soon as the user signs in. Its server
/// may be there already, and shows how it stood before.
async fn follow_github(github: GitHubSetup, plugins: PluginStore, mcp: McpStore) {
    let mut told = github.told();
    while told.next().await {
        plugins.set_up_github();
        mcp.probe_github();
    }
}

/// Keeps how the user sets the session list up, for the next launch.
async fn remember_list(sessions: SessionListVm, remembered: UiStateStore) {
    let mut updates = sessions.list().subscribe();
    while updates.next().await.is_some() {
        let list = sessions.list().snapshot();
        if list.loaded {
            remembered.update(|state| state.set_list_options(&list.options));
        }
    }
}

/// Keeps what is used of the agents' plans, and how they ran, for the next
/// launch.
async fn remember_usage(chats: ChatsVm, remembered: UiStateStore) {
    let mut updates = chats.usage().subscribe();
    while updates.next().await.is_some() {
        remembered.remember_usage(&chats.usage().snapshot());
    }
}

/// What the app shows of the user who is signed in. [`Launch`](crate::Launch)
/// makes it as they sign in, and lets go of it once they are signed out.
#[derive(uniffi::Object)]
pub struct Core {
    pub(crate) link: Link,
    pub(crate) view_models: ViewModels,
    pub(crate) remembered: UiStateStore,
    /// How the user wants to read the chats.
    pub(crate) reads: watch::Sender<Reads>,
    pub(crate) accounts_read: AccountsRead,
    pub(crate) last_draft: LastDraft,
    /// What was written of `FLEET.md` in the control centre, but not saved.
    pub(crate) rules_draft: RulesDraft,
    /// The session behind Fleet's own chat.
    pub(crate) fleets_own: Arc<Own>,
    /// What Fleet does for the user's goals.
    pub(crate) planning: Arc<Planning>,
    /// What was found of the agents on this computer, and their sign-ins.
    pub(crate) agent_setup: AgentSetup,
    /// The services that route.
    pub(crate) routing: RouterServices,
    /// The user's servers, and ssh's questions.
    pub(crate) servers: RemoteServers,
    /// The cards on which Fleet asks where a new agent is to work.
    pub(crate) spawns: SpawnCards,
    /// The MCP servers that every agent gets.
    pub(crate) mcp: McpStore,
    /// The sessions on the account's other devices.
    pub(crate) other_devices: OtherDevices,
    /// The plugins.
    pub(crate) plugins: PluginStore,
    /// The sign-in to GitHub.
    pub(crate) github: GitHubSetup,
    /// The user's routines.
    pub(crate) routines: Routines,
    work: Mutex<Work>,
    /// The user is signed out, or the app quits.
    is_over: AtomicBool,
    /// What the user wrote for the agents.
    pub(crate) library: LibraryStore,
    /// The models that write down speech on this computer.
    pub(crate) whisper: WhisperModels,
    /// What the pulls of Ollama's models say.
    pub(crate) pulls: broadcast::Sender<Value>,
    /// Where the settings are.
    pub(crate) data_dir: PathBuf,
    /// The one names are sorted for.
    pub(crate) locale: String,
}

#[uniffi::export]
impl Core {
    /// Returns once the backend is up.
    ///
    /// # Errors
    ///
    /// When it didn't start, and won't.
    pub async fn ready(&self) -> Result<(), CoreError> {
        let mut started = self.link.started();
        let start = started
            .wait_for(|start| *start != BackendStart::Pending)
            .await;
        let reason = match start.as_deref() {
            Ok(BackendStart::Failed(StartFailure::Backend(reason))) => reason.clone(),
            Ok(BackendStart::Failed(other)) => format!("{other:?}"),
            Ok(_) => return Ok(()),
            Err(_) => "the core has ended".to_owned(),
        };
        Err(CoreError::NoBackend { reason })
    }

    /// The list of sessions, which every window shares.
    pub fn sessions(&self) -> Arc<SessionList> {
        let ViewModels {
            sessions, agents, ..
        } = self.view_models.clone();
        Arc::new(SessionList::new(
            sessions,
            agents,
            self.link.handle().clone(),
        ))
    }

    /// A window on the chat of a session. It starts with what the chat showed
    /// last, and the messages are fetched.
    pub fn chat(&self, session_id: String) -> Arc<Chat> {
        Arc::new(Chat::on_page(self, &session_id))
    }

    /// What the agent `agent_id` does that the one of `session_id` started, as a
    /// chat of its own.
    pub fn agent_run(&self, session_id: &str, agent_id: &str) -> Arc<Chat> {
        Arc::new(Chat::of_run(self, session_id, agent_id))
    }

    /// Looks at the run of the agent `agent_id` that the one of `session_id`
    /// started.
    pub fn look_at_agent(&self, session_id: &str, agent_id: &str) {
        self.view_models.chats.look_at(session_id, agent_id);
    }

    /// Fleet's map, for as long as it shows. `ruler` measures its texts, and
    /// `is_reduced` says that the user asked for less motion.
    pub fn fleet_map(&self, ruler: Arc<dyn FleetRuler>, is_reduced: bool) -> Arc<FleetMap> {
        Arc::new(FleetMap::open(self, ruler, is_reduced))
    }

    /// Fleet's own chat, for the composer under its map.
    pub fn fleet_chat(&self, map: Arc<FleetMap>) -> Arc<Chat> {
        Arc::new(Chat::of_fleet(self, map))
    }

    /// Where the user is in a window, from Fleet on. Each window has its own.
    pub fn navigation(&self) -> Arc<Navigation> {
        Arc::new(Navigation::new(self.view_models.sessions.clone()))
    }

    /// Returns once the agents and their models are here, the backend didn't
    /// start, or so many seconds went by.
    pub async fn prepared(&self, seconds: u32) {
        let mut prepared = self.view_models.prepared.clone();
        let mut started = self.link.started();
        let comes = async move {
            tokio::select! {
                _ = prepared.wait_for(|is_prepared| *is_prepared) => {}
                // Then the app says why.
                _ = started.wait_for(|start| matches!(start, BackendStart::Failed(_))) => {}
            }
        };
        let limit = Duration::from_secs(seconds.into());
        // Swift can't end the wait, and has no clock of tokio's.
        let waits = self
            .link
            .handle()
            .spawn(async move { timeout(limit, comes).await });
        let _ = waits.await;
    }
}

impl Core {
    /// Ends what goes on by itself. No routine begins any more.
    pub(crate) fn rest(&self) {
        self.is_over.store(true, Ordering::Relaxed);
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        drop(std::mem::take(&mut *work));
    }

    /// Keeps who is signed in, unless they were signed out meanwhile.
    pub(crate) fn remember(&self, account: Account) {
        self.remembered.update(|state| {
            if !self.is_over.load(Ordering::Relaxed) {
                state.account = account;
            }
        });
    }
}
