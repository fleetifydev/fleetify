//! What the app remembers of how the user left it, who they are, and what the
//! settings' pages show.

pub mod account;
pub mod diagnostics;
pub mod general;
pub mod mcp;
pub mod providers;
pub mod remote;
pub mod routers;
pub mod voice;

use std::future::Future;

use fleetify_desktop::config::{self, Switch};
use tokio::task::JoinError;

use fleetify_host::account::Standing;
use fleetify_host::ui_state;
use fleetify_viewmodel::account as vm;

use crate::core::Core;

/// Which theme the user picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ThemeMode {
    /// As the system looks.
    System,
    Light,
    Dark,
}

impl From<ui_state::ThemeMode> for ThemeMode {
    fn from(mode: ui_state::ThemeMode) -> Self {
        match mode {
            ui_state::ThemeMode::System => Self::System,
            ui_state::ThemeMode::Light => Self::Light,
            ui_state::ThemeMode::Dark => Self::Dark,
        }
    }
}

impl From<ThemeMode> for ui_state::ThemeMode {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::System => Self::System,
            ThemeMode::Light => Self::Light,
            ThemeMode::Dark => Self::Dark,
        }
    }
}

/// The two ways to look at Fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetView {
    Map,
    Chat,
}

impl From<ui_state::FleetView> for FleetView {
    fn from(view: ui_state::FleetView) -> Self {
        match view {
            ui_state::FleetView::Map => Self::Map,
            ui_state::FleetView::Chat => Self::Chat,
        }
    }
}

impl From<FleetView> for ui_state::FleetView {
    fn from(view: FleetView) -> Self {
        match view {
            FleetView::Map => Self::Map,
            FleetView::Chat => Self::Chat,
        }
    }
}

/// Who is signed in, as the app shows them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Account {
    pub name: String,
    /// The first letters of the name's first two words.
    pub initials: String,
    pub email: Option<String>,
}

impl From<&vm::Account> for Account {
    fn from(account: &vm::Account) -> Self {
        Self {
            name: account.name().to_owned(),
            initials: account.initials(),
            email: account.email.clone(),
        }
    }
}

#[uniffi::export]
impl Core {
    /// Whether the app stays when its window is closed: it does until the
    /// settings say otherwise. Ask at each close.
    pub fn keeps_running(&self) -> bool {
        let settings = config::load_config_from(&self.data_dir);
        config::switch_from(&settings, Switch::KeepRunning)
    }

    pub fn theme(&self) -> ThemeMode {
        self.remembered.get().theme.into()
    }

    pub fn set_theme(&self, mode: ThemeMode) {
        self.remembered.update(|state| state.theme = mode.into());
    }

    pub fn fleet_view(&self) -> FleetView {
        self.remembered.get().fleet_view.into()
    }

    pub fn set_fleet_view(&self, view: FleetView) {
        self.remembered
            .update(|state| state.fleet_view = view.into());
    }

    /// Who was signed in last.
    pub fn account(&self) -> Account {
        (&self.remembered.get().account).into()
    }

    /// Asks the sign-in server who is signed in now. Without an answer it is
    /// who was last.
    pub async fn current_account(&self) -> Account {
        let link = self.link.clone();
        match self.done(async move { link.standing().await }).await {
            Ok(Standing::SignedIn(account)) => {
                self.remembered.update(|state| state.account = account);
                self.follow_servers();
            }
            Ok(Standing::SignedOut) => {
                self.remembered
                    .update(|state| state.account = vm::Account::default());
                self.follow_servers();
            }
            Ok(Standing::Unreachable) | Err(_) => {}
        }
        self.account()
    }
}

impl Core {
    /// Has the servers be those of who is signed in.
    pub(crate) fn follow_servers(&self) {
        self.servers.follow(self.remembered.get().account.id);
    }

    /// Does some of the core's own work, where it runs. Swift may stop waiting
    /// for it: it is done all the same.
    async fn done<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, JoinError> {
        self.link.handle().spawn(work).await
    }
}

/// Why something wasn't done.
fn said(done: Result<Result<(), String>, JoinError>) -> Option<String> {
    match done {
        Ok(done) => done.err(),
        Err(error) => Some(error.to_string()),
    }
}
