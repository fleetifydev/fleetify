//! The view models of a run, over the host's client
//! (docs/native/adr/0004-state-and-threads.md).

use std::future::Future;

use fleetify_client::live;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{config, providers};
use fleetify_viewmodel::agents::{Agent, AgentsVm};
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::list::ListOptions;
use fleetify_viewmodel::sessions::SessionListVm;
use serde::Deserialize;
use tokio::sync::watch;

use crate::backend_ready::wait_until_bound;
use crate::browser::Browser;
use crate::session_changes::Viewed;
use crate::session_files::AllFiles;
use crate::session_tasks::SessionTasks;
use crate::side_chat::SideChats;
use crate::{Host, Link};

/// What every window of the app shares, for as long as the same user is signed
/// in. Dropping it, and the handles made from it, ends the work behind it.
#[derive(Clone)]
pub struct ViewModels {
    pub sessions: SessionListVm,
    pub chats: ChatsVm,
    pub agents: AgentsVm,
    pub side_chats: SideChats,
    pub tasks: SessionTasks,
    /// The changed files that the user has looked at.
    pub viewed: Viewed,
    pub files: AllFiles,
    pub browser: Browser,
    /// Whether the agents' models have been asked for once. They are no longer
    /// once nobody has this.
    pub prepared: watch::Receiver<bool>,
}

impl Host {
    /// As [`Link::view_models`].
    pub fn view_models(&self, locale: &str, options: ListOptions) -> ViewModels {
        self.link().view_models(locale, options)
    }
}

impl Link {
    /// Starts the view models on the host's threads: the session list as
    /// `options` say, its names sorted for `locale` (`tr-TR`), and the chats.
    /// An app calls it once for each sign-in, and passes clones on. It needn't
    /// wait for the backend: they ask it for something once it is up.
    pub fn view_models(&self, locale: &str, options: ListOptions) -> ViewModels {
        let client = self.client();
        let (sessions, listing) = SessionListVm::new(client.clone(), locale, options);
        let (live, events, connection) = live::connect(client.transport());
        let (chats, chatting) = ChatsVm::new(client.clone(), live, events, sessions.clone());
        self.run_once_bound(listing);
        self.run_once_bound(connection);
        self.run_once_bound(chatting);
        let agents = AgentsVm::new(client.clone());
        let (services, lineup) = (self.services(), agents.clone());
        let (is_prepared, prepared) = watch::channel(false);
        self.run_once_bound(async move {
            let prepare = async {
                load_agents(&*services, &lineup).await;
                lineup.preload().await;
            };
            tokio::select! {
                () = prepare => is_prepared.send_replace(true),
                // It would go on asking while nobody is signed in.
                () = is_prepared.closed() => false,
            };
        });
        let browser = Browser::new(chats.clone(), sessions.clone());
        let tasks = SessionTasks::new(
            client.clone(),
            self.handle().clone(),
            chats.clone(),
            sessions.clone(),
            browser.servers.clone(),
        );
        let files = AllFiles::new(client.clone(), self.handle().clone(), sessions.clone());
        ViewModels {
            sessions,
            chats,
            tasks,
            viewed: Viewed::default(),
            files,
            browser,
            agents,
            side_chats: SideChats::new(client.clone(), self.handle().clone()),
            prepared,
        }
    }

    /// Runs what asks the backend for something once the backend is up: before
    /// that it would only be refused, and wait seconds to try again. After a
    /// failed start it runs too, and says what is wrong.
    fn run_once_bound(&self, work: impl Future<Output = ()> + Send + 'static) {
        let started = self.started();
        self.handle().spawn(async move {
            wait_until_bound(started).await;
            work.await;
        });
    }
}

/// Tells `lineup` which agents and providers the user has on, and whether they
/// allow the modes that never ask. An app calls it again once the user has
/// changed either.
pub async fn load_agents(services: &dyn DesktopHost, lineup: &AgentsVm) {
    let catalog = providers::list_catalog(services).await;
    let tiles = catalog["tiles"].as_array().map_or(&[][..], Vec::as_slice);
    let agents = tiles.iter().filter_map(|tile| {
        Agent::deserialize(tile)
            .inspect_err(|error| tracing::warn!(%error, "an agent of the catalogue can't be read"))
            .ok()
    });
    let config = services
        .data_dir()
        .map(|dir| config::load_config_from(&dir))
        .unwrap_or_default();
    let bypass_allowed = config["allowBypassPermissions"] == true;
    lineup.set(agents.collect(), bypass_allowed);
}
