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

use crate::backend_ready::wait_until_bound;
use crate::Host;

/// What every window of the app shares. Dropping it, and the handles made from
/// it, ends the work behind it.
#[derive(Clone)]
pub struct ViewModels {
    pub sessions: SessionListVm,
    pub chats: ChatsVm,
    pub agents: AgentsVm,
}

impl Host {
    /// Starts the view models on the host's threads: the session list as
    /// `options` say, its names sorted for `locale` (`tr-TR`), and the chats.
    /// An app calls it once, and passes clones on. It needn't wait for the
    /// backend: they ask it for something once it is up.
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
        self.run_once_bound(async move {
            load_agents(&*services, &lineup).await;
            lineup.preload().await;
        });
        ViewModels {
            sessions,
            chats,
            agents,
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
