//! The accounts of an agent or a provider.

use fleetify_client::protocol::{Account, AccountKind, Deleted};
use fleetify_desktop::providers;
use fleetify_host::provider_changes::{self, NOT_SAVED};
use fleetify_viewmodel::settings::providers::{account_detail, initial, is_managed, why};

use crate::core::Core;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderAccount {
    pub id: String,
    pub label: String,
    /// What stands in for a picture.
    pub initial: String,
    /// What is said under its name, and what while it is signed in.
    pub about: Option<String>,
    pub about_signing_in: Option<String>,
    /// Whether new sessions run on it.
    pub is_main: bool,
    pub is_signed_in: bool,
    /// It is the login the agent has on this computer anyway.
    pub is_system: bool,
    /// The app made it, and can delete it.
    pub is_managed: bool,
}

/// How adding an account went. `why` is for people.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AccountAddition {
    Added { id: String },
    Failed { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AccountDeletion {
    Gone,
    /// It is still there: so many sessions use it.
    InUse {
        sessions: u64,
    },
    Failed {
        why: String,
    },
}

impl From<&Account> for ProviderAccount {
    fn from(account: &Account) -> Self {
        Self {
            id: account.id.clone(),
            label: account.label.clone(),
            initial: initial(&account.label),
            about: account_detail(account, false),
            about_signing_in: account_detail(account, true),
            is_main: account.is_default,
            is_signed_in: account.authenticated,
            is_system: account.system,
            is_managed: is_managed(account),
        }
    }
}

fn kind(is_agent: bool) -> AccountKind {
    if is_agent {
        AccountKind::Cli
    } else {
        AccountKind::Http
    }
}

#[uniffi::export]
impl Core {
    /// The accounts of the agent or provider `of`. Nothing if they couldn't be
    /// read.
    pub async fn provider_accounts(&self, of: String) -> Option<Vec<ProviderAccount>> {
        let client = self.link.client().clone();
        let read = self.done(async move { client.accounts(&of).await });
        match read.await.ok()? {
            Ok(accounts) => Some(accounts.iter().map(Into::into).collect()),
            Err(error) => {
                tracing::warn!(%error, "the accounts couldn't be read");
                None
            }
        }
    }

    pub async fn add_provider_account(
        &self,
        of: String,
        is_agent: bool,
        label: String,
    ) -> AccountAddition {
        let client = self.link.client().clone();
        let added = async move { client.add_account(&of, &label, kind(is_agent)).await };
        let why = match self.done(added).await {
            Ok(Ok(account)) => return AccountAddition::Added { id: account.id },
            Ok(Err(error)) => error.to_string(),
            Err(error) => error.to_string(),
        };
        AccountAddition::Failed { why }
    }

    /// Has new sessions run on an account.
    pub async fn make_main_account(&self, of: String, id: String) {
        let client = self.link.client().clone();
        let set = async move { client.set_main_account(&of, &id).await };
        if let Ok(Err(error)) = self.done(set).await {
            tracing::warn!(%error, "the main account couldn't be set");
        }
    }

    /// Deletes an account. One that sessions use stays, unless it is to go
    /// `anyway`.
    pub async fn delete_provider_account(
        &self,
        of: String,
        is_agent: bool,
        id: String,
        anyway: bool,
    ) -> AccountDeletion {
        let (client, services) = (self.link.client().clone(), self.link.services());
        let deleted = async move {
            let of = (of, kind(is_agent));
            provider_changes::delete_account(&client, &*services, of, id, anyway).await
        };
        let why = match self.done(deleted).await {
            Ok(Ok(Deleted::Gone)) => return AccountDeletion::Gone,
            Ok(Ok(Deleted::InUse(sessions))) => return AccountDeletion::InUse { sessions },
            Ok(Err(error)) => error.to_string(),
            Err(error) => error.to_string(),
        };
        AccountDeletion::Failed { why }
    }

    /// Saves the key of a provider's account. Returns why it couldn't.
    pub async fn save_account_key(&self, of: String, id: String, key: String) -> Option<String> {
        let services = self.link.services();
        let saved = async move { providers::set_account_key(&*services, of, id, key).await };
        let answer = self.done(saved).await.unwrap_or_default();
        (answer["ok"] != true).then(|| why(&answer, NOT_SAVED))
    }
}
