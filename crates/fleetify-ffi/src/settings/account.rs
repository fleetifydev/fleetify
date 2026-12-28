//! What Settings → Account shows: who is signed in, and where.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_desktop::account_devices;
use fleetify_viewmodel::settings::devices as vm;

use crate::core::Core;

/// Who is signed in, as the account's own page shows them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountDetails {
    pub name: String,
    pub initials: String,
    /// What the account itself has.
    pub own_name: Option<String>,
    pub email: Option<String>,
    pub id: Option<String>,
    /// The start and the end of the ID.
    pub short_id: Option<String>,
}

/// The installs and browsers that the account is signed in on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountDevices {
    /// This install first.
    pub desktops: Vec<DeviceDesktop>,
    pub browsers: Vec<DeviceBrowser>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceDesktop {
    pub id: String,
    /// The name the user gave it.
    pub name: Option<String>,
    /// What to call it: its name, or its system's.
    pub label: String,
    pub is_this: bool,
    pub is_signed_out: bool,
    /// It runs a version that can't be renamed or signed out on its own.
    pub is_old: bool,
    pub is_online: bool,
    /// Its version, where it is and when it was last active.
    pub about: String,
    pub sessions: Vec<DeviceSession>,
    /// What can be done with it.
    pub actions: Vec<DeviceAction>,
}

/// A session that is open on an install.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceSession {
    pub title: String,
    /// Its agent and what it is at.
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceBrowser {
    pub id: String,
    pub label: String,
    pub about: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceAction {
    Rename,
    SignOut,
    /// Takes one that is signed out off the list.
    Remove,
}

/// What the user asked for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceDeed {
    Rename {
        id: String,
        name: String,
    },
    SignOut {
        id: String,
    },
    Remove {
        id: String,
    },
    SignOutBrowser {
        id: String,
    },
    /// Out of all of them, this device included.
    SignOutAll,
}

impl From<vm::Devices> for AccountDevices {
    fn from(devices: vm::Devices) -> Self {
        Self {
            desktops: devices.desktops.into_iter().map(Into::into).collect(),
            browsers: devices.browsers.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<vm::Desktop> for DeviceDesktop {
    fn from(desktop: vm::Desktop) -> Self {
        let actions = desktop.actions().into_iter().map(Into::into).collect();
        let sessions = desktop.sessions.into_iter();
        Self {
            actions,
            id: desktop.id,
            name: desktop.name,
            label: desktop.label,
            is_this: desktop.is_this,
            is_signed_out: desktop.is_signed_out,
            is_old: desktop.is_old,
            is_online: desktop.is_online,
            about: desktop.about,
            sessions: sessions
                .map(|session| DeviceSession {
                    title: session.title,
                    about: session.about,
                })
                .collect(),
        }
    }
}

impl From<vm::Browser> for DeviceBrowser {
    fn from(browser: vm::Browser) -> Self {
        Self {
            id: browser.id,
            label: browser.label,
            about: browser.about,
        }
    }
}

impl From<vm::Action> for DeviceAction {
    fn from(action: vm::Action) -> Self {
        match action {
            vm::Action::Rename => Self::Rename,
            vm::Action::SignOut => Self::SignOut,
            vm::Action::Remove => Self::Remove,
        }
    }
}

#[uniffi::export]
impl Core {
    pub fn account_details(&self) -> AccountDetails {
        let account = self.remembered.get().account;
        AccountDetails {
            name: account.full_name().to_owned(),
            initials: account.full_initials(),
            short_id: account.short_id(),
            own_name: account.own_name,
            email: account.email,
            id: account.id.filter(|id| !id.is_empty()),
        }
    }

    /// Since when the user has Fleetify on this device. That is now, for whoever
    /// is asked for the first time.
    pub fn member_since(&self) -> SystemTime {
        let known = self.remembered.get().member_since;
        let since = known.unwrap_or_else(|| {
            let now = now();
            self.remembered
                .update(|state| state.member_since = Some(now));
            now
        });
        let since = Duration::from_millis(since.try_into().unwrap_or_default());
        UNIX_EPOCH + since
    }

    /// Where the account is signed in. `None` when that can't be read.
    pub async fn account_devices(&self) -> Option<AccountDevices> {
        let answer = self.done(account_devices::list()).await.ok()?;
        vm::read(&answer, now()).ok().map(Into::into)
    }

    /// Does what the user asked for. A text is why it failed, for them.
    pub async fn change_device(&self, deed: DeviceDeed) -> Option<String> {
        let asked = self.done(async move {
            match deed {
                DeviceDeed::Rename { id, name } => account_devices::rename(&id, &name).await,
                DeviceDeed::SignOut { id } => account_devices::sign_out_device(&id).await,
                DeviceDeed::Remove { id } => account_devices::hide(&id).await,
                DeviceDeed::SignOutBrowser { id } => account_devices::sign_out_browser(&id).await,
                DeviceDeed::SignOutAll => account_devices::sign_out_all().await,
            }
        });
        let answer = asked.await.unwrap_or_default();
        let failed = vm::accepted(&answer).err();
        failed.map(|code| vm::failure(&code).to_owned())
    }
}

/// In Unix milliseconds.
fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}
