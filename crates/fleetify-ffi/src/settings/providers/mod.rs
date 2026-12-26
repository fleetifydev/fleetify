//! What Settings → Providers shows: the agents, the providers of models, and
//! the model that new sessions start with. Keys and codes go one way, to the
//! core, and none is ever noted.

pub mod accounts;
pub mod agents;
pub mod default_model;
pub mod models;
pub mod ollama;

use std::future::Future;
use std::sync::Arc;

use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::providers;
use fleetify_host::{provider_changes, ui_state};
use fleetify_viewmodel::settings::providers as vm;

use crate::core::Core;

/// The two lists of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProvidersTab {
    Agents,
    Models,
}

impl From<ui_state::ProvidersTab> for ProvidersTab {
    fn from(tab: ui_state::ProvidersTab) -> Self {
        match tab {
            ui_state::ProvidersTab::Agents => Self::Agents,
            ui_state::ProvidersTab::Models => Self::Models,
        }
    }
}

impl From<ProvidersTab> for ui_state::ProvidersTab {
    fn from(tab: ProvidersTab) -> Self {
        match tab {
            ProvidersTab::Agents => Self::Agents,
            ProvidersTab::Models => Self::Models,
        }
    }
}

/// The colour of a state's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProviderTone {
    Good,
    /// There is something to set up.
    Idle,
    Bad,
    /// It isn't known yet.
    Pending,
}

impl From<vm::Tone> for ProviderTone {
    fn from(tone: vm::Tone) -> Self {
        match tone {
            vm::Tone::Good => Self::Good,
            vm::Tone::Idle => Self::Idle,
            vm::Tone::Bad => Self::Bad,
            vm::Tone::Pending => Self::Pending,
        }
    }
}

/// How an agent or a provider stands, in a few words.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderStanding {
    pub tone: ProviderTone,
    pub text: String,
    /// The user waits for it.
    pub is_busy: bool,
}

impl From<vm::Standing> for ProviderStanding {
    fn from(standing: vm::Standing) -> Self {
        Self {
            tone: standing.tone.into(),
            text: standing.text,
            is_busy: standing.is_busy,
        }
    }
}

#[uniffi::export]
impl Core {
    /// The list that showed last.
    pub fn providers_tab(&self) -> ProvidersTab {
        self.remembered.get().providers_tab.into()
    }

    pub fn set_providers_tab(&self, tab: ProvidersTab) {
        self.remembered
            .update(|state| state.providers_tab = tab.into());
    }

    /// Offers the agent or provider `id` in the app, or no longer.
    pub async fn enable_provider(&self, id: String, on: bool) {
        self.change(|host| async move { providers::set_enabled(&*host, id, on).await })
            .await;
    }

    /// Has new chats of Fleet's open with the agent or provider `id`.
    pub async fn make_default_provider(&self, id: String) {
        self.change(|host| async move { providers::set_default(&*host, id, None).await })
            .await;
    }

    /// Enough of the saved key of `id` to know it by.
    pub async fn provider_key_preview(&self, id: String) -> Option<String> {
        let answer = self.done(providers::get_key_preview(id)).await.ok()?;
        answer["preview"].as_str().map(str::to_owned)
    }

    /// Saves a key for the provider `id`, which turns it on too. Returns why it
    /// couldn't.
    pub async fn save_provider_key(&self, id: String, key: String) -> Option<String> {
        self.change(|host| async move { provider_changes::save_key(&*host, id, key).await })
            .await
    }

    pub async fn remove_provider_key(&self, id: String) {
        self.change(|host| async move { providers::delete_key(&*host, id).await })
            .await;
    }

    /// Asks the provider `id` for something with a key that isn't saved.
    pub async fn try_provider_key(&self, id: String, key: String) -> ProviderStanding {
        let services = self.link.services();
        let tried = async move { providers::test_connection(&*services, id, key).await };
        let answer = self.done(tried).await.unwrap_or_default();
        vm::try_standing(&answer).into()
    }

    /// Saves Cloudflare's token and its account once they were found to go
    /// together. Returns why not.
    pub async fn connect_cloudflare(&self, token: String, account: String) -> Option<String> {
        let client = self.link.client().clone();
        self.change(|host| async move {
            provider_changes::connect_cloudflare(&client, &*host, token, account).await
        })
        .await
    }

    pub async fn disconnect_cloudflare(&self) {
        self.change(|host| async move {
            provider_changes::disconnect_cloudflare(&*host).await;
        })
        .await;
    }
}

/// What a change says of itself: why it didn't work, if it can say so.
trait Said {
    fn why(self) -> Option<String>;
}

impl Said for () {
    fn why(self) -> Option<String> {
        None
    }
}

impl Said for serde_json::Value {
    fn why(self) -> Option<String> {
        None
    }
}

impl Said for Result<(), String> {
    fn why(self) -> Option<String> {
        self.err()
    }
}

impl Core {
    /// Changes something of the catalogue, and reads it again before it
    /// returns.
    async fn change<F>(&self, work: impl FnOnce(Arc<dyn DesktopHost>) -> F) -> Option<String>
    where
        F: Future<Output: Said + Send> + Send + 'static,
    {
        let (services, agents) = (self.link.services(), self.view_models.agents.clone());
        let work = work(services.clone());
        let changed = async move {
            provider_changes::change(&*services, &agents, work)
                .await
                .why()
        };
        self.done(changed)
            .await
            .unwrap_or_else(|error| Some(error.to_string()))
    }
}
