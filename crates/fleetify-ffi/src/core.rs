//! The running core.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fleetify_desktop::events::EventSink;
use fleetify_desktop::ollama;
use fleetify_host::agent_setup::AgentSetup;
use fleetify_host::backend::AppParts;
use fleetify_host::backend_ready::{BackendStart, StartFailure};
use fleetify_host::github::GitHubSetup;
use fleetify_host::library::LibraryStore;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::plugins::PluginStore;
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::router_services::RouterServices;
use fleetify_host::routines::{Routines, Running};
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::voice::WhisperModels;
use fleetify_host::{environment, Host, HostOptions, Link, ViewModels};
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::SessionListVm;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::chat::Chat;
use crate::draft::LastDraft;
use crate::fleet::control::RulesDraft;
use crate::fleet::following::AccountsRead;
use crate::fleet::own::Own;
use crate::fleet::planner::Planning;
use crate::fleet::{FleetMap, FleetRuler};
use crate::navigation::Navigation;
use crate::sessions::SessionList;

/// Why there is no running core. `reason` is for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    /// It didn't boot: another app runs on its home, or the home can't be used.
    #[error("{reason}")]
    NotBooted { reason: String },
    /// It booted, and its backend didn't start.
    #[error("{reason}")]
    NoBackend { reason: String },
}

/// Readies the process for the core. Call it first in `main`, before anything
/// starts a thread: it sets environment variables. It also has the process
/// ignore `SIGPIPE`, which would end the app when an agent ends too early.
///
/// A number is the exit code to end with at once: ssh had started the program
/// to ask for a password, and the running app has answered.
#[uniffi::export]
pub fn prepare_process() -> Option<i32> {
    fleetify_core::process::survive_broken_pipes();
    let answered = fleetify_backend::services::remote::askpass::run_if_requested();
    if answered.is_none() {
        #[cfg(debug_assertions)]
        use_development_home();
        environment::prepare();
    }
    answered
}

/// Gives a debug build that was started without a home, as Xcode starts it, the
/// one of development slot 0, that slot's port and no sign-in
/// (docs/native/adr/0003-process-model.md). What is set stays as it is.
#[cfg(debug_assertions)]
fn use_development_home() {
    if home_is_set() {
        return;
    }
    let home = fleetify_core::user_home().join(".fleetify-native-0");
    std::env::set_var("FLEETIFY_HOME", home);
    for (name, value) in [("FLEETIFY_BACKEND_PORT", "8865"), ("FLEETIFY_NOAUTH", "1")] {
        if std::env::var_os(name).is_none() {
            std::env::set_var(name, value);
        }
    }
}

fn home_is_set() -> bool {
    std::env::var_os("FLEETIFY_HOME").is_some_and(|home| !home.is_empty())
}

/// Boots the core with what the binary picked. `locale` (`tr-TR`) is the one
/// names are sorted for. It returns without waiting for the backend, which
/// [`Core::ready`] does.
///
/// Swift doesn't see this one: the crate it links has a `boot` of its own that
/// passes the parts.
///
/// # Errors
///
/// When `FLEETIFY_HOME` isn't set, or the core can't boot: another app runs on
/// that home, or the home can't be used.
pub fn boot(parts: AppParts, locale: &str) -> Result<Arc<Core>, CoreError> {
    let not_booted = |reason| CoreError::NotBooted { reason };
    // Until this app takes over from the Tauri one, it must not open the
    // installed app's database.
    if !home_is_set() {
        return Err(not_booted(
            "set FLEETIFY_HOME to a folder of its own".into(),
        ));
    }
    let pulls = broadcast::Sender::new(PULL_EVENTS);
    let events = AppEvents {
        pulls: pulls.clone(),
    };
    let mut options = HostOptions::new(parts, Arc::new(events));
    // The settings and the log too: by default they are the installed app's.
    let home = fleetify_core::fleetify_home();
    let data_dir = home.join("app-data");
    options.data_dir = Some(data_dir.clone());
    options.log_dir = Some(home.join("logs"));
    let host = Host::boot(options).map_err(|error| not_booted(error.to_string()))?;
    let link = host.link().clone();
    let remembered = UiStateStore::open(&data_dir, link.handle().clone());
    let kept = remembered.get();
    let view_models = link.view_models(locale, kept.list_options());
    view_models.chats.restore_usage(kept.plans, kept.runs);
    link.handle().spawn(remember_list(
        view_models.sessions.clone(),
        remembered.clone(),
    ));
    link.handle().spawn(remember_usage(
        view_models.chats.clone(),
        remembered.clone(),
    ));
    let (client, services) = (link.client().clone(), link.services());
    let (sessions, chats) = (view_models.sessions.clone(), view_models.chats.clone());
    let mcp = McpStore::new(client.clone(), link.handle().clone());
    let plugins = PluginStore::new(client.clone(), link.handle().clone(), mcp.clone());
    let github = GitHubSetup::new(
        client.clone(),
        services.clone(),
        remembered.clone(),
        link.handle().clone(),
    );
    let routines = Routines::new(
        client.clone(),
        &view_models,
        remembered.clone(),
        link.handle().clone(),
    );
    let runs = routines.start(link.started());
    let followed = follow_github(github.clone(), plugins.clone(), mcp.clone());
    link.handle().spawn(followed);
    let core = Core {
        planning: Arc::new(Planning::new(&link, sessions.clone())),
        fleets_own: Arc::new(Own::new(&link, sessions, chats)),
        servers: RemoteServers::new(client.clone(), link.handle().clone()),
        plugins,
        github,
        routines,
        runs: Mutex::new(Some(runs)),
        mcp,
        library: LibraryStore::new(client.clone(), link.handle().clone()),
        agent_setup: AgentSetup::new(client.clone(), services.clone(), link.handle().clone()),
        routing: RouterServices::new(client, services, link.handle().clone()),
        whisper: WhisperModels::new(link.handle().clone()),
        pulls,
        link,
        view_models,
        remembered,
        accounts_read: AccountsRead::default(),
        last_draft: LastDraft::default(),
        rules_draft: RulesDraft::default(),
        data_dir,
        locale: locale.to_owned(),
        host: Mutex::new(Some(host)),
    };
    core.follow_servers();
    Ok(Arc::new(core))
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

/// The running core. A process has one. End it with `shutdown`: a process that
/// ends without it counts as crashed.
#[derive(uniffi::Object)]
pub struct Core {
    /// `None` once it was shut down.
    host: Mutex<Option<Host>>,
    pub(crate) link: Link,
    pub(crate) view_models: ViewModels,
    pub(crate) remembered: UiStateStore,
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
    /// The MCP servers that every agent gets.
    pub(crate) mcp: McpStore,
    /// The plugins.
    pub(crate) plugins: PluginStore,
    /// The sign-in to GitHub.
    pub(crate) github: GitHubSetup,
    /// The user's routines.
    pub(crate) routines: Routines,
    /// Runs them. `None` once the core was shut down.
    runs: Mutex<Option<Running>>,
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
        Arc::new(Chat::open(self, &session_id))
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

    /// Ends the core as the app quits. It blocks, for 10 s at most, so it
    /// doesn't belong on the main thread. A second call does nothing.
    pub fn shutdown(&self) {
        // No routine begins while the backend ends.
        drop(
            self.runs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let host = self
            .host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(host) = host {
            host.shutdown();
        }
    }
}

/// How many things the pulls of models can say before they are heard.
const PULL_EVENTS: usize = 1024;

/// Takes what the desktop services tell the app, and notes it. Only the names:
/// what comes with an event may be the user's own.
struct AppEvents {
    pulls: broadcast::Sender<Value>,
}

impl EventSink for AppEvents {
    fn emit(&self, event: &str, payload: Value) {
        if event == ollama::PULL_PROGRESS {
            // Nobody listens while no window shows them.
            let _ = self.pulls.send(payload);
            return;
        }
        tracing::debug!(event, "app event");
    }
}
